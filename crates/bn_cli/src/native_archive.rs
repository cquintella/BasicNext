// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Static archive symbol-table and `bn_<lib>_library_info` inspection shared by
//! `bni check` and `bnc` (ELF, Mach-O BSD `__.SYMDEF`, and COFF `.lib`).

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fs;
use std::io::{Read as _, Seek as _, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use bn_diag::{DiagId, Diagnostic, Label, LabelStyle};
use bn_ir::binding::{
    BindingTable, HandleBinding, MemberBinding, format_interface_hash, library_info_symbol,
};
use bn_ir::callee::{Callee, CalleeTable};
use bn_ir::{Constant, Instruction};
use bn_native_loader::LoadRefusal;
use bn_native_loader::object_file::{normalize_macho_symbol, read_u32_le, relocatable_symbol};
use bn_source::Span;

use crate::frontend::Frontend;
use crate::options::Options;
use crate::output::tool_error;
use crate::static_library::{
    ArchiveSearch, archive_file_name, search_library_archive, search_toolchain_archive,
    stage_archive_file,
};

#[cfg(debug_assertions)]
const WORKSPACE_CRATE_DIR: Option<&str> = Some(env!("CARGO_MANIFEST_DIR"));
#[cfg(not(debug_assertions))]
const WORKSPACE_CRATE_DIR: Option<&str> = None;

const MAX_SYMTAB_BYTES: usize = 32 * 1024 * 1024;
const MAX_OBJECT_BYTES: usize = 32 * 1024 * 1024;
const ARCHIVE_MAGIC: &[u8; 8] = b"!<arch>\n";
const HEADER_LEN: usize = 60;
const HEADER_TRAILER: &[u8; 2] = b"`\n";
const BSD_EXTENDED_PREFIX: &str = "#1/";
const BSD_SYMDEF_PREFIX: &str = "__.SYMDEF";
const GNU_SYM64_NAME: &str = "/SYM64/";
const LIBRARY_INFO_BYTES: usize = 36;

struct MemberHeader {
    raw_name: String,
    resolved_name: String,
    payload_offset: u64,
    payload_len: usize,
    next_offset: u64,
}

struct SymbolEntry {
    object: String,
    member_offset: u64,
}

struct ArchiveIndex {
    entries: BTreeMap<String, SymbolEntry>,
    long_names: Option<Vec<u8>>,
}

/// Reads the archive symbol index of an ELF, Mach-O or COFF static archive and
/// maps each exported symbol to its defining object member name.
///
/// # Errors
///
/// Returns an error string when the file cannot be read or is not a valid archive.
pub fn archive_defined_symbols(path: &Path) -> Result<BTreeMap<String, String>, String> {
    let (mut file, file_len) = open_archive(path)?;
    let index = parse_archive_symbol_index(&mut file, file_len, path, None)?;
    Ok(index
        .entries
        .into_iter()
        .map(|(sym, entry)| (sym, entry.object))
        .collect())
}

/// Extracts `(abi_version, interface_hash)` from the `bn_library_info` symbol
/// defined in an ELF64, Mach-O 64, or COFF static archive member.
///
/// # Errors
///
/// Returns an error string when the archive cannot be read or is malformed.
pub fn archive_library_info(path: &Path, symbol: &str) -> Result<Option<(u32, [u8; 32])>, String> {
    let (mut file, file_len) = open_archive(path)?;
    let wanted = HashSet::from([symbol]);
    let index = parse_archive_symbol_index(&mut file, file_len, path, Some(&wanted))?;
    read_library_info_from_open(&mut file, file_len, path, &index, symbol)
}

fn read_library_info_from_open(
    file: &mut fs::File,
    file_len: u64,
    path: &Path,
    index: &ArchiveIndex,
    symbol: &str,
) -> Result<Option<(u32, [u8; 32])>, String> {
    let Some(entry) = index.entries.get(symbol) else {
        return Ok(None);
    };
    let Some(member) = read_member_header(
        file,
        file_len,
        entry.member_offset,
        index.long_names.as_deref(),
    ) else {
        return Err(format!("{}:member", path.display()));
    };
    let Some(payload) = read_member_payload(file, &member, MAX_OBJECT_BYTES) else {
        return Err(format!("{}:member", path.display()));
    };
    let Some(raw) = relocatable_symbol(&payload, symbol, LIBRARY_INFO_BYTES) else {
        return Ok(None);
    };
    let abi_version = u32::from_le_bytes([raw[0], raw[1], raw[2], raw[3]]);
    let mut hash = [0u8; 32];
    hash.copy_from_slice(&raw[4..36]);
    Ok(Some((abi_version, hash)))
}

/// Cross-checks every required native member symbol, native handle destroy
fn required_archive_symbols<'a>(table: &'a BindingTable, info_symbol: &'a str) -> HashSet<&'a str> {
    let mut wanted = HashSet::with_capacity(table.members.len() + table.handles.len() + 1);
    for binding in table.members.values() {
        if let MemberBinding::Native(native) = binding {
            wanted.insert(native.symbol.as_str());
        }
    }
    for HandleBinding::Arc { destructor } in table.handles.values() {
        wanted.insert(destructor.as_str());
    }
    wanted.insert(info_symbol);
    wanted
}

/// Verifies every declared native symbol, handle destructor, ABI version, and
/// symbol, and `bn_<lib>_library_info` (`abi_version` and `interface_hash`) of
/// `table` against `archive_path`.
///
/// # Errors
///
/// Returns a catalog-formatted detail string on any missing symbol or mismatch.
pub fn verify_archive_against_binding(
    archive_path: &Path,
    table: &BindingTable,
) -> Result<(), String> {
    let (mut file, file_len) = open_archive(archive_path).map_err(|detail| {
        bn_catalog::fill(
            "modules",
            "binding.error.archive_unreadable",
            &[("archive", &table.archive), ("detail", &detail)],
        )
    })?;
    let info_symbol = library_info_symbol(&table.archive);
    let wanted = required_archive_symbols(table, &info_symbol);
    let index = parse_archive_symbol_index(&mut file, file_len, archive_path, Some(&wanted))
        .map_err(|detail| {
            bn_catalog::fill(
                "modules",
                "binding.error.archive_unreadable",
                &[("archive", &table.archive), ("detail", &detail)],
            )
        })?;
    for (member, binding) in &table.members {
        let MemberBinding::Native(native) = binding else {
            continue;
        };
        if !index.entries.contains_key(&native.symbol) {
            return Err(bn_catalog::fill(
                "modules",
                "binding.error.missing_symbol",
                &[
                    ("archive", &table.archive),
                    ("symbol", &native.symbol),
                    ("member", member),
                ],
            ));
        }
    }
    for (class, HandleBinding::Arc { destructor }) in &table.handles {
        if !index.entries.contains_key(destructor) {
            return Err(bn_catalog::fill(
                "modules",
                "binding.error.missing_symbol",
                &[
                    ("archive", &table.archive),
                    ("symbol", destructor),
                    ("member", class),
                ],
            ));
        }
    }
    let info = read_library_info_from_open(&mut file, file_len, archive_path, &index, &info_symbol)
        .map_err(|detail| {
            bn_catalog::fill(
                "modules",
                "binding.error.archive_unreadable",
                &[("archive", &table.archive), ("detail", &detail)],
            )
        })?;
    let Some((found_abi, found_hash)) = info else {
        return Err(bn_catalog::fill(
            "modules",
            "binding.error.missing_library_info",
            &[("archive", &table.archive), ("symbol", &info_symbol)],
        ));
    };
    let expected_abi = table.abi.unwrap_or(0);
    if found_abi != expected_abi {
        return Err(bn_catalog::fill(
            "modules",
            "binding.error.abi_mismatch",
            &[
                ("symbol", &info_symbol),
                ("archive", &table.archive),
                ("found", &found_abi.to_string()),
                ("expected", &expected_abi.to_string()),
            ],
        ));
    }
    if let Some(expected_hash) = table.interface_hash
        && found_hash != expected_hash
    {
        let found_hex = format_interface_hash(&found_hash);
        let expected_hex = format_interface_hash(&expected_hash);
        return Err(bn_catalog::fill(
            "modules",
            "binding.error.interface_hash_mismatch",
            &[
                ("symbol", &info_symbol),
                ("archive", &table.archive),
                ("found", &found_hex),
                ("expected", &expected_hex),
            ],
        ));
    }
    Ok(())
}

/// A static provider archive staged into a private build directory and verified
/// against every used binding that references it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct StagedArchive {
    /// Original path where the archive was discovered.
    pub source_path: PathBuf,
    /// Private staged copy inside the build directory passed to the linker.
    pub staged_path: PathBuf,
}

/// Outcome of the single search and verification pass for a used native archive.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum PreparedArchive {
    /// Found, staged into the private build directory, and verified.
    Staged(StagedArchive),
    /// Found and verified in place (when no staging directory was provided).
    VerifiedInPlace(PathBuf),
    /// Not found during the single archive search.
    Missing {
        /// The `<ARCHIVE>_LIB` environment variable name.
        setting: String,
        /// Every path searched, in order.
        searched: Vec<PathBuf>,
    },
    /// Invalid archive name or `<ARCHIVE>_LIB` setting.
    Invalid(String),
}

/// Searches and verifies every used native archive against its binding once.
/// When `stage_dir` is `Some`, each discovered archive is copied once into
/// `stage_dir` before verification so subsequent link steps read and link the
/// exact verified bytes without reopening the searched directory.
///
/// # Errors
///
/// Under `--sandbox` only the archives of the toolchain are searched.
///
/// # Errors
///
/// Returns `BINDING_INVALID` when a used native archive is present and cannot
/// be staged or lacks a required symbol or disagrees on ABI version or
/// interface hash.
pub fn prepare_used_native_archives(
    frontend: &Frontend,
    options: &Options,
    prefer_release: bool,
    stage_dir: Option<&Path>,
) -> Result<BTreeMap<String, PreparedArchive>, Diagnostic> {
    let used_modules = used_library_modules(frontend.validated.as_module());
    let mut prepared: BTreeMap<String, PreparedArchive> = BTreeMap::new();
    for loaded in &frontend.graph.modules {
        if !used_modules.contains(&loaded.id.0) {
            continue;
        }
        let Some(table) = loaded.binding.as_deref() else {
            continue;
        };
        if table.archive.is_empty() {
            continue;
        }
        let binding_path = loaded.path.with_extension("binding");
        if let Some(existing) = prepared.get(&table.archive) {
            let verify_path = match existing {
                PreparedArchive::Staged(staged) => Some(staged.staged_path.as_path()),
                PreparedArchive::VerifiedInPlace(path) => Some(path.as_path()),
                PreparedArchive::Missing { .. } | PreparedArchive::Invalid(_) => None,
            };
            if let Some(path) = verify_path
                && let Err(detail) = verify_archive_against_binding(path, table)
            {
                return Err(binding_invalid_diagnostic(&binding_path, detail));
            }
            continue;
        }
        let search = if options.sandbox {
            search_toolchain_archive(&table.archive, prefer_release, WORKSPACE_CRATE_DIR)
        } else {
            search_library_archive(
                &table.archive,
                &options.library_paths,
                prefer_release,
                WORKSPACE_CRATE_DIR,
            )
        };
        match search {
            Ok(ArchiveSearch::Found(source_path)) => {
                let entry = if let Some(dir) = stage_dir {
                    let staged_path = dir.join(archive_file_name(&table.archive));
                    if let Err(detail) = stage_archive_file(&source_path, &staged_path) {
                        return Err(binding_invalid_diagnostic(
                            &binding_path,
                            bn_catalog::fill(
                                "modules",
                                "binding.error.archive_unreadable",
                                &[("archive", &table.archive), ("detail", &detail)],
                            ),
                        ));
                    }
                    if let Err(detail) = verify_archive_against_binding(&staged_path, table) {
                        return Err(binding_invalid_diagnostic(&binding_path, detail));
                    }
                    PreparedArchive::Staged(StagedArchive {
                        source_path,
                        staged_path,
                    })
                } else {
                    if let Err(detail) = verify_archive_against_binding(&source_path, table) {
                        return Err(binding_invalid_diagnostic(&binding_path, detail));
                    }
                    PreparedArchive::VerifiedInPlace(source_path)
                };
                prepared.insert(table.archive.clone(), entry);
            }
            Ok(ArchiveSearch::Missing { setting, searched }) => {
                prepared.insert(
                    table.archive.clone(),
                    PreparedArchive::Missing { setting, searched },
                );
            }
            Err(message) => {
                prepared.insert(table.archive.clone(), PreparedArchive::Invalid(message));
            }
        }
    }
    Ok(prepared)
}

/// Verifies every used native archive against its binding: the archive
/// [`search_library_archive`] finds, the one `bnc` links with the same
/// `prefer_release`. An archive found nowhere is left to the link step.
///
/// # Errors
///
/// Returns `BINDING_INVALID` when a used native archive is present and lacks a
/// required symbol or disagrees on ABI version or interface hash.
pub fn check_used_native_archives(
    frontend: &Frontend,
    options: &Options,
    prefer_release: bool,
) -> Result<(), Diagnostic> {
    prepare_used_native_archives(frontend, options, prefer_release, None).map(|_| ())
}

/// Builds a structured `BINDING_INVALID` diagnostic for `binding_path` and `detail`.
#[must_use]
pub fn binding_invalid_diagnostic(binding_path: &Path, detail: String) -> Diagnostic {
    let span = Span::unknown();
    let path_text = binding_path.display().to_string();
    Diagnostic::structured(
        DiagId::BINDING_INVALID,
        vec![
            ("path".into(), path_text.into()),
            ("detail".into(), detail.clone().into()),
        ],
        vec![Label {
            span,
            style: LabelStyle::Primary,
            text: None,
        }],
    )
    .unwrap_or_else(|_| Diagnostic {
        code: DiagId::BINDING_INVALID.code(),
        message: detail.into(),
        span,
        structured: None,
    })
}

/// Refuses a program that imports a library which runs native code the program
/// chooses; for a program under `--sandbox`, which cannot confine that code.
///
/// # Errors
///
/// Returns the refusal naming the first such library.
pub fn refuse_chosen_native_code(frontend: &Frontend) -> Result<(), LoadRefusal> {
    for loaded in &frontend.graph.modules {
        if loaded
            .binding
            .as_deref()
            .is_some_and(BindingTable::runs_chosen_native_code)
        {
            let library = loaded
                .path
                .file_stem()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default();
            return Err(LoadRefusal::SandboxNativeCode { library });
        }
    }
    Ok(())
}

/// Refuses, for a program under `--sandbox`, an archive that
/// [`prepare_used_native_archives`] did not find in the toolchain.
///
/// # Errors
///
/// Returns the refusal naming the first such archive.
pub fn refuse_archive_outside_toolchain(
    prepared: &BTreeMap<String, PreparedArchive>,
) -> Result<(), LoadRefusal> {
    match prepared
        .iter()
        .find(|(_, found)| matches!(found, PreparedArchive::Missing { .. }))
    {
        Some((archive, _)) => Err(LoadRefusal::SandboxOrigin {
            archive: archive.clone(),
        }),
        None => Ok(()),
    }
}

/// Prints `refusal` as `bni run` does and returns the exit status of a refused
/// library.
#[must_use]
pub fn report_load_refusal(refusal: &LoadRefusal) -> ExitCode {
    crate::error_line!("{}", bn_native_loader::format_diagnostic(refusal));
    tool_error()
}

/// The ids of the library modules whose native members `module` calls.
#[must_use]
pub fn used_library_modules(module: &bn_ir::Module) -> BTreeSet<u32> {
    let callees = CalleeTable::new(module);
    let mut used = BTreeSet::new();
    for function in &module.functions {
        for block in &function.blocks {
            for instruction in &block.instructions {
                if let Instruction::Constant {
                    value: Constant::Function(name),
                    ..
                } = instruction
                    && let Some(Callee::Library {
                        module: lib_id,
                        binding: Some(MemberBinding::Native(_)),
                        ..
                    }) = callees.callee(name)
                {
                    used.insert(lib_id.0);
                }
            }
        }
    }
    used
}

fn open_archive(path: &Path) -> Result<(fs::File, u64), String> {
    let mut file = fs::File::open(path).map_err(|error| format!("{}:{error}", path.display()))?;
    let file_len = file
        .metadata()
        .map_err(|error| format!("{}:{error}", path.display()))?
        .len();
    if file_len < u64::try_from(ARCHIVE_MAGIC.len()).unwrap_or(u64::MAX) {
        return Err(format!("{}:archive", path.display()));
    }
    let mut magic = [0u8; ARCHIVE_MAGIC.len()];
    file.read_exact(&mut magic)
        .map_err(|error| format!("{}:{error}", path.display()))?;
    if &magic != ARCHIVE_MAGIC {
        return Err(format!("{}:archive", path.display()));
    }
    Ok((file, file_len))
}

fn parse_archive_symbol_index(
    file: &mut fs::File,
    file_len: u64,
    path: &Path,
    wanted: Option<&HashSet<&str>>,
) -> Result<ArchiveIndex, String> {
    let long_names = find_long_name_table(file, file_len);
    let magic_len = u64::try_from(ARCHIVE_MAGIC.len()).unwrap_or(8);
    let first = read_member_header(file, file_len, magic_len, long_names.as_deref())
        .ok_or_else(|| format!("{}:header", path.display()))?;
    if first.resolved_name.starts_with(BSD_SYMDEF_PREFIX) {
        let payload = read_member_payload(file, &first, MAX_SYMTAB_BYTES)
            .ok_or_else(|| format!("{}:symdef", path.display()))?;
        let entries = parse_bsd_symdef(file, file_len, &payload, long_names.as_deref(), wanted)
            .ok_or_else(|| format!("{}:symdef", path.display()))?;
        return Ok(ArchiveIndex {
            entries,
            long_names,
        });
    }
    if first.raw_name == "/" {
        let payload = read_member_payload(file, &first, MAX_SYMTAB_BYTES)
            .ok_or_else(|| format!("{}:symtab", path.display()))?;
        let entries =
            parse_gnu_or_coff_symtab(file, file_len, &payload, long_names.as_deref(), 4, wanted)
                .ok_or_else(|| format!("{}:symtab", path.display()))?;
        return Ok(ArchiveIndex {
            entries,
            long_names,
        });
    }
    if first.raw_name == GNU_SYM64_NAME {
        let payload = read_member_payload(file, &first, MAX_SYMTAB_BYTES)
            .ok_or_else(|| format!("{}:sym64", path.display()))?;
        let entries =
            parse_gnu_or_coff_symtab(file, file_len, &payload, long_names.as_deref(), 8, wanted)
                .ok_or_else(|| format!("{}:sym64", path.display()))?;
        return Ok(ArchiveIndex {
            entries,
            long_names,
        });
    }
    Ok(ArchiveIndex {
        entries: BTreeMap::new(),
        long_names,
    })
}

fn find_long_name_table(file: &mut fs::File, file_len: u64) -> Option<Vec<u8>> {
    let mut offset = u64::try_from(ARCHIVE_MAGIC.len()).ok()?;
    for _ in 0..4 {
        let member = read_member_header(file, file_len, offset, None)?;
        if member.raw_name == "//" {
            return read_member_payload(file, &member, MAX_SYMTAB_BYTES);
        }
        offset = member.next_offset;
    }
    None
}

fn read_member_header(
    file: &mut fs::File,
    file_len: u64,
    offset: u64,
    long_names: Option<&[u8]>,
) -> Option<MemberHeader> {
    let header_len_u64 = u64::try_from(HEADER_LEN).ok()?;
    let body_start = offset.checked_add(header_len_u64)?;
    if body_start > file_len {
        return None;
    }
    file.seek(SeekFrom::Start(offset)).ok()?;
    let mut header = [0u8; HEADER_LEN];
    file.read_exact(&mut header).ok()?;
    if header.get(58..60) != Some(HEADER_TRAILER) {
        return None;
    }
    let raw_name = std::str::from_utf8(header.get(0..16)?)
        .ok()?
        .trim_end()
        .to_owned();
    let size_text = std::str::from_utf8(header.get(48..58)?).ok()?.trim();
    let size = size_text.parse::<u64>().ok()?;
    let body_end = body_start.checked_add(size)?;
    if body_end > file_len {
        return None;
    }
    let next_offset = body_end.saturating_add(size & 1);
    if let Some(ext_text) = raw_name.strip_prefix(BSD_EXTENDED_PREFIX) {
        let ext_len = ext_text.parse::<usize>().ok()?;
        if ext_len > MAX_ARCHIVE_MEMBER_NAME_BYTES {
            return None;
        }
        let ext_len_u64 = u64::try_from(ext_len).ok()?;
        if ext_len_u64 > size {
            return None;
        }
        let mut name_bytes = vec![0u8; ext_len];
        file.read_exact(&mut name_bytes).ok()?;
        let resolved_name = std::str::from_utf8(&name_bytes)
            .ok()?
            .trim_end_matches('\0')
            .to_owned();
        let payload_offset = body_start.checked_add(ext_len_u64)?;
        let payload_len = usize::try_from(size.checked_sub(ext_len_u64)?).ok()?;
        return Some(MemberHeader {
            raw_name,
            resolved_name,
            payload_offset,
            payload_len,
            next_offset,
        });
    }
    let resolved_name = resolve_gnu_name(&raw_name, long_names);
    let payload_len = usize::try_from(size).ok()?;
    Some(MemberHeader {
        raw_name,
        resolved_name,
        payload_offset: body_start,
        payload_len,
        next_offset,
    })
}

fn read_member_payload(
    file: &mut fs::File,
    header: &MemberHeader,
    max_bytes: usize,
) -> Option<Vec<u8>> {
    if header.payload_len > max_bytes {
        return None;
    }
    file.seek(SeekFrom::Start(header.payload_offset)).ok()?;
    let mut payload = vec![0u8; header.payload_len];
    file.read_exact(&mut payload).ok()?;
    Some(payload)
}

fn resolve_gnu_name(raw_name: &str, long_names: Option<&[u8]>) -> String {
    if let Some(offset_text) = raw_name.strip_prefix('/')
        && !offset_text.is_empty()
        && offset_text.bytes().all(|byte| byte.is_ascii_digit())
        && let Ok(start) = offset_text.parse::<usize>()
        && let Some(table) = long_names
        && let Some(slice) = table.get(start..)
    {
        let end = slice
            .iter()
            .position(|&byte| byte == b'\n' || byte == b'\0')
            .unwrap_or(slice.len());
        if let Ok(text) = std::str::from_utf8(slice.get(..end).unwrap_or_default()) {
            return text.trim_end_matches(['/', '\r']).to_owned();
        }
    }
    raw_name.trim_end_matches('/').to_owned()
}

const MAX_ARCHIVE_SYMBOLS: usize = 524_288;
const MAX_ARCHIVE_SYMBOL_NAME_BYTES: usize = 4_096;
const MAX_ARCHIVE_MEMBER_NAME_BYTES: usize = 4_096;
const MAX_ARCHIVE_INDEX_BYTES: usize = 64 * 1024 * 1024;

fn cached_member_name(
    file: &mut fs::File,
    file_len: u64,
    member_offset: u64,
    long_names: Option<&[u8]>,
    cache: &mut BTreeMap<u64, String>,
) -> Option<String> {
    if let Some(existing) = cache.get(&member_offset) {
        return Some(existing.clone());
    }
    let resolved = read_member_header(file, file_len, member_offset, long_names)?.resolved_name;
    if resolved.len() > MAX_ARCHIVE_MEMBER_NAME_BYTES {
        return None;
    }
    cache.insert(member_offset, resolved.clone());
    Some(resolved)
}

fn parse_bsd_symdef(
    file: &mut fs::File,
    file_len: u64,
    payload: &[u8],
    long_names: Option<&[u8]>,
    wanted: Option<&HashSet<&str>>,
) -> Option<BTreeMap<String, SymbolEntry>> {
    let ranlib_bytes = usize::try_from(read_u32_le(payload, 0)?).ok()?;
    let entries_end = 4usize.checked_add(ranlib_bytes)?;
    let entries = payload.get(4..entries_end)?;
    let strtab_bytes = usize::try_from(read_u32_le(payload, entries_end)?).ok()?;
    let strtab_start = entries_end.checked_add(4)?;
    let strtab = payload.get(strtab_start..strtab_start.checked_add(strtab_bytes)?)?;
    let mut symbols = BTreeMap::new();
    let mut member_names = BTreeMap::new();
    let mut total_bytes = 0usize;
    let mut cursor = 0usize;
    let mut scanned = 0usize;
    while cursor.checked_add(8)? <= entries.len() {
        if scanned >= MAX_ARCHIVE_SYMBOLS {
            return None;
        }
        scanned = scanned.saturating_add(1);
        let strx = usize::try_from(read_u32_le(entries, cursor)?).ok()?;
        let member_offset = u64::from(read_u32_le(entries, cursor.checked_add(4)?)?);
        cursor = cursor.checked_add(8)?;
        let raw_symbol = read_c_string_bounded(strtab.get(strx..)?, MAX_ARCHIVE_SYMBOL_NAME_BYTES)?;
        let normalized = normalize_macho_symbol(raw_symbol);
        if wanted.is_some_and(|set| !set.contains(normalized)) {
            continue;
        }
        let object =
            cached_member_name(file, file_len, member_offset, long_names, &mut member_names)?;
        let owned = normalized.to_owned();
        total_bytes = total_bytes
            .checked_add(owned.len())?
            .checked_add(object.len())?;
        if total_bytes > MAX_ARCHIVE_INDEX_BYTES {
            return None;
        }
        symbols.insert(
            owned,
            SymbolEntry {
                object,
                member_offset,
            },
        );
    }
    Some(symbols)
}

fn parse_gnu_or_coff_symtab(
    file: &mut fs::File,
    file_len: u64,
    payload: &[u8],
    long_names: Option<&[u8]>,
    word_bytes: usize,
    wanted: Option<&HashSet<&str>>,
) -> Option<BTreeMap<String, SymbolEntry>> {
    let count = if word_bytes == 8 {
        usize::try_from(read_u64_be(payload, 0)?).ok()?
    } else {
        usize::try_from(read_u32_be(payload, 0)?).ok()?
    };
    if count > MAX_ARCHIVE_SYMBOLS {
        return None;
    }
    let offsets_bytes = count.checked_mul(word_bytes)?;
    let strings_start = word_bytes.checked_add(offsets_bytes)?;
    let mut strings = payload.get(strings_start..)?;
    let mut symbols = BTreeMap::new();
    let mut member_names = BTreeMap::new();
    let mut total_bytes = 0usize;
    for index in 0..count {
        let slot = word_bytes.checked_add(index.checked_mul(word_bytes)?)?;
        let member_offset = if word_bytes == 8 {
            read_u64_be(payload, slot)?
        } else {
            u64::from(read_u32_be(payload, slot)?)
        };
        let raw_symbol = read_c_string_bounded(strings, MAX_ARCHIVE_SYMBOL_NAME_BYTES)?;
        let skip = raw_symbol.len().checked_add(1)?;
        strings = strings.get(skip..)?;
        if wanted.is_some_and(|set| !set.contains(raw_symbol)) {
            continue;
        }
        let object =
            cached_member_name(file, file_len, member_offset, long_names, &mut member_names)?;
        let owned = raw_symbol.to_owned();
        total_bytes = total_bytes
            .checked_add(owned.len())?
            .checked_add(object.len())?;
        if total_bytes > MAX_ARCHIVE_INDEX_BYTES {
            return None;
        }
        symbols.insert(
            owned,
            SymbolEntry {
                object,
                member_offset,
            },
        );
    }
    Some(symbols)
}

fn read_c_string_bounded(bytes: &[u8], max_len: usize) -> Option<&str> {
    let limit = bytes.len().min(max_len.saturating_add(1));
    let end = bytes.get(..limit)?.iter().position(|&byte| byte == 0)?;
    if end > max_len {
        return None;
    }
    std::str::from_utf8(bytes.get(..end)?).ok()
}

fn read_u32_be(bytes: &[u8], offset: usize) -> Option<u32> {
    let slice = bytes.get(offset..offset.checked_add(4)?)?;
    Some(u32::from_be_bytes(slice.try_into().ok()?))
}

fn read_u64_be(bytes: &[u8], offset: usize) -> Option<u64> {
    let slice = bytes.get(offset..offset.checked_add(8)?)?;
    Some(u64::from_be_bytes(slice.try_into().ok()?))
}

#[cfg(test)]
#[path = "native_archive_tests.rs"]
mod tests;

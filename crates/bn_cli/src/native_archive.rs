// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Static archive symbol-table and `bn_<lib>_library_info` inspection shared by
//! `bni check` and `bnc` (ELF, Mach-O BSD `__.SYMDEF`, and COFF `.lib`).

use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fs;
use std::io::Read as _;
use std::path::{Path, PathBuf};

use bn_diag::{DiagId, Diagnostic, Label, LabelStyle};
use bn_ir::binding::{
    BindingTable, HandleBinding, MemberBinding, format_interface_hash, library_info_symbol,
};
use bn_ir::callee::{Callee, CalleeTable};
use bn_ir::{Constant, Instruction};
use bn_native_loader::object_file::{normalize_symbol, read_u32_le, relocatable_symbol};
use bn_source::{Position, Revision, SourceId, Span};

use crate::frontend::Frontend;
use crate::options::Options;

const MAX_ARCHIVE_BYTES: u64 = 128 * 1024 * 1024;
const ARCHIVE_MAGIC: &[u8; 8] = b"!<arch>\n";
const HEADER_LEN: usize = 60;
const HEADER_TRAILER: &[u8; 2] = b"`\n";
const BSD_EXTENDED_PREFIX: &str = "#1/";
const BSD_SYMDEF_PREFIX: &str = "__.SYMDEF";
const GNU_SYM64_NAME: &str = "/SYM64/";
const LIBRARY_INFO_BYTES: usize = 36;

struct ArchiveMember<'a> {
    raw_name: &'a str,
    resolved_name: String,
    payload: &'a [u8],
    next_offset: usize,
}

struct SymbolEntry {
    object: String,
    member_offset: usize,
}

/// Reads the archive symbol index of an ELF, Mach-O or COFF static archive and
/// maps each exported symbol to its defining object member name.
///
/// # Errors
///
/// Returns an error string when the file cannot be read or is not a valid archive.
pub fn archive_defined_symbols(path: &Path) -> Result<BTreeMap<String, String>, String> {
    let bytes = read_archive_bytes(path)?;
    let entries = parse_archive_symbol_index(&bytes, path)?;
    Ok(entries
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
    let bytes = read_archive_bytes(path)?;
    let entries = parse_archive_symbol_index(&bytes, path)?;
    let Some(entry) = entries.get(symbol) else {
        return Ok(None);
    };
    let long_names = find_long_name_table(&bytes);
    let Some(member) = parse_member(&bytes, entry.member_offset, long_names) else {
        return Err(format!("{}:member", path.display()));
    };
    let Some(raw) = relocatable_symbol(member.payload, symbol, LIBRARY_INFO_BYTES) else {
        return Ok(None);
    };
    let abi_version = u32::from_le_bytes([raw[0], raw[1], raw[2], raw[3]]);
    let mut hash = [0u8; 32];
    hash.copy_from_slice(&raw[4..36]);
    Ok(Some((abi_version, hash)))
}

/// Locates a static library archive using `<ARCHIVE>_LIB`, `--library-path`,
/// `BN_HOME/share/bn/lib`, and executable-relative library directories.
///
/// # Errors
///
/// Returns an error string when the archive name is invalid or `<ARCHIVE>_LIB`
/// points to a missing path.
pub fn locate_library_archive(
    archive: &str,
    library_paths: &[PathBuf],
    prefer_release: bool,
) -> Result<Option<PathBuf>, String> {
    if archive.is_empty()
        || !archive
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
    {
        return Err(bn_catalog::fill(
            "cli",
            "msg.native_archive_invalid",
            &[("archive", &archive)],
        ));
    }
    let setting = format!("{}_LIB", archive.to_ascii_uppercase());
    if let Some(path) = env::var_os(&setting) {
        let path = PathBuf::from(path);
        if path.is_file() {
            return Ok(Some(path));
        }
        return Err(bn_catalog::fill(
            "cli",
            "msg.native_archive_override_invalid",
            &[("setting", &setting), ("path", &path.display())],
        ));
    }
    let file_name = if cfg!(windows) {
        format!("{archive}.lib")
    } else {
        format!("lib{archive}.a")
    };
    for directory in library_paths {
        let path = directory.join(&file_name);
        if path.is_file() {
            return Ok(Some(path));
        }
    }
    if let Some(home) =
        env::var_os(bn_catalog::text("cli", "msg.bn_home")).filter(|value| !value.is_empty())
    {
        let path = PathBuf::from(home).join("share/bn/lib").join(&file_name);
        if path.is_file() {
            return Ok(Some(path));
        }
    }
    Ok(find_static_lib(&file_name, prefer_release))
}

/// Cross-checks every required native member symbol, native handle destroy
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
    let symbols = archive_defined_symbols(archive_path).map_err(|detail| {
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
        if !symbols.contains_key(&native.symbol) {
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
        if !symbols.contains_key(destructor) {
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
    let info_symbol = library_info_symbol(&table.archive);
    let info = archive_library_info(archive_path, &info_symbol).map_err(|detail| {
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

/// Verifies every used native archive reachable by `bni check`.
///
/// # Errors
///
/// Returns `BINDING_INVALID` when a used native archive is present and lacks a
/// required symbol or disagrees on ABI version or interface hash.
pub fn check_used_native_archives(
    frontend: &Frontend,
    options: &Options,
) -> Result<(), Diagnostic> {
    let used_modules = used_library_modules(frontend.validated.as_module());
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
        let Ok(Some(archive_path)) =
            locate_library_archive(&table.archive, &options.library_paths, false)
        else {
            continue;
        };
        if let Err(detail) = verify_archive_against_binding(&archive_path, table) {
            return Err(binding_invalid_diagnostic(&binding_path, detail));
        }
    }
    Ok(())
}

/// Builds a structured `BINDING_INVALID` diagnostic for `binding_path` and `detail`.
#[must_use]
pub fn binding_invalid_diagnostic(binding_path: &Path, detail: String) -> Diagnostic {
    let position = Position {
        source_id: SourceId::UNKNOWN,
        revision: Revision::UNKNOWN,
        offset: 0,
        line: 1,
        column: 1,
    };
    let span = Span {
        start: position,
        end: position,
    };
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

fn used_library_modules(module: &bn_ir::Module) -> BTreeSet<u32> {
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

fn find_static_lib(file_name: &str, prefer_release: bool) -> Option<PathBuf> {
    let mut candidates = Vec::new();
    if let Ok(exe) = env::current_exe()
        && let Some(dir) = exe.parent()
    {
        candidates.push(dir.join(file_name));
        if let Some(parent) = dir.parent() {
            candidates.push(parent.join("lib").join(file_name));
            candidates.push(parent.join(file_name));
            if prefer_release {
                candidates.push(parent.join("release").join(file_name));
                candidates.push(parent.join("debug").join(file_name));
            } else {
                candidates.push(parent.join("debug").join(file_name));
                candidates.push(parent.join("release").join(file_name));
            }
        }
    }
    candidates.into_iter().find(|path| path.is_file())
}

fn read_archive_bytes(path: &Path) -> Result<Vec<u8>, String> {
    let file = fs::File::open(path).map_err(|error| format!("{}:{error}", path.display()))?;
    let mut bytes = Vec::new();
    file.take(MAX_ARCHIVE_BYTES)
        .read_to_end(&mut bytes)
        .map_err(|error| format!("{}:{error}", path.display()))?;
    if bytes.get(..ARCHIVE_MAGIC.len()) != Some(ARCHIVE_MAGIC) {
        return Err(format!("{}:archive", path.display()));
    }
    Ok(bytes)
}

fn parse_archive_symbol_index(
    bytes: &[u8],
    path: &Path,
) -> Result<BTreeMap<String, SymbolEntry>, String> {
    let long_names = find_long_name_table(bytes);
    let first = parse_member(bytes, ARCHIVE_MAGIC.len(), long_names)
        .ok_or_else(|| format!("{}:header", path.display()))?;
    if first.resolved_name.starts_with(BSD_SYMDEF_PREFIX) {
        return parse_bsd_symdef(bytes, first.payload, long_names)
            .ok_or_else(|| format!("{}:symdef", path.display()));
    }
    if first.raw_name == "/" {
        return parse_gnu_or_coff_symtab(bytes, first.payload, long_names, 4)
            .ok_or_else(|| format!("{}:symtab", path.display()));
    }
    if first.raw_name == GNU_SYM64_NAME {
        return parse_gnu_or_coff_symtab(bytes, first.payload, long_names, 8)
            .ok_or_else(|| format!("{}:sym64", path.display()));
    }
    Ok(BTreeMap::new())
}

fn find_long_name_table(bytes: &[u8]) -> Option<&[u8]> {
    let mut offset = ARCHIVE_MAGIC.len();
    for _ in 0..4 {
        let member = parse_member(bytes, offset, None)?;
        if member.raw_name == "//" {
            return Some(member.payload);
        }
        offset = member.next_offset;
    }
    None
}

fn parse_member<'a>(
    bytes: &'a [u8],
    offset: usize,
    long_names: Option<&'a [u8]>,
) -> Option<ArchiveMember<'a>> {
    let header = bytes.get(offset..offset.checked_add(HEADER_LEN)?)?;
    if header.get(58..60) != Some(HEADER_TRAILER) {
        return None;
    }
    let raw_name = std::str::from_utf8(header.get(0..16)?).ok()?.trim_end();
    let size_text = std::str::from_utf8(header.get(48..58)?).ok()?.trim();
    let size = size_text.parse::<usize>().ok()?;
    let body_start = offset.checked_add(HEADER_LEN)?;
    let body_end = body_start.checked_add(size)?;
    let body = bytes.get(body_start..body_end)?;
    let next_offset = body_end.saturating_add(size & 1);
    if let Some(ext_text) = raw_name.strip_prefix(BSD_EXTENDED_PREFIX) {
        let ext_len = ext_text.parse::<usize>().ok()?;
        let name_bytes = body.get(..ext_len)?;
        let resolved_name = std::str::from_utf8(name_bytes)
            .ok()?
            .trim_end_matches('\0')
            .to_owned();
        let payload = body.get(ext_len..)?;
        return Some(ArchiveMember {
            raw_name,
            resolved_name,
            payload,
            next_offset,
        });
    }
    let resolved_name = resolve_gnu_name(raw_name, long_names);
    Some(ArchiveMember {
        raw_name,
        resolved_name,
        payload: body,
        next_offset,
    })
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

const MAX_ARCHIVE_SYMBOLS: usize = 65_536;
const MAX_ARCHIVE_SYMBOL_NAME_BYTES: usize = 4_096;
const MAX_ARCHIVE_MEMBER_NAME_BYTES: usize = 4_096;
const MAX_ARCHIVE_INDEX_BYTES: usize = 16 * 1024 * 1024;

fn cached_member_name(
    archive: &[u8],
    member_offset: usize,
    long_names: Option<&[u8]>,
    cache: &mut BTreeMap<usize, String>,
) -> Option<String> {
    if let Some(existing) = cache.get(&member_offset) {
        return Some(existing.clone());
    }
    let resolved = parse_member(archive, member_offset, long_names)?.resolved_name;
    if resolved.len() > MAX_ARCHIVE_MEMBER_NAME_BYTES {
        return None;
    }
    cache.insert(member_offset, resolved.clone());
    Some(resolved)
}

fn parse_bsd_symdef(
    archive: &[u8],
    payload: &[u8],
    long_names: Option<&[u8]>,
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
    while cursor.checked_add(8)? <= entries.len() {
        if symbols.len() >= MAX_ARCHIVE_SYMBOLS {
            return None;
        }
        let strx = usize::try_from(read_u32_le(entries, cursor)?).ok()?;
        let member_offset = usize::try_from(read_u32_le(entries, cursor.checked_add(4)?)?).ok()?;
        let raw_symbol = read_c_string_bounded(strtab.get(strx..)?, MAX_ARCHIVE_SYMBOL_NAME_BYTES)?;
        let object = cached_member_name(archive, member_offset, long_names, &mut member_names)?;
        let normalized = normalize_symbol(raw_symbol).to_owned();
        total_bytes = total_bytes
            .checked_add(normalized.len())?
            .checked_add(object.len())?;
        if total_bytes > MAX_ARCHIVE_INDEX_BYTES {
            return None;
        }
        symbols.insert(
            normalized,
            SymbolEntry {
                object,
                member_offset,
            },
        );
        cursor = cursor.checked_add(8)?;
    }
    Some(symbols)
}

fn parse_gnu_or_coff_symtab(
    archive: &[u8],
    payload: &[u8],
    long_names: Option<&[u8]>,
    word_bytes: usize,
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
            usize::try_from(read_u64_be(payload, slot)?).ok()?
        } else {
            usize::try_from(read_u32_be(payload, slot)?).ok()?
        };
        let raw_symbol = read_c_string_bounded(strings, MAX_ARCHIVE_SYMBOL_NAME_BYTES)?;
        let skip = raw_symbol.len().checked_add(1)?;
        strings = strings.get(skip..)?;
        let object = cached_member_name(archive, member_offset, long_names, &mut member_names)?;
        let normalized = normalize_symbol(raw_symbol).to_owned();
        total_bytes = total_bytes
            .checked_add(normalized.len())?
            .checked_add(object.len())?;
        if total_bytes > MAX_ARCHIVE_INDEX_BYTES {
            return None;
        }
        symbols.insert(
            normalized,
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

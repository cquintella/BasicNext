// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Static archive symbol-table inspection and runtime ownership provenance at
//! the final link boundary (ELF, Mach-O BSD `__.SYMDEF` and COFF `.lib`).

use std::collections::BTreeMap;
use std::fs;
use std::io::Read as _;
use std::path::{Path, PathBuf};

const MAX_ARCHIVE_BYTES: u64 = 128 * 1024 * 1024;
const ARCHIVE_MAGIC: &[u8; 8] = b"!<arch>\n";
const HEADER_LEN: usize = 60;
const HEADER_TRAILER: &[u8; 2] = b"`\n";
const BSD_EXTENDED_PREFIX: &str = "#1/";
const BSD_SYMDEF_PREFIX: &str = "__.SYMDEF";
const GNU_SYM64_NAME: &str = "/SYM64/";
const RUNTIME_PREFIX: &str = "bn_rt_";
const REPORT_PREFIX: &str = "bn_report_";
const LAYOUT_VERIFIER_SYMBOL: &str = "bn_abi_verify_layout";
const STRING_OWNER_SYMBOL: &str = "bn_rt_str_release";
const ARC_OWNER_SYMBOL: &str = "bn_rt_arc_release";
const POLICY_OWNER_SYMBOL: &str = "bn_rt_policy_filesystem_root";
const REPORT_OWNER_SYMBOL: &str = "bn_report_set";

struct Member<'a> {
    raw_name: &'a str,
    resolved_name: String,
    payload: &'a [u8],
    next_offset: usize,
}

/// Checks that `bn_rt` owns the STRING, ARC, policy and report runtime
/// definitions and that no static provider archive defines a competing runtime
/// symbol. Returns the provenance detail for the companion link log.
pub(crate) fn verify_runtime_ownership(
    bn_rt_path: &Path,
    provider_archives: &[(String, PathBuf)],
) -> Result<String, String> {
    for (archive_name, archive_path) in provider_archives {
        let symbols = archive_defined_symbols(archive_path)?;
        for (symbol, object) in &symbols {
            if is_runtime_service_symbol(symbol) {
                return Err(format!("{archive_name}({object}):{symbol}"));
            }
        }
    }
    let rt_symbols = archive_defined_symbols(bn_rt_path)?;
    let rt_file = bn_rt_path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("bn_rt");
    let string_obj = require_symbol(&rt_symbols, rt_file, STRING_OWNER_SYMBOL)?;
    let arc_obj = require_symbol(&rt_symbols, rt_file, ARC_OWNER_SYMBOL)?;
    let policy_obj = require_symbol(&rt_symbols, rt_file, POLICY_OWNER_SYMBOL)?;
    let report_obj = require_symbol(&rt_symbols, rt_file, REPORT_OWNER_SYMBOL)?;
    Ok([
        format!("runtime={rt_file}"),
        format!("string={rt_file}:{string_obj}({STRING_OWNER_SYMBOL})"),
        format!("arc={rt_file}:{arc_obj}({ARC_OWNER_SYMBOL})"),
        format!("policy={rt_file}:{policy_obj}({POLICY_OWNER_SYMBOL})"),
        format!("report={rt_file}:{report_obj}({REPORT_OWNER_SYMBOL})"),
    ]
    .join(" "))
}

fn is_runtime_service_symbol(symbol: &str) -> bool {
    symbol.starts_with(RUNTIME_PREFIX)
        || symbol.starts_with(REPORT_PREFIX)
        || symbol == LAYOUT_VERIFIER_SYMBOL
}

fn require_symbol<'a>(
    symbols: &'a BTreeMap<String, String>,
    rt_file: &str,
    symbol: &str,
) -> Result<&'a str, String> {
    symbols
        .get(symbol)
        .map(String::as_str)
        .ok_or_else(|| format!("{rt_file}:{symbol}"))
}

/// Reads the archive symbol index of an ELF, Mach-O or COFF static archive and
/// maps each exported symbol to its defining object member name.
pub(crate) fn archive_defined_symbols(path: &Path) -> Result<BTreeMap<String, String>, String> {
    let file = fs::File::open(path).map_err(|error| format!("{}:{error}", path.display()))?;
    let mut bytes = Vec::new();
    file.take(MAX_ARCHIVE_BYTES)
        .read_to_end(&mut bytes)
        .map_err(|error| format!("{}:{error}", path.display()))?;
    if bytes.get(..ARCHIVE_MAGIC.len()) != Some(ARCHIVE_MAGIC) {
        return Err(format!("{}:archive", path.display()));
    }
    let long_names = find_long_name_table(&bytes);
    let first = parse_member(&bytes, ARCHIVE_MAGIC.len(), long_names)
        .ok_or_else(|| format!("{}:header", path.display()))?;
    if first.resolved_name.starts_with(BSD_SYMDEF_PREFIX) {
        return parse_bsd_symdef(&bytes, first.payload, long_names)
            .ok_or_else(|| format!("{}:symdef", path.display()));
    }
    if first.raw_name == "/" {
        return parse_gnu_or_coff_symtab(&bytes, first.payload, long_names, 4)
            .ok_or_else(|| format!("{}:symtab", path.display()));
    }
    if first.raw_name == GNU_SYM64_NAME {
        return parse_gnu_or_coff_symtab(&bytes, first.payload, long_names, 8)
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
) -> Option<Member<'a>> {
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
        return Some(Member {
            raw_name,
            resolved_name,
            payload,
            next_offset,
        });
    }
    let resolved_name = resolve_gnu_name(raw_name, long_names);
    Some(Member {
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

fn parse_bsd_symdef(
    archive: &[u8],
    payload: &[u8],
    long_names: Option<&[u8]>,
) -> Option<BTreeMap<String, String>> {
    let ranlib_bytes = usize::try_from(read_u32_le(payload, 0)?).ok()?;
    let entries_end = 4usize.checked_add(ranlib_bytes)?;
    let entries = payload.get(4..entries_end)?;
    let strtab_bytes = usize::try_from(read_u32_le(payload, entries_end)?).ok()?;
    let strtab_start = entries_end.checked_add(4)?;
    let strtab = payload.get(strtab_start..strtab_start.checked_add(strtab_bytes)?)?;
    let mut symbols = BTreeMap::new();
    let mut cursor = 0usize;
    while cursor.checked_add(8)? <= entries.len() {
        let strx = usize::try_from(read_u32_le(entries, cursor)?).ok()?;
        let member_offset = usize::try_from(read_u32_le(entries, cursor + 4)?).ok()?;
        let raw_symbol = read_c_string(strtab.get(strx..)?)?;
        let object = parse_member(archive, member_offset, long_names)?.resolved_name;
        drop(symbols.insert(normalize_symbol(raw_symbol), object));
        cursor += 8;
    }
    Some(symbols)
}

fn parse_gnu_or_coff_symtab(
    archive: &[u8],
    payload: &[u8],
    long_names: Option<&[u8]>,
    word_bytes: usize,
) -> Option<BTreeMap<String, String>> {
    let count = if word_bytes == 8 {
        usize::try_from(read_u64_be(payload, 0)?).ok()?
    } else {
        usize::try_from(read_u32_be(payload, 0)?).ok()?
    };
    let offsets_bytes = count.checked_mul(word_bytes)?;
    let strings_start = word_bytes.checked_add(offsets_bytes)?;
    let mut strings = payload.get(strings_start..)?;
    let mut symbols = BTreeMap::new();
    for index in 0..count {
        let slot = word_bytes.checked_add(index.checked_mul(word_bytes)?)?;
        let member_offset = if word_bytes == 8 {
            usize::try_from(read_u64_be(payload, slot)?).ok()?
        } else {
            usize::try_from(read_u32_be(payload, slot)?).ok()?
        };
        let raw_symbol = read_c_string(strings)?;
        let skip = raw_symbol.len().checked_add(1)?;
        strings = strings.get(skip..)?;
        let object = parse_member(archive, member_offset, long_names)?.resolved_name;
        drop(symbols.insert(normalize_symbol(raw_symbol), object));
    }
    Some(symbols)
}

fn normalize_symbol(raw: &str) -> String {
    if let Some(stripped) = raw.strip_prefix('_')
        && stripped.starts_with("bn_")
    {
        return stripped.to_owned();
    }
    raw.to_owned()
}

fn read_c_string(bytes: &[u8]) -> Option<&str> {
    let end = bytes.iter().position(|&byte| byte == 0)?;
    std::str::from_utf8(bytes.get(..end)?).ok()
}

fn read_u32_le(bytes: &[u8], offset: usize) -> Option<u32> {
    let slice = bytes.get(offset..offset.checked_add(4)?)?;
    Some(u32::from_le_bytes(slice.try_into().ok()?))
}

fn read_u32_be(bytes: &[u8], offset: usize) -> Option<u32> {
    let slice = bytes.get(offset..offset.checked_add(4)?)?;
    Some(u32::from_be_bytes(slice.try_into().ok()?))
}

fn read_u64_be(bytes: &[u8], offset: usize) -> Option<u64> {
    let slice = bytes.get(offset..offset.checked_add(8)?)?;
    Some(u64::from_be_bytes(slice.try_into().ok()?))
}

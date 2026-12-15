// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Catalog keys. A text the
//! code names by `bn_catalog::text`, `fill` or `words` (or, inside
//! `bn_core_log`, by its `catalog::` wrappers) exists in its
//! `share/bn/catalog/<domain>.txt`; and every entry of a catalog file is
//! named somewhere in production code (by such a call, or as a key literal
//! in a table the code walks).

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

fn rust_sources(directory: &Path, files: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(directory) else {
        return;
    };
    let mut entries: Vec<PathBuf> = entries.map(|entry| entry.expect("entry").path()).collect();
    entries.sort();
    for path in entries {
        if path.is_dir() {
            rust_sources(&path, files);
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            files.push(path);
        }
    }
}

/// The string literals that follow `start` in `source`, up to `count`.
fn literals_after(source: &str, start: usize, count: usize) -> Vec<String> {
    let mut found = Vec::new();
    let mut rest = &source[start..];
    while found.len() < count {
        let Some(open) = rest.find(['"', ')']) else {
            break;
        };
        if rest.as_bytes()[open] == b')' {
            break;
        }
        let body = &rest[open + 1..];
        let Some(close) = body.find('"') else {
            break;
        };
        found.push(body[..close].to_owned());
        rest = &body[close + 1..];
    }
    found
}

#[derive(Debug, Eq, PartialEq)]
enum LexToken {
    Ident(String),
    ColonColon,
    LBrace,
    RBrace,
    Comma,
    Other,
}

fn is_ident_start(byte: u8) -> bool {
    byte.is_ascii_alphabetic() || byte == b'_'
}

fn is_ident_continue(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

fn is_domain_ident(name: &str) -> bool {
    !name.is_empty()
        && name
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_')
}

fn is_const_ident(name: &str) -> bool {
    name.as_bytes().first().is_some_and(u8::is_ascii_uppercase)
        && name
            .bytes()
            .all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit() || byte == b'_')
}

fn skip_block_comment(bytes: &[u8], start: usize) -> usize {
    let mut pos = start;
    let mut depth = 1usize;
    while pos < bytes.len() && depth > 0 {
        if bytes.get(pos..pos + 2) == Some(b"/*") {
            depth += 1;
            pos += 2;
        } else if bytes.get(pos..pos + 2) == Some(b"*/") {
            depth -= 1;
            pos += 2;
        } else {
            pos += 1;
        }
    }
    pos
}

fn skip_quoted(bytes: &[u8], open_quote: usize) -> usize {
    let mut pos = open_quote + 1;
    while let Some(&byte) = bytes.get(pos) {
        if byte == b'\\' {
            pos = pos.saturating_add(2);
        } else if byte == b'"' {
            return pos + 1;
        } else {
            pos += 1;
        }
    }
    bytes.len()
}

fn raw_string_start(bytes: &[u8], pos: usize) -> Option<(usize, usize)> {
    if pos
        .checked_sub(1)
        .and_then(|prev| bytes.get(prev).copied())
        .is_some_and(is_ident_continue)
    {
        return None;
    }
    let body_start = match bytes.get(pos) {
        Some(b'r') => pos + 1,
        Some(b'b' | b'c') if bytes.get(pos + 1) == Some(&b'r') => pos + 2,
        _ => return None,
    };
    let mut hashes = 0usize;
    while bytes.get(body_start + hashes) == Some(&b'#') {
        hashes += 1;
    }
    (bytes.get(body_start + hashes) == Some(&b'"')).then_some((body_start + hashes + 1, hashes))
}

fn skip_raw_string(bytes: &[u8], content_start: usize, hashes: usize) -> usize {
    let mut pos = content_start;
    while let Some(&byte) = bytes.get(pos) {
        pos += 1;
        if byte == b'"'
            && let Some(tail) = bytes.get(pos..pos.saturating_add(hashes))
            && tail.iter().all(|&b| b == b'#')
        {
            return pos + hashes;
        }
    }
    bytes.len()
}

fn utf8_char_width(leading: u8) -> Option<usize> {
    if leading < 0x80 {
        Some(1)
    } else if (0xC2..=0xDF).contains(&leading) {
        Some(2)
    } else if (0xE0..=0xEF).contains(&leading) {
        Some(3)
    } else if (0xF0..=0xF4).contains(&leading) {
        Some(4)
    } else {
        None
    }
}

fn skip_char_literal(bytes: &[u8], open_quote: usize) -> Option<usize> {
    let first = *bytes.get(open_quote + 1)?;
    if first == b'\\' {
        let mut pos = open_quote + 3;
        while let Some(&byte) = bytes.get(pos) {
            if byte == b'\'' {
                return Some(pos + 1);
            }
            if byte == b'\n' || byte == b';' || byte == b'{' || byte == b'}' {
                return None;
            }
            pos += 1;
        }
        return None;
    }
    if first == b'\n' || first == b'\r' || first == b'\'' {
        return None;
    }
    let width = utf8_char_width(first)?;
    let close = open_quote + 1 + width;
    (bytes.get(close) == Some(&b'\'')).then_some(close + 1)
}

fn tokenize_rust(source: &str) -> Vec<LexToken> {
    let bytes = source.as_bytes();
    let mut tokens = Vec::new();
    let mut pos = 0usize;
    while let Some(&byte) = bytes.get(pos) {
        if byte.is_ascii_whitespace() {
            pos += 1;
        } else if bytes.get(pos..pos + 2) == Some(b"//") {
            pos += 2;
            while bytes.get(pos).is_some_and(|&b| b != b'\n') {
                pos += 1;
            }
        } else if bytes.get(pos..pos + 2) == Some(b"/*") {
            pos = skip_block_comment(bytes, pos + 2);
        } else if let Some((content_start, hashes)) = raw_string_start(bytes, pos) {
            pos = skip_raw_string(bytes, content_start, hashes);
            tokens.push(LexToken::Other);
        } else if byte == b'"' {
            pos = skip_quoted(bytes, pos);
            tokens.push(LexToken::Other);
        } else if matches!(byte, b'b' | b'c') && bytes.get(pos + 1) == Some(&b'"') {
            pos = skip_quoted(bytes, pos + 1);
            tokens.push(LexToken::Other);
        } else if byte == b'\''
            && let Some(next_pos) = skip_char_literal(bytes, pos)
        {
            pos = next_pos;
            tokens.push(LexToken::Other);
        } else if byte == b'b'
            && bytes.get(pos + 1) == Some(&b'\'')
            && let Some(next_pos) = skip_char_literal(bytes, pos + 1)
        {
            pos = next_pos;
            tokens.push(LexToken::Other);
        } else if bytes.get(pos..pos + 2) == Some(b"::") {
            pos += 2;
            tokens.push(LexToken::ColonColon);
        } else if is_ident_start(byte) {
            let start = pos;
            pos += 1;
            while bytes.get(pos).copied().is_some_and(is_ident_continue) {
                pos += 1;
            }
            if let Some(word) = bytes
                .get(start..pos)
                .and_then(|s| std::str::from_utf8(s).ok())
            {
                tokens.push(LexToken::Ident(word.to_owned()));
            }
        } else {
            pos += 1;
            tokens.push(match byte {
                b'{' => LexToken::LBrace,
                b'}' => LexToken::RBrace,
                b',' => LexToken::Comma,
                _ => LexToken::Other,
            });
        }
    }
    tokens
}

/// Extracts `(domain, CONST_NAME)` pairs from real `bn_catalog::<domain>::<CONST_NAME>`
/// (and `use bn_catalog::<domain>::{...}`) Rust paths, ignoring comments and literals.
fn collect_const_refs(source: &str, const_refs: &mut BTreeSet<(String, String)>) {
    let tokens = tokenize_rust(source);
    let mut index = 0usize;
    while index < tokens.len() {
        let [
            LexToken::Ident(crate_name),
            LexToken::ColonColon,
            LexToken::Ident(domain),
            LexToken::ColonColon,
            tail @ ..,
        ] = tokens.get(index..).unwrap_or(&[])
        else {
            index += 1;
            continue;
        };
        if crate_name != "bn_catalog" || !is_domain_ident(domain) {
            index += 1;
            continue;
        }
        match tail.first() {
            Some(LexToken::Ident(name)) if is_const_ident(name) => {
                const_refs.insert((domain.clone(), name.clone()));
                index += 5;
            }
            Some(LexToken::LBrace) => {
                let mut cursor = index + 5;
                let mut expect_item = true;
                while let Some(token) = tokens.get(cursor) {
                    match token {
                        LexToken::RBrace => {
                            cursor += 1;
                            break;
                        }
                        LexToken::Comma => expect_item = true,
                        LexToken::Ident(name) if expect_item => {
                            if is_const_ident(name) {
                                const_refs.insert((domain.clone(), name.clone()));
                            }
                            expect_item = false;
                        }
                        _ => expect_item = false,
                    }
                    cursor += 1;
                }
                index = cursor;
            }
            _ => index += 1,
        }
    }
}

struct References {
    calls: BTreeSet<(String, String)>,
    literals: BTreeSet<String>,
    const_refs: BTreeSet<(String, String)>,
}

/// `(domain, key)` of every catalog call with literal arguments, every
/// string literal of production code, and `(domain, CONST_NAME)` constant
/// references.
fn references() -> References {
    let mut files = Vec::new();
    for crate_dir in fs::read_dir("crates").expect("crates directory") {
        rust_sources(&crate_dir.expect("crate").path().join("src"), &mut files);
    }
    if let Ok(lib_dirs) = fs::read_dir("libraries") {
        for entry in lib_dirs.flatten() {
            rust_sources(&entry.path().join("src"), &mut files);
        }
    }
    let mut calls = BTreeSet::new();
    let mut literals = BTreeSet::new();
    let mut const_refs = BTreeSet::new();
    for path in files {
        let source = fs::read_to_string(&path).expect("read source");
        collect_const_refs(&source, &mut const_refs);
        for call in [
            "bn_catalog::text(",
            "bn_catalog::fill(",
            "bn_catalog::words(",
        ] {
            for (index, _) in source.match_indices(call) {
                if let [domain, key] = literals_after(&source, index + call.len(), 2).as_slice() {
                    calls.insert((domain.clone(), key.clone()));
                }
            }
        }
        // A library crate reads its own catalog by key only: `catalog::text(key)`
        // inside it, `<crate>::catalog::text(key)` from another crate.
        if path.starts_with("libraries/bn_core_log") || source.contains("bn_core_log::catalog::") {
            for call in ["catalog::text(", "catalog::fill(", "catalog::words("] {
                for (index, _) in source.match_indices(call) {
                    if source[..index].ends_with("bn_") {
                        continue;
                    }
                    if let [key] = literals_after(&source, index + call.len(), 1).as_slice() {
                        calls.insert(("bnlog".to_owned(), key.clone()));
                    }
                }
            }
        }
        let mut rest = source.as_str();
        while let Some(open) = rest.find('"') {
            let body = &rest[open + 1..];
            let Some(close) = body.find('"') else {
                break;
            };
            literals.insert(body[..close].to_owned());
            rest = &body[close + 1..];
        }
    }
    References {
        calls,
        literals,
        const_refs,
    }
}

/// The catalog folders: the core's and each library crate's own `catalog/`.
fn catalog_folders() -> Vec<std::path::PathBuf> {
    let mut folders = vec![std::path::PathBuf::from("share/bn/catalog")];
    if let Ok(libraries) = fs::read_dir("libraries") {
        folders.extend(
            libraries
                .flatten()
                .map(|entry| entry.path().join("catalog"))
                .filter(|folder| folder.is_dir()),
        );
    }
    folders
}

fn catalog() -> BTreeSet<(String, String)> {
    let mut entries = BTreeSet::new();
    let files = catalog_folders()
        .into_iter()
        .flat_map(|folder| fs::read_dir(folder).expect("catalog directory"))
        .map(|entry| entry.expect("entry").path());
    for path in files {
        let domain = path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or_default()
            .to_owned();
        let text = fs::read_to_string(&path).expect("read catalog");
        for line in text.lines().map(str::trim) {
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let (key, _) = line
                .split_once(" = ")
                .unwrap_or_else(|| panic!("{}: `{line}` is not `key = value`", path.display()));
            entries.insert((domain.clone(), key.trim().to_owned()));
        }
    }
    entries
}

#[test]
fn every_named_text_exists_and_every_entry_is_used() {
    let mut probe_refs = BTreeSet::new();
    collect_const_refs(
        concat!(
            "// bn_catalog::modules::COMMENT_ONLY\n",
            "/* nested /* ignore */ bn_catalog::modules::BLOCK_ONLY */\n",
            "let s = \"bn_catalog::modules::STRING_ONLY\";\n",
            "let r = r#\"bn_catalog::modules::RAW_STRING_ONLY\"#;\n",
            "let c = '\\''; let lf: &'static str = other::modules::OTHER_CRATE;\n",
            "use bn_catalog::net::{MEMBER_ADDRESS_PARSE, ALPHA_BETA as IGNORED_ALIAS};\n",
            "let ok = bn_catalog /* gap */ ::modules::OPERATION_FS_DELETE_FILE;\n",
        ),
        &mut probe_refs,
    );
    assert_eq!(
        probe_refs,
        BTreeSet::from([
            ("modules".to_owned(), "OPERATION_FS_DELETE_FILE".to_owned()),
            ("net".to_owned(), "MEMBER_ADDRESS_PARSE".to_owned()),
            ("net".to_owned(), "ALPHA_BETA".to_owned()),
        ]),
        "catalog constant lexer must ignore comments/literals and require bn_catalog:: prefix"
    );

    let References {
        calls,
        literals,
        const_refs,
    } = references();
    let entries = catalog();
    let mut report = Vec::new();
    for (domain, key) in &calls {
        if !entries.contains(&(domain.clone(), key.clone())) {
            report.push(format!(
                "{domain}:{key} is named by the code but missing from share/bn/catalog/{domain}.txt"
            ));
        }
    }
    for (domain, key) in &entries {
        let const_key = bn_catalog::const_name(key);
        if !calls.contains(&(domain.clone(), key.clone()))
            && !literals.contains(key)
            && !const_refs.contains(&(domain.clone(), const_key))
        {
            report.push(format!(
                "{domain}:{key} is in share/bn/catalog/{domain}.txt but no code names it; remove it"
            ));
        }
    }
    assert!(
        report.is_empty(),
        "gate rule CATALOG-KEYS: {}",
        report.join("\n")
    );
}

/// Every catalog file is embedded in `bn_catalog` (a file the build script
/// misses is absent from `FILES`, and every key of it fails at run time).
#[test]
fn every_catalog_file_is_embedded() {
    let mut on_disk: Vec<String> = fs::read_dir("share/bn/catalog")
        .expect("catalog directory")
        .map(|entry| entry.expect("entry").path())
        .filter(|path| path.extension().is_some_and(|extension| extension == "txt"))
        .filter_map(|path| {
            path.file_stem()
                .and_then(|stem| stem.to_str())
                .map(str::to_owned)
        })
        .collect();
    on_disk.sort();
    let embedded: Vec<&str> = bn_catalog::FILES
        .iter()
        .map(|(domain, _)| *domain)
        .collect();
    assert_eq!(
        embedded, on_disk,
        "gate rule CATALOG-EMBEDDED: share/bn/catalog files and bn_catalog::FILES differ"
    );
}

// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Optional `//use_version=X.Y.Z` directive before program text
//! (`0.7.md`, "Language version directive (0.7.0)").

use std::cmp::Ordering;

use bn_diag::{DiagId, Diagnostic, Label, LabelStyle};
use bn_source::{Position, SourceFile, Span};

const DIRECTIVE_KEY: &str = "use_version";
const TOOLCHAIN_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Scans leading whitespace and comments of `source` before the first
/// non-comment token and returns a [`DiagId::LANGUAGE_VERSION`] warning for
/// every `//use_version=...` directive that names another `major.minor`
/// language line, names a newer version than this toolchain, or is malformed.
#[must_use]
pub(crate) fn check_source(source: &SourceFile) -> Vec<Diagnostic> {
    let mut warnings = Vec::new();
    let (tool_major, tool_minor) = parse_major_minor(TOOLCHAIN_VERSION);
    let text = source.text.as_str();
    let bytes = text.as_bytes();
    let mut index = if text.starts_with('\u{feff}') { 3 } else { 0 };
    let mut line = 1usize;
    let mut column = 1usize;

    while index < bytes.len() {
        let rest = &text[index..];
        if rest.starts_with("\r\n") {
            index += 2;
            line += 1;
            column = 1;
        } else if rest.starts_with('\n') || rest.starts_with('\r') {
            index += 1;
            line += 1;
            column = 1;
        } else if rest.starts_with(' ') || rest.starts_with('\t') {
            index += 1;
            column += 1;
        } else if rest.starts_with("/*") {
            let Some((next_index, next_line, next_col)) =
                skip_block_comment(text, index, line, column)
            else {
                break;
            };
            index = next_index;
            line = next_line;
            column = next_col;
        } else if rest.starts_with("//") {
            let line_end = find_line_end(text, index);
            let comment = &text[index..line_end];
            let end_column = column + comment.chars().count();
            if let Some(detail) = check_comment(comment, tool_major, tool_minor) {
                let span = Span {
                    start: Position {
                        source_id: source.source_id,
                        revision: source.revision,
                        offset: index,
                        line,
                        column,
                    },
                    end: Position {
                        source_id: source.source_id,
                        revision: source.revision,
                        offset: line_end,
                        line,
                        column: end_column,
                    },
                };
                let diagnostic = Diagnostic::structured(
                    DiagId::LANGUAGE_VERSION,
                    vec![
                        ("path".into(), source.name.clone().into()),
                        ("detail".into(), detail.into()),
                    ],
                    vec![Label {
                        span,
                        style: LabelStyle::Primary,
                        text: None,
                    }],
                )
                .expect("language-version diagnostic schema is registered");
                warnings.push(diagnostic);
            }
            index = line_end;
            column = end_column;
        } else {
            break;
        }
    }

    warnings
}

fn find_line_end(text: &str, start: usize) -> usize {
    let bytes = text.as_bytes();
    let mut i = start;
    while i < bytes.len() && bytes[i] != b'\n' && bytes[i] != b'\r' {
        i += 1;
    }
    i
}

fn skip_block_comment(
    text: &str,
    mut index: usize,
    mut line: usize,
    mut column: usize,
) -> Option<(usize, usize, usize)> {
    index += 2;
    column += 2;
    while index < text.len() {
        let rest = &text[index..];
        if rest.starts_with("*/") {
            return Some((index + 2, line, column + 2));
        }
        if rest.starts_with("\r\n") {
            index += 2;
            line += 1;
            column = 1;
        } else if rest.starts_with('\n') || rest.starts_with('\r') {
            index += 1;
            line += 1;
            column = 1;
        } else {
            let ch = rest.chars().next()?;
            index += ch.len_utf8();
            column += 1;
        }
    }
    None
}

fn check_comment(comment: &str, tool_major: u32, tool_minor: u32) -> Option<String> {
    let after_slashes = comment.strip_prefix("//")?.trim_start_matches([' ', '\t']);
    let after_key = after_slashes.strip_prefix(DIRECTIVE_KEY)?;
    let after_eq = after_key
        .trim_start_matches([' ', '\t'])
        .strip_prefix('=')?;
    let rhs = after_eq.trim();
    let Some((major, minor, _patch)) = parse_semver(rhs) else {
        return Some(bn_catalog::fill(
            "frontend",
            "msg.use_version_malformed",
            &[("raw", &rhs)],
        ));
    };
    match (major, minor).cmp(&(tool_major, tool_minor)) {
        Ordering::Equal => None,
        Ordering::Less => Some(bn_catalog::fill(
            "frontend",
            "msg.use_version_other_line",
            &[("requested", &rhs), ("toolchain", &TOOLCHAIN_VERSION)],
        )),
        Ordering::Greater => Some(bn_catalog::fill(
            "frontend",
            "msg.use_version_newer",
            &[("requested", &rhs), ("toolchain", &TOOLCHAIN_VERSION)],
        )),
    }
}

fn parse_semver(text: &str) -> Option<(u32, u32, u32)> {
    let mut parts = text.split('.');
    let major = parse_decimal(parts.next()?)?;
    let minor = parse_decimal(parts.next()?)?;
    let patch = parse_decimal(parts.next()?)?;
    if parts.next().is_some() {
        return None;
    }
    Some((major, minor, patch))
}

fn parse_decimal(part: &str) -> Option<u32> {
    if part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    part.parse::<u32>().ok()
}

fn parse_major_minor(version: &str) -> (u32, u32) {
    let base = version.split('-').next().unwrap_or(version);
    let mut parts = base.split('.');
    let major = parts.next().and_then(parse_decimal).unwrap_or(0);
    let minor = parts.next().and_then(parse_decimal).unwrap_or(0);
    (major, minor)
}

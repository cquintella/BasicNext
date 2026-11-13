// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! One C ABI convention for the exports of a library, so that a backend can
//! emit or dispatch any call from the library's binding descriptor without
//! knowing the member. Every `#[unsafe(no_mangle)] extern "C" fn` follows it:
//!
//! - an input is `i32`, `i64`, `f64`, a counted handle (`u64`), a borrowed
//!   NUL-terminated string (`*const c_char`), the call's context
//!   (`*const bn_ctx`), a region (`*const u8`, `*const i64` or `*const f64`
//!   followed by its `i64` length), or a callback (`extern "C" fn` of such
//!   inputs, returning nothing); a boolean crosses as `i32` (0 or 1), never
//!   as `bool`;
//! - a call that cannot fail returns nothing, `i32`, `i64`, `f64`, `u64` or
//!   an owned string (`*mut c_char`);
//! - a call that can fail (`VOID OR Error`, `T OR Error`) returns an `i32`
//!   status, 0 on success, and writes its value through one out-parameter,
//!   the last one (`*mut i32`, `*mut i64`, `*mut f64`, `*mut u64` or
//!   `*mut *mut c_char`).
//!
//! `bn_web` follows it with no exception. The `bn_stdlib` exports outside it
//! are listed in `tests/binding_abi.allow` with the rule they break; the
//! list only shrinks.

use std::fs;
use std::path::{Path, PathBuf};

/// The library whose every export follows the convention.
const CONFORMING: &str = "libraries/bn_web/src";
/// The library whose exports outside the convention are listed.
const LISTED: &str = "libraries/bn_stdlib/src";
/// `path<TAB>symbol<TAB>rule` for each listed export.
const ALLOW: &str = "tests/binding_abi.allow";

/// The attributes that export a symbol.
const EXPORT_ATTRIBUTES: [&str; 4] = [
    "#[unsafe(no_mangle)]",
    "#[unsafe(export_name",
    "#[no_mangle]",
    "#[export_name",
];
/// The keyword that starts a function.
const FN_KEYWORD: &str = "fn ";
/// The one ABI an export may use (`extern "C-unwind"` does not match).
const C_ABI: &str = "extern \"C\" ";
/// The name an unreadable export is reported under.
const UNPAIRED: &str = "<unpaired export attribute>";
/// The words that start an exported function.
const EXTERN_FN: &str = "extern \"C\" fn";

/// Inputs that cross as one value.
const SCALAR_INPUTS: [&str; 6] = ["i32", "i64", "f64", "u64", "*const c_char", "*const bn_ctx"];
/// Inputs that start a region and need an `i64` length next.
const REGION_INPUTS: [&str; 3] = ["*const u8", "*const i64", "*const f64"];
/// The length that follows a region.
const REGION_LENGTH: &str = "i64";
/// Results of a call that cannot fail (`""` is no result).
const RESULTS: [&str; 6] = ["", "i32", "i64", "f64", "u64", "*mut c_char"];
/// The result of a call that can fail.
const STATUS_RESULT: &str = "i32";
/// Out-parameters of a call that can fail.
const OUT_PARAMETERS: [&str; 5] = [
    "*mut i32",
    "*mut i64",
    "*mut f64",
    "*mut u64",
    "*mut *mut c_char",
];
/// Inputs a callback receives.
const CALLBACK_INPUTS: [&str; 6] = SCALAR_INPUTS;

/// The rule an export breaks.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
enum Rule {
    /// An input outside the convention (`bool`, `u32`, a region without an
    /// `i64` length, a structure, an out-parameter before the last).
    Parameter,
    /// A result outside the convention, or a non-status result beside an
    /// out-parameter.
    Result,
    /// An out-parameter outside the convention.
    OutParameter,
    /// A macro template whose types are macro variables.
    Template,
    /// An export that is not an `extern "C"` function.
    Abi,
}

impl Rule {
    const WORDS: [(&'static str, Self); 5] = [
        ("parameter", Self::Parameter),
        ("result", Self::Result),
        ("out-parameter", Self::OutParameter),
        ("template", Self::Template),
        ("abi", Self::Abi),
    ];

    fn word(self) -> &'static str {
        Self::WORDS
            .iter()
            .find(|(_, rule)| *rule == self)
            .map_or("", |(word, _)| word)
    }
}

/// One exported function as written: its name (a macro variable in a
/// template), its parameter types and its result type (`""` for none).
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Export {
    pub(crate) name: String,
    pub(crate) parameters: Vec<String>,
    pub(crate) result: String,
    /// Whether it is an `extern "C"` function.
    pub(crate) c_abi: bool,
}

impl Export {
    /// An export attribute paired with no function the gate can read: it
    /// fails as [`Rule::Abi`], so no export hides from the scan.
    fn unpaired() -> Self {
        Self {
            name: UNPAIRED.to_owned(),
            parameters: Vec::new(),
            result: String::new(),
            c_abi: false,
        }
    }
}

fn squeeze(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Splits `text` at the commas outside any bracket.
pub(crate) fn split_top_level(text: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut depth = 0_i32;
    let mut current = String::new();
    for character in text.chars() {
        match character {
            '(' | '<' | '[' => depth += 1,
            ')' | '>' | ']' => depth -= 1,
            ',' if depth == 0 => {
                parts.push(std::mem::take(&mut current));
                continue;
            }
            _ => {}
        }
        current.push(character);
    }
    parts.push(current);
    parts
        .into_iter()
        .map(|part| squeeze(&part))
        .filter(|part| !part.is_empty())
        .collect()
}

/// The text inside the parentheses that open at `open`, and the rest.
fn balanced(text: &str, open: usize) -> Option<(&str, &str)> {
    let mut depth = 0_i32;
    for (index, character) in text[open..].char_indices() {
        match character {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    let close = open + index;
                    return Some((&text[open + 1..close], &text[close + 1..]));
                }
            }
            _ => {}
        }
    }
    None
}

/// The type of a parameter written `name: type`.
fn parameter_type(parameter: &str) -> String {
    parameter
        .split_once(':')
        .map_or(parameter, |(_, written)| written)
        .trim()
        .to_owned()
}

/// The first export attribute in `text`: its offset and its length.
fn next_export_attribute(text: &str) -> Option<(usize, usize)> {
    EXPORT_ATTRIBUTES
        .iter()
        .filter_map(|attribute| text.find(attribute).map(|at| (at, attribute.len())))
        .min()
}

/// The offset of the first `fn` keyword in `text`.
fn fn_keyword(text: &str) -> Option<usize> {
    text.match_indices(FN_KEYWORD)
        .map(|(at, _)| at)
        .find(|&at| at == 0 || text[..at].ends_with(char::is_whitespace))
}

/// Every exported function of a source text: each export attribute paired
/// with the function it marks, whatever its ABI (a non-C ABI breaks
/// [`Rule::Abi`]).
pub(crate) fn exports(source: &str) -> Vec<Export> {
    let mut found = Vec::new();
    let mut rest = source;
    while let Some((attribute, length)) = next_export_attribute(rest) {
        rest = &rest[attribute + length..];
        let Some(start) = fn_keyword(rest).filter(|&start| !rest[..start].contains([';', '{']))
        else {
            // The marked item is no function (a `static`, say): report it
            // and scan on, never pairing the attribute with a later function.
            found.push(Export::unpaired());
            continue;
        };
        let c_abi = rest[..start].contains(C_ABI);
        let item = &rest[start + FN_KEYWORD.len()..];
        let Some(open) = item.find('(') else {
            found.push(Export::unpaired());
            break;
        };
        let name = item[..open].trim().to_owned();
        let Some((parameters, after)) = balanced(item, open) else {
            found.push(Export::unpaired());
            break;
        };
        let end = after.find(['{', ';']).unwrap_or(after.len());
        let result = after[..end]
            .trim()
            .strip_prefix("->")
            .map_or_else(String::new, squeeze);
        found.push(Export {
            name,
            parameters: split_top_level(parameters)
                .iter()
                .map(|parameter| parameter_type(parameter))
                .collect(),
            result,
            c_abi,
        });
        rest = after;
    }
    found
}

/// Whether a callback type takes inputs of the convention and returns
/// nothing.
fn is_callback(written: &str) -> bool {
    let Some(inner) = written.strip_prefix(EXTERN_FN) else {
        return false;
    };
    let inner = inner.trim();
    let Some((inputs, after)) = balanced(inner, 0) else {
        return false;
    };
    after.trim().is_empty()
        && split_top_level(inputs)
            .iter()
            .all(|input| CALLBACK_INPUTS.contains(&parameter_type(input).as_str()))
}

/// The first rule `export` breaks, if any.
fn broken_rule(export: &Export) -> Option<Rule> {
    if !export.c_abi {
        return Some(Rule::Abi);
    }
    let written = export.parameters.iter().chain([&export.result]);
    if written.into_iter().any(|text| text.contains('$')) {
        return Some(Rule::Template);
    }
    let (inputs, out) = match export.parameters.split_last() {
        Some((last, inputs)) if last.starts_with("*mut ") => (inputs, Some(last.as_str())),
        _ => (export.parameters.as_slice(), None),
    };
    let mut index = 0;
    while index < inputs.len() {
        let input = inputs[index].as_str();
        if REGION_INPUTS.contains(&input) {
            if inputs.get(index + 1).map(String::as_str) != Some(REGION_LENGTH) {
                return Some(Rule::Parameter);
            }
            index += 2;
            continue;
        }
        if !SCALAR_INPUTS.contains(&input) && !is_callback(input) {
            return Some(Rule::Parameter);
        }
        index += 1;
    }
    match out {
        Some(out) if !OUT_PARAMETERS.contains(&out) => Some(Rule::OutParameter),
        Some(_) if export.result != STATUS_RESULT => Some(Rule::Result),
        None if !RESULTS.contains(&export.result.as_str()) => Some(Rule::Result),
        _ => None,
    }
}

pub(crate) fn production_sources(directory: &Path, files: &mut Vec<PathBuf>) {
    let mut entries = fs::read_dir(directory)
        .unwrap_or_else(|error| panic!("{}: {error}", directory.display()))
        .map(|entry| entry.expect("directory entry").path())
        .collect::<Vec<_>>();
    entries.sort();
    for path in entries {
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if path.is_dir() {
            if name != "tests" {
                production_sources(&path, files);
            }
        } else if path.extension().is_some_and(|extension| extension == "rs")
            && name != "tests.rs"
            && !name.ends_with("_tests.rs")
        {
            files.push(path);
        }
    }
}

/// `path<TAB>symbol<TAB>rule` of every export under `directory` that breaks
/// the convention, sorted, and the number of exports scanned.
fn violations(directory: &str) -> (Vec<String>, usize) {
    let mut files = Vec::new();
    production_sources(Path::new(directory), &mut files);
    let mut found = Vec::new();
    let mut scanned = 0;
    for file in files {
        let text = fs::read_to_string(&file).expect("read a source");
        for export in exports(&text) {
            scanned += 1;
            if let Some(rule) = broken_rule(&export) {
                found.push(format!(
                    "{}\t{}\t{}",
                    file.to_string_lossy().replace('\\', "/"),
                    export.name,
                    rule.word()
                ));
            }
        }
    }
    found.sort();
    (found, scanned)
}

/// The listed lines, comments and blank lines skipped, sorted.
fn allow_lines(text: &str) -> Vec<String> {
    let mut lines = text
        .lines()
        .filter(|line| !line.trim().is_empty() && !line.starts_with('#'))
        .map(str::to_owned)
        .collect::<Vec<_>>();
    lines.sort();
    lines
}

/// The lines in `found` and not `listed`, and the reverse; a repeated line
/// counts once per occurrence.
fn difference(found: &[String], listed: &[String]) -> (Vec<String>, Vec<String>) {
    let mut unlisted = found.to_vec();
    let mut stale = Vec::new();
    for line in listed {
        if let Some(position) = unlisted.iter().position(|candidate| candidate == line) {
            unlisted.remove(position);
        } else {
            stale.push(line.clone());
        }
    }
    (unlisted, stale)
}

fn rule_of(source: &str) -> Option<Rule> {
    let found = exports(source);
    assert_eq!(found.len(), 1, "one planted export: {found:?}");
    broken_rule(&found[0])
}

#[test]
fn binding_table_convention_accepts_every_shape_it_names() {
    let source = r#"
        #[unsafe(no_mangle)]
        pub extern "C" fn a_create() -> u64 { 0 }
        #[unsafe(no_mangle)]
        pub extern "C" fn a_close(handle: u64) {}
        #[unsafe(no_mangle)]
        pub extern "C" fn a_name(handle: u64) -> *mut c_char { p }
        #[unsafe(no_mangle)]
        pub extern "C" fn a_header(
            handle: u64,
            name: *const c_char,
            out: *mut *mut c_char,
        ) -> i32 { 0 }
        #[unsafe(no_mangle)]
        pub extern "C" fn a_open(port: i32, ratio: f64, out_handle: *mut u64) -> i32 { 0 }
        #[unsafe(no_mangle)]
        pub extern "C" fn a_write(handle: u64, data: *const u8, length: i64) -> i32 { 0 }
        #[unsafe(no_mangle)]
        pub extern "C" fn a_sum(values: *const f64, count: i64, out: *mut f64) -> i32 { 0 }
        #[unsafe(no_mangle)]
        pub extern "C" fn a_route(handle: u64, handler: extern "C" fn(u64, u64)) -> i32 { 0 }
    "#;
    let found = exports(source);
    assert_eq!(found.len(), 8, "{found:?}");
    let broken = found
        .iter()
        .filter_map(|export| broken_rule(export).map(|rule| (&export.name, rule)))
        .collect::<Vec<_>>();
    assert!(broken.is_empty(), "{broken:?}");
}

#[test]
fn binding_table_convention_refuses_a_status_slot_beside_a_string_result() {
    let planted = r#"#[unsafe(no_mangle)]
        pub extern "C" fn a_header(handle: u64, name: *const c_char, out_status: *mut i32) -> *mut c_char { p }"#;
    assert_eq!(rule_of(planted), Some(Rule::Result));
}

#[test]
fn binding_table_convention_refuses_a_bool() {
    let planted = r#"#[unsafe(no_mangle)]
        pub extern "C" fn a_set(handle: u64, secure: bool) -> i32 { 0 }"#;
    assert_eq!(rule_of(planted), Some(Rule::Parameter));
    let returned = r#"#[unsafe(no_mangle)]
        pub extern "C" fn a_is(handle: u64) -> bool { true }"#;
    assert_eq!(rule_of(returned), Some(Rule::Result));
}

#[test]
fn binding_table_convention_refuses_a_region_without_an_i64_length() {
    let planted = r#"#[unsafe(no_mangle)]
        pub extern "C" fn a_write(data: *const u8, length: i32) -> i32 { 0 }"#;
    assert_eq!(rule_of(planted), Some(Rule::Parameter));
}

#[test]
fn binding_table_convention_refuses_an_out_parameter_before_the_last() {
    let planted = r#"#[unsafe(no_mangle)]
        pub extern "C" fn a_pair(out_a: *mut u64, out_b: *mut u64) -> i32 { 0 }"#;
    assert_eq!(rule_of(planted), Some(Rule::Parameter));
}

#[test]
fn binding_table_convention_refuses_an_unknown_out_parameter() {
    let planted = r#"#[unsafe(no_mangle)]
        pub extern "C" fn a_flag(handle: u64, out: *mut u8) -> i32 { 0 }"#;
    assert_eq!(rule_of(planted), Some(Rule::OutParameter));
}

#[test]
fn binding_table_convention_refuses_a_macro_typed_template() {
    let planted = r#"#[unsafe(no_mangle)]
        pub extern "C" fn $name(handle: u64 $(, $arg: $ty)*) -> i32 { 0 }"#;
    assert_eq!(rule_of(planted), Some(Rule::Template));
    let named = r#"#[unsafe(no_mangle)]
        pub extern "C" fn $retain_fn(handle: u64) -> i32 { 0 }"#;
    assert_eq!(rule_of(named), None);
}

#[test]
fn binding_table_allow_list_reports_unlisted_and_stale_lines() {
    let found = vec!["a\tx\tparameter".to_owned(), "a\ty\tresult".to_owned()];
    let listed = vec!["a\tx\tparameter".to_owned(), "a\tz\tresult".to_owned()];
    let (unlisted, stale) = difference(&found, &listed);
    assert_eq!(unlisted, vec!["a\ty\tresult".to_owned()]);
    assert_eq!(stale, vec!["a\tz\tresult".to_owned()]);
}

#[test]
fn binding_table_bn_web_exports_follow_the_convention() {
    let (found, scanned) = violations(CONFORMING);
    assert!(scanned >= 100, "{CONFORMING}: only {scanned} exports found");
    assert!(
        found.is_empty(),
        "{} exports outside the C ABI convention:\n{}",
        found.len(),
        found.join("\n")
    );
}

#[test]
fn binding_table_bn_stdlib_exports_outside_the_convention_are_listed() {
    let (found, scanned) = violations(LISTED);
    assert!(scanned >= 100, "{LISTED}: only {scanned} exports found");
    let text = fs::read_to_string(ALLOW).unwrap_or_else(|error| panic!("{ALLOW}: {error}"));
    let (unlisted, stale) = difference(&found, &allow_lines(&text));
    assert!(
        unlisted.is_empty() && stale.is_empty(),
        "{ALLOW}: unlisted exports outside the convention:\n{}\nstale lines (remove them):\n{}",
        unlisted.join("\n"),
        stale.join("\n")
    );
}

#[test]
fn binding_table_convention_refuses_every_export_that_is_not_extern_c() {
    for planted in [
        "#[unsafe(export_name = \"a_named\")]\npub extern \"C\" fn a_named(flag: bool) -> i32 { 0 }",
        "#[unsafe(no_mangle)]\npub extern \"C-unwind\" fn a_unwind(handle: u64) -> i32 { 0 }",
        "#[unsafe(no_mangle)]\npub extern fn a_bare(handle: u64) -> i32 { 0 }",
        "#[unsafe(no_mangle)]\npub extern \"system\" fn a_system(handle: u64) -> i32 { 0 }",
        "#[no_mangle]\npub unsafe extern \"C-unwind\" fn a_old(handle: u64) {}",
    ] {
        let found = exports(planted);
        let rules = found.iter().map(broken_rule).collect::<Vec<_>>();
        let expected = if planted.contains("a_named") {
            Some(Rule::Parameter)
        } else {
            Some(Rule::Abi)
        };
        assert_eq!(rules, [expected], "{planted}");
    }
}

#[test]
fn binding_table_convention_counts_an_export_it_cannot_read() {
    let skipped = "#[unsafe(no_mangle)]\npub static A_TABLE: [u8; 0] = [];\n#[unsafe(no_mangle)]\npub extern \"C\" fn a_after(h: u64) {}\n";
    let found = exports(skipped);
    assert_eq!(found.len(), 2, "{found:?}");
    assert_eq!(broken_rule(&found[0]), Some(Rule::Abi));
    assert_eq!(found[1].name, "a_after");
    let next = "#[unsafe(no_mangle)]\npub extern \"C-unwind\" fn a_skip(h: u64) {}\n#[unsafe(no_mangle)]\npub extern \"C\" fn a_kept(h: u64) {}\n";
    let names = exports(next)
        .into_iter()
        .map(|export| export.name)
        .collect::<Vec<_>>();
    assert_eq!(names, ["a_skip", "a_kept"]);
}

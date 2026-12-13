// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Finds code written more than once across the crates of a repository, for
//! the duplication gates of `basicnext` and the standard libraries. A rule
//! lives in one crate; another crate calls it, it does not write it again.
//! Six signals, each between two different crates (a copy inside one crate
//! is not reported):
//!
//! - `window`: eight code lines that are equal once names, literals and
//!   numbers are replaced by placeholders (a renamed copy);
//! - `function`: two functions of one name (the prefixes of
//!   [`NAME_PREFIXES`] aside), each of ten lines or more, that share 60% of
//!   the lines of the shorter one;
//! - `extern-c`: one `extern "C"` entry point written in two crates;
//! - `repr-c`: one `#[repr(C)]` type name defined in two crates;
//! - `owner`: a mark of a concern of [`OWNERS`] outside its owner crates,
//!   and `owner-missing` when a scanned owner holds none of its marks;
//! - `literal`: one string literal of 24 characters or more in two crates.
//!
//! Comments and test code (`tests.rs`, `*_tests.rs`, `tests/` folders and
//! the `#[cfg(test)]` tail of a file) are not compared. A gate lists the
//! findings it accepts, each with its reason ([`check_allow_list`]); the
//! list only shrinks.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// Lines in a compared window.
const WINDOW: usize = 8;
/// Code a window must carry (characters once spaces are gone): eight closing
/// lines are not a rule.
const MIN_WINDOW_CODE: usize = 100;
/// Distinct lines a window needs: fewer is a table or a repeated arm, a shape
/// the owner and literal signals judge instead.
const MIN_WINDOW_DISTINCT: usize = 4;
/// Lines a function needs to be compared with another of its name.
const MIN_FUNCTION_LINES: usize = 10;
/// Share of the shorter function's lines, in percent, that makes two
/// functions of one name a parallel copy.
const MIN_FUNCTION_SHARE: usize = 60;
/// Characters a string literal needs to count.
const MIN_LITERAL: usize = 24;
/// A line found in more functions than this is boilerplate, not a rule.
const COMMON_LINE_FUNCTIONS: usize = 20;
/// The name suffix of a gate tooling crate: not scanned (its owner registry
/// holds every mark on purpose).
const GATE_SUFFIX: &str = "_gate";

/// Prefixes a backend or a library puts before a shared name
/// (`program_file_read` is the native `file_read`).
pub const NAME_PREFIXES: [&str; 5] = ["program_", "interp_", "host_", "bn_rt_", "bn_"];

/// Words kept as written when a line is normalized: the shape of the code.
const KEYWORDS: &[&str] = &[
    "as", "break", "const", "continue", "crate", "dyn", "else", "enum", "extern", "false", "fn",
    "for", "if", "impl", "in", "let", "loop", "match", "mod", "move", "mut", "pub", "ref",
    "return", "self", "Self", "static", "struct", "super", "trait", "true", "type", "unsafe",
    "use", "where", "while", "Some", "None", "Ok", "Err",
];

/// Lines made only of these tokens carry no rule.
const CLOSING_TOKENS: &[&str] = &["{", "}", "(", ")", "[", "]", ";", ","];

/// A concern one crate owns, and the marks that show it written elsewhere.
#[derive(Debug)]
pub struct Owner {
    /// What the marks implement.
    pub concern: &'static str,
    /// The crates that may hold the marks.
    pub owners: &'static [&'static str],
    /// Text that only an implementation of the concern holds.
    pub marks: &'static [&'static str],
}

/// The owner of each shared concern. A new shared concern gets its line
/// here, so a copy of it fails the gates of both repositories.
pub const OWNERS: &[Owner] = &[
    Owner {
        concern: "civil calendar",
        owners: &["bn_core_text"],
        marks: &["719_468", "719468", "146_097", "146097"],
    },
    Owner {
        concern: "object file symbols",
        owners: &["bn_native_loader"],
        marks: &["b\"\\x7fELF\"", "0xCF, 0xFA, 0xED, 0xFE", "b\"PE\\0\\0\""],
    },
    Owner {
        concern: "integer ranges",
        owners: &["bn_types"],
        marks: &["i128::from(i8::MIN)", "i8::MIN.into()", "(-128, 127)"],
    },
    Owner {
        concern: "host table slots",
        owners: &["bn_abi", "bn_provider_abi"],
        marks: &["host_table_has_slot("],
    },
];

/// The production text of one file and the crate it belongs to.
#[derive(Clone, Debug)]
pub struct Source {
    krate: String,
    path: String,
    text: String,
}

impl Source {
    /// `text` up to its `#[cfg(test)]` tail, as the file `path` of `krate`.
    #[must_use]
    pub fn new(krate: &str, path: &str, text: &str) -> Self {
        Self {
            krate: krate.to_owned(),
            path: path.to_owned(),
            text: production(text).to_owned(),
        }
    }
}

/// One piece of code written twice: its signal, the key an allow list names
/// it by, and where it is.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Finding {
    /// The signal: `window`, `function`, `extern-c`, `repr-c`, `owner`,
    /// `owner-missing` or `literal`.
    pub kind: &'static str,
    /// What an allow list names.
    pub key: String,
    /// The places, for the report.
    pub detail: String,
}

/// The part of a file before its `#[cfg(test)]` tail.
fn production(text: &str) -> &str {
    text.find("\n#[cfg(test)]")
        .and_then(|end| text.get(..end))
        .unwrap_or(text)
}

/// Every source of the crates under `roots` of `repository` (`crates`,
/// `libraries`): the `src` tree of each crate, named `prefix` followed by its
/// path under `repository`.
///
/// # Errors
///
/// A folder or file that cannot be read.
pub fn crate_sources(repository: &Path, prefix: &str, roots: &[&str]) -> io::Result<Vec<Source>> {
    let mut sources = Vec::new();
    for root in roots {
        for crate_dir in sorted_entries(&repository.join(root))? {
            let source_dir = crate_dir.join("src");
            let Some(krate) = crate_dir.file_name().and_then(|name| name.to_str()) else {
                continue;
            };
            if !source_dir.is_dir() {
                continue;
            }
            if krate.ends_with(GATE_SUFFIX) {
                continue;
            }
            let mut files = Vec::new();
            rust_files(&source_dir, &mut files)?;
            for file in files {
                let text = fs::read_to_string(&file)?;
                let path = format!("{prefix}{}", relative(repository, &file));
                sources.push(Source::new(krate, &path, &text));
            }
        }
    }
    Ok(sources)
}

/// `(path under repository, production text)` of every Rust file named in
/// `entries`: a file, or a folder read whole.
///
/// # Errors
///
/// A folder or file that cannot be read.
pub fn production_files(repository: &Path, entries: &[&str]) -> io::Result<Vec<(String, String)>> {
    let mut files = Vec::new();
    for entry in entries {
        let path = repository.join(entry);
        if path.is_dir() {
            rust_files(&path, &mut files)?;
        } else {
            files.push(path);
        }
    }
    files
        .into_iter()
        .map(|file| {
            let text = fs::read_to_string(&file)?;
            Ok((relative(repository, &file), production(&text).to_owned()))
        })
        .collect()
}

fn relative(repository: &Path, file: &Path) -> String {
    file.strip_prefix(repository)
        .unwrap_or(file)
        .to_string_lossy()
        .replace('\\', "/")
}

fn sorted_entries(directory: &Path) -> io::Result<Vec<PathBuf>> {
    let mut entries = fs::read_dir(directory)?
        .map(|entry| entry.map(|entry| entry.path()))
        .collect::<io::Result<Vec<_>>>()?;
    entries.sort();
    Ok(entries)
}

/// The production Rust files under `directory`: not a `tests` folder, not
/// `tests.rs`, not `*_tests.rs`.
fn rust_files(directory: &Path, files: &mut Vec<PathBuf>) -> io::Result<()> {
    for path in sorted_entries(directory)? {
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or_default();
        if path.is_dir() {
            if name != "tests" {
                rust_files(&path, files)?;
            }
        } else if path.extension().is_some_and(|extension| extension == "rs")
            && name != "tests.rs"
            && !name.ends_with("_tests.rs")
        {
            files.push(path);
        }
    }
    Ok(())
}

/// One token of code: its line, its normalized form, the word it was (for an
/// identifier or a keyword) and its text (for a string literal).
#[derive(Debug)]
struct Token {
    line: usize,
    normal: String,
    word: String,
    literal: Option<String>,
    /// Inside an attribute or a `use` item: not part of a compared line.
    skipped: bool,
}

/// Where the string that opens at `start` ends (the index after its closing
/// quote), with `hashes` the `#` count of a raw string (`None`: escapes
/// apply).
fn string_end(chars: &[char], start: usize, hashes: Option<usize>) -> usize {
    let mut index = start;
    while let Some(&character) = chars.get(index) {
        if hashes.is_none() && character == '\\' {
            index += 2;
            continue;
        }
        if character == '"' {
            let wanted = hashes.unwrap_or(0);
            let closing = (1..=wanted).all(|offset| chars.get(index + offset) == Some(&'#'));
            if closing {
                return index + 1 + wanted;
            }
        }
        index += 1;
    }
    index
}

/// The `#` count and the opening quote index of a raw string that starts
/// with `r` at `start`, if one does.
fn raw_string_open(chars: &[char], start: usize) -> Option<(usize, usize)> {
    let mut index = start;
    while chars.get(index) == Some(&'#') {
        index += 1;
    }
    (chars.get(index) == Some(&'"')).then_some((index - start, index))
}

/// Whether a `'` at `index` opens a character literal (not a lifetime).
fn is_char_literal(chars: &[char], index: usize) -> bool {
    chars.get(index + 1) == Some(&'\\') || chars.get(index + 2) == Some(&'\'')
}

/// The text with its comments blanked out; strings, character literals and
/// line breaks stay where they were.
fn without_comments(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut code = String::with_capacity(text.len());
    let mut index = 0;
    while let Some(&character) = chars.get(index) {
        let next = chars.get(index + 1).copied();
        let end = if character == '/' && next == Some('/') {
            let end = (index..chars.len())
                .find(|&at| chars.get(at) == Some(&'\n'))
                .unwrap_or(chars.len());
            code.extend(std::iter::repeat_n(' ', end - index));
            index = end;
            continue;
        } else if character == '/' && next == Some('*') {
            let mut at = index + 2;
            while at < chars.len()
                && !(chars.get(at) == Some(&'*') && chars.get(at + 1) == Some(&'/'))
            {
                at += 1;
            }
            let end = (at + 2).min(chars.len());
            for blanked in chars.get(index..end).unwrap_or_default() {
                code.push(if *blanked == '\n' { '\n' } else { ' ' });
            }
            index = end;
            continue;
        } else if character == '"' {
            string_end(&chars, index + 1, None)
        } else if character == 'r' && !is_word_char(chars.get(index.wrapping_sub(1)).copied()) {
            raw_string_open(&chars, index + 1).map_or(index + 1, |(hashes, quote)| {
                string_end(&chars, quote + 1, Some(hashes))
            })
        } else if character == '\'' && is_char_literal(&chars, index) {
            (index + 2..chars.len())
                .find(|&at| chars.get(at) == Some(&'\''))
                .map_or(chars.len(), |at| at + 1)
        } else {
            index + 1
        };
        let end = end.min(chars.len());
        code.extend(chars.get(index..end).unwrap_or_default());
        index = end;
    }
    code
}

fn is_word_char(character: Option<char>) -> bool {
    character.is_some_and(|character| character.is_alphanumeric() || character == '_')
}

/// The tokens of comment-free `code`.
fn tokens(code: &str) -> Vec<Token> {
    let chars: Vec<char> = code.chars().collect();
    let mut found = Vec::new();
    let mut line = 1;
    let mut index = 0;
    while let Some(&character) = chars.get(index) {
        let start = index;
        let start_line = line;
        let (normal, word, literal) = if character == '\n' {
            line += 1;
            index += 1;
            continue;
        } else if character.is_whitespace() {
            index += 1;
            continue;
        } else if character == '"' {
            index = string_end(&chars, index + 1, None).min(chars.len());
            (
                "S".to_owned(),
                String::new(),
                Some(string_text(&chars, start + 1, index, 1)),
            )
        } else if character == '\'' {
            if is_char_literal(&chars, index) {
                index = (index + 2..chars.len())
                    .find(|&at| chars.get(at) == Some(&'\''))
                    .map_or(chars.len(), |at| at + 1);
                ("S".to_owned(), String::new(), None)
            } else {
                index += 1;
                while is_word_char(chars.get(index).copied()) {
                    index += 1;
                }
                ("'i".to_owned(), String::new(), None)
            }
        } else if character.is_ascii_digit() {
            while is_word_char(chars.get(index).copied())
                || (chars.get(index) == Some(&'.')
                    && chars.get(index + 1).is_some_and(char::is_ascii_digit))
            {
                index += 1;
            }
            ("0".to_owned(), String::new(), None)
        } else if is_word_char(Some(character)) {
            while is_word_char(chars.get(index).copied()) {
                index += 1;
            }
            let word: String = chars.get(start..index).unwrap_or_default().iter().collect();
            let quote = match word.as_str() {
                "r" | "br" | "cr" => raw_string_open(&chars, index),
                "b" | "c" => (chars.get(index) == Some(&'"')).then_some((0, index)),
                _ => None,
            };
            if let Some((hashes, quote)) = quote {
                let raw = matches!(word.as_str(), "r" | "br" | "cr");
                index = string_end(&chars, quote + 1, raw.then_some(hashes)).min(chars.len());
                let closing = 1 + if raw { hashes } else { 0 };
                (
                    "S".to_owned(),
                    String::new(),
                    Some(string_text(&chars, quote + 1, index, closing)),
                )
            } else if KEYWORDS.contains(&word.as_str()) {
                (word.clone(), word, None)
            } else {
                ("i".to_owned(), word, None)
            }
        } else {
            index += 1;
            (character.to_string(), String::new(), None)
        };
        line += chars
            .get(start..index)
            .unwrap_or_default()
            .iter()
            .filter(|c| **c == '\n')
            .count();
        found.push(Token {
            line: start_line,
            normal,
            word,
            literal,
            skipped: false,
        });
    }
    mark_attributes_and_uses(&mut found);
    found
}

/// The text of a string literal between `start` and its closing quote, the
/// `closing` characters before `end`.
fn string_text(chars: &[char], start: usize, end: usize, closing: usize) -> String {
    chars
        .get(start..end.saturating_sub(closing).max(start))
        .unwrap_or_default()
        .iter()
        .collect()
}

/// Marks the tokens of every attribute (`#[…]`, `#![…]`) and of every `use`
/// item that starts a line.
fn mark_attributes_and_uses(tokens: &mut [Token]) {
    let mut index = 0;
    while index < tokens.len() {
        let starts_attribute = tokens.get(index).is_some_and(|token| token.normal == "#");
        let starts_use = tokens.get(index).is_some_and(|token| token.word == "use")
            && (index == 0
                || tokens.get(index - 1).map(|token| token.line)
                    != tokens.get(index).map(|token| token.line));
        if !starts_attribute && !starts_use {
            index += 1;
            continue;
        }
        let mut depth = 0_usize;
        while let Some(token) = tokens.get_mut(index) {
            token.skipped = true;
            index += 1;
            match token.normal.as_str() {
                "[" => depth += 1,
                "]" if starts_attribute => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        break;
                    }
                }
                ";" if starts_use => break,
                _ => {}
            }
        }
    }
}

/// The compared lines of `text` with their numbers: comments, attributes,
/// `use` items and closing-only lines left out, every name, literal and
/// number replaced by a placeholder.
#[must_use]
pub fn normalized_lines(text: &str) -> Vec<(usize, String)> {
    lines_of(&tokens(&without_comments(text)))
}

fn lines_of(tokens: &[Token]) -> Vec<(usize, String)> {
    let mut lines: BTreeMap<usize, Vec<&str>> = BTreeMap::new();
    for token in tokens.iter().filter(|token| !token.skipped) {
        lines.entry(token.line).or_default().push(&token.normal);
    }
    lines
        .into_iter()
        .filter(|(_, parts)| !parts.iter().all(|part| CLOSING_TOKENS.contains(part)))
        .map(|(line, parts)| (line, parts.concat()))
        .collect()
}

/// One scanned file: its tokens and compared lines.
struct Scanned<'a> {
    source: &'a Source,
    code: String,
    tokens: Vec<Token>,
    lines: Vec<(usize, String)>,
}

/// Every finding among `sources`, sorted.
#[must_use]
pub fn findings(sources: &[Source]) -> Vec<Finding> {
    let scanned: Vec<Scanned<'_>> = sources
        .iter()
        .map(|source| {
            let code = without_comments(&source.text);
            let tokens = tokens(&code);
            let lines = lines_of(&tokens);
            Scanned {
                source,
                code,
                tokens,
                lines,
            }
        })
        .collect();
    let mut found = Vec::new();
    found.extend(windows(&scanned));
    found.extend(function_findings(&functions(&scanned)));
    found.extend(named_items(&scanned, "extern-c", extern_c_names));
    found.extend(named_items(&scanned, "repr-c", repr_c_names));
    found.extend(owners(&scanned));
    found.extend(literals(&scanned));
    found.sort();
    found.dedup();
    found
}

/// `left|right` for two paths, in order.
fn pair(left: &str, right: &str) -> String {
    if left <= right {
        format!("{left}|{right}")
    } else {
        format!("{right}|{left}")
    }
}

fn windows(scanned: &[Scanned<'_>]) -> Vec<Finding> {
    let mut seen: BTreeMap<String, BTreeSet<(&str, &str)>> = BTreeMap::new();
    for file in scanned {
        for window in file.lines.windows(WINDOW) {
            let text: Vec<&str> = window.iter().map(|(_, line)| line.as_str()).collect();
            let distinct = text.iter().collect::<BTreeSet<_>>().len();
            if distinct >= MIN_WINDOW_DISTINCT
                && text.iter().map(|line| line.len()).sum::<usize>() >= MIN_WINDOW_CODE
            {
                seen.entry(text.join("\n"))
                    .or_default()
                    .insert((&file.source.krate, &file.source.path));
            }
        }
    }
    let mut pairs: BTreeMap<String, (usize, String)> = BTreeMap::new();
    for (text, places) in &seen {
        for (left_crate, left) in places {
            for (right_crate, right) in places {
                if left_crate < right_crate {
                    let entry = pairs.entry(pair(left, right)).or_insert((0, text.clone()));
                    entry.0 += 1;
                }
            }
        }
    }
    pairs
        .into_iter()
        .map(|(key, (count, sample))| Finding {
            kind: "window",
            key: format!("{key} ({count})"),
            detail: sample,
        })
        .collect()
}

/// A name without the prefix a backend or a library puts before it.
fn base_name(name: &str) -> &str {
    NAME_PREFIXES
        .iter()
        .find_map(|prefix| name.strip_prefix(prefix))
        .unwrap_or(name)
}

struct Function<'a> {
    name: &'a str,
    krate: &'a str,
    path: &'a str,
    lines: Vec<&'a str>,
}

/// The token indices of the braces around the body of the function whose
/// `fn` is at `fn_index`, or `None` for a signature without a body.
fn body_span(tokens: &[Token], fn_index: usize) -> Option<(usize, usize)> {
    let mut parens = 0_usize;
    let mut open = None;
    for (at, next) in tokens.iter().enumerate().skip(fn_index + 2) {
        match next.normal.as_str() {
            "(" => parens += 1,
            ")" => parens = parens.saturating_sub(1),
            "{" if parens == 0 => {
                open = Some(at);
                break;
            }
            ";" if parens == 0 => break,
            _ => {}
        }
    }
    let open = open?;
    let mut depth = 0_usize;
    for (at, next) in tokens.iter().enumerate().skip(open) {
        match next.normal.as_str() {
            "{" => depth += 1,
            "}" => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some((open, at));
                }
            }
            _ => {}
        }
    }
    None
}

/// The functions with a body in `file`, with their compared lines.
fn bodies<'a>(file: &'a Scanned<'a>) -> Vec<Function<'a>> {
    let line_text: BTreeMap<usize, &str> = file
        .lines
        .iter()
        .map(|(line, text)| (*line, text.as_str()))
        .collect();
    let mut found = Vec::new();
    for (index, token) in file.tokens.iter().enumerate() {
        let Some(name) = file.tokens.get(index + 1).filter(|_| token.word == "fn") else {
            continue;
        };
        if name.word.is_empty() {
            continue;
        }
        let Some((open, close)) = body_span(&file.tokens, index) else {
            continue;
        };
        // The body only: the lines after the opening brace. A trait method's
        // signature is the same in every implementation.
        let (Some(first), Some(last)) = (
            file.tokens.get(open).map(|token| token.line + 1),
            file.tokens.get(close).map(|token| token.line),
        ) else {
            continue;
        };
        // A body on its opening line holds no line of its own.
        if first > last {
            continue;
        }
        found.push(Function {
            name: base_name(&name.word),
            krate: &file.source.krate,
            path: &file.source.path,
            lines: line_text
                .range(first..=last)
                .map(|(_, text)| *text)
                .collect(),
        });
    }
    found
}

/// The `extern "C"` (or `"system"`) functions with a body in `source` that
/// never call `boundary` (`boundary(` in the body), as `path: name`.
#[must_use]
pub fn unguarded_extern_c(source: &Source, boundary: &str) -> Vec<String> {
    let tokens = tokens(&without_comments(&source.text));
    let mut found = Vec::new();
    for (index, window) in tokens.windows(4).enumerate() {
        let [extern_word, abi, fn_word, name] = window else {
            continue;
        };
        if extern_word.word != "extern"
            || !matches!(abi.literal.as_deref(), Some("C" | "system"))
            || fn_word.word != "fn"
            || name.word.is_empty()
        {
            continue;
        }
        let Some((open, close)) = body_span(&tokens, index + 2) else {
            continue;
        };
        let body = tokens.get(open..close).unwrap_or_default();
        let enters = body
            .windows(2)
            .any(|pair| pair[0].word == boundary && pair[1].normal == "(");
        if !enters {
            found.push(format!("{}: {}", source.path, name.word));
        }
    }
    found
}

/// Lines of `left` also in `right`, each counted as often as both hold it.
fn shared_lines(left: &[&str], right: &[&str]) -> usize {
    let mut pool: BTreeMap<&str, usize> = BTreeMap::new();
    for line in right {
        *pool.entry(line).or_default() += 1;
    }
    left.iter()
        .filter(|line| {
            pool.get_mut(**line).is_some_and(|count| {
                let available = *count > 0;
                *count = count.saturating_sub(1);
                available
            })
        })
        .count()
}

/// The functions to compare: their lines common to many functions (a match
/// arm `i::i => S,`, an `Ok(())`) removed, since they tell no rule apart;
/// what is left must still be [`MIN_FUNCTION_LINES`] long.
fn functions<'a>(scanned: &'a [Scanned<'a>]) -> Vec<Function<'a>> {
    let mut all: Vec<Function<'a>> = scanned.iter().flat_map(bodies).collect();
    let mut spread: BTreeMap<&str, usize> = BTreeMap::new();
    for function in &all {
        for line in function.lines.iter().collect::<BTreeSet<_>>() {
            *spread.entry(line).or_default() += 1;
        }
    }
    let common: BTreeSet<&str> = spread
        .into_iter()
        .filter(|(_, count)| *count > COMMON_LINE_FUNCTIONS)
        .map(|(line, _)| line)
        .collect();
    for function in &mut all {
        function.lines.retain(|line| !common.contains(line));
    }
    all.retain(|function| function.lines.len() >= MIN_FUNCTION_LINES);
    all
}

fn function_findings(all: &[Function<'_>]) -> Vec<Finding> {
    let mut by_name: BTreeMap<&str, Vec<&Function<'_>>> = BTreeMap::new();
    for function in all {
        by_name.entry(function.name).or_default().push(function);
    }
    let mut found = Vec::new();
    for (name, group) in by_name {
        for (position, left) in group.iter().enumerate() {
            for right in group.iter().skip(position + 1) {
                if left.krate == right.krate {
                    continue;
                }
                let shorter = left.lines.len().min(right.lines.len());
                if shared_lines(&left.lines, &right.lines) * 100 >= shorter * MIN_FUNCTION_SHARE {
                    found.push(Finding {
                        kind: "function",
                        key: format!("{name}: {}", pair(left.path, right.path)),
                        detail: format!("{} and {}", left.path, right.path),
                    });
                }
            }
        }
    }
    found
}

/// `extern "C"` (or `"system"`) functions defined in `file`, by base name.
fn extern_c_names(file: &Scanned<'_>) -> Vec<String> {
    file.tokens
        .windows(4)
        .filter_map(|window| match window {
            [extern_word, abi, fn_word, name]
                if extern_word.word == "extern"
                    && matches!(abi.literal.as_deref(), Some("C" | "system"))
                    && fn_word.word == "fn"
                    && !name.word.is_empty() =>
            {
                Some(base_name(&name.word).to_owned())
            }
            _ => None,
        })
        .collect()
}

/// Names of the `#[repr(C)]` types defined in `file`.
fn repr_c_names(file: &Scanned<'_>) -> Vec<String> {
    let mut found = Vec::new();
    let mut pending = false;
    let mut in_repr = false;
    for (index, token) in file.tokens.iter().enumerate() {
        if token.skipped {
            if token.word == "repr" {
                in_repr = true;
            } else if in_repr && token.word == "C" {
                pending = true;
            } else if token.normal == "]" {
                in_repr = false;
            }
            continue;
        }
        if !pending {
            continue;
        }
        match token.word.as_str() {
            "pub" | "crate" | "super" | "in" => {}
            "struct" | "union" | "enum" => {
                if let Some(name) = file.tokens.get(index + 1) {
                    found.push(name.word.clone());
                }
                pending = false;
            }
            _ if matches!(token.normal.as_str(), "(" | ")") => {}
            _ => pending = false,
        }
    }
    found
}

/// A finding for each name `names_of` gives in two crates or more.
fn named_items(
    scanned: &[Scanned<'_>],
    kind: &'static str,
    names_of: fn(&Scanned<'_>) -> Vec<String>,
) -> Vec<Finding> {
    let mut crates: BTreeMap<String, BTreeSet<&str>> = BTreeMap::new();
    let mut places: BTreeMap<String, BTreeSet<&str>> = BTreeMap::new();
    for file in scanned {
        for name in names_of(file) {
            crates
                .entry(name.clone())
                .or_default()
                .insert(&file.source.krate);
            places.entry(name).or_default().insert(&file.source.path);
        }
    }
    crates
        .into_iter()
        .filter(|(_, owners)| owners.len() > 1)
        .map(|(name, owners)| Finding {
            kind,
            key: format!(
                "{name}: {}",
                owners.into_iter().collect::<Vec<_>>().join("|")
            ),
            detail: places
                .get(&name)
                .map(|paths| paths.iter().copied().collect::<Vec<_>>().join(", "))
                .unwrap_or_default(),
        })
        .collect()
}

fn owners(scanned: &[Scanned<'_>]) -> Vec<Finding> {
    let mut found = Vec::new();
    for owner in OWNERS {
        let holds = |file: &Scanned<'_>| owner.marks.iter().any(|mark| file.code.contains(mark));
        let mut owner_crates: BTreeMap<&str, bool> = BTreeMap::new();
        for file in scanned {
            if owner.owners.contains(&file.source.krate.as_str()) {
                *owner_crates.entry(&file.source.krate).or_default() |= holds(file);
            } else if holds(file) {
                found.push(Finding {
                    kind: "owner",
                    key: format!("{}: {}", owner.concern, file.source.path),
                    detail: format!("owned by {}", owner.owners.join(", ")),
                });
            }
        }
        for (krate, _) in owner_crates.into_iter().filter(|(_, held)| !held) {
            found.push(Finding {
                kind: "owner-missing",
                key: format!("{}: {krate}", owner.concern),
                detail: format!("none of its marks: {}", owner.marks.join(", ")),
            });
        }
    }
    found
}

fn literals(scanned: &[Scanned<'_>]) -> Vec<Finding> {
    let mut crates: BTreeMap<String, BTreeSet<&str>> = BTreeMap::new();
    let mut places: BTreeMap<String, BTreeSet<&str>> = BTreeMap::new();
    for file in scanned {
        for literal in file
            .tokens
            .iter()
            .filter_map(|token| token.literal.as_deref())
        {
            if literal.chars().count() >= MIN_LITERAL && !is_catalog_key(literal) {
                let key = literal.replace('\n', "\\n").replace('\t', "\\t");
                crates
                    .entry(key.clone())
                    .or_default()
                    .insert(&file.source.krate);
                places.entry(key).or_default().insert(&file.source.path);
            }
        }
    }
    crates
        .into_iter()
        .filter(|(_, owners)| owners.len() > 1)
        .map(|(literal, _)| Finding {
            kind: "literal",
            detail: places
                .get(&literal)
                .map(|paths| paths.iter().copied().collect::<Vec<_>>().join(", "))
                .unwrap_or_default(),
            key: literal,
        })
        .collect()
}

/// A message key of the catalog (`msg.provider_unavailable`): naming it from
/// two crates reads one text, it does not write it twice.
fn is_catalog_key(literal: &str) -> bool {
    literal.contains('.')
        && literal.chars().all(|character| {
            character.is_ascii_lowercase()
                || character.is_ascii_digit()
                || matches!(character, '_' | '.')
        })
}

/// Compares `found` with an allow list: `kind<TAB>key<TAB>reason` lines,
/// `#` starting a comment line.
///
/// # Errors
///
/// The report a gate prints: findings the list does not name, named ones
/// that no longer occur, and entries without a reason.
pub fn check_allow_list(found: &[Finding], allow: &str) -> Result<(), String> {
    let mut problems = Vec::new();
    let mut allowed = BTreeSet::new();
    for line in allow
        .lines()
        .filter(|line| !line.trim().is_empty() && !line.starts_with('#'))
    {
        let mut fields = line.splitn(3, '\t');
        let kind = fields.next().unwrap_or_default();
        let key = fields.next().unwrap_or_default();
        if fields.next().is_none_or(|reason| reason.trim().is_empty()) {
            problems.push(format!("allow entry without a reason: {line}"));
        }
        if !allowed.insert((kind.to_owned(), key.to_owned())) {
            problems.push(format!("duplicate allow entry: {line}"));
        }
    }
    let named: BTreeSet<(String, String)> = found
        .iter()
        .map(|finding| (finding.kind.to_owned(), finding.key.clone()))
        .collect();
    let new: Vec<String> = found
        .iter()
        .filter(|finding| !allowed.contains(&(finding.kind.to_owned(), finding.key.clone())))
        .map(|finding| {
            format!(
                "{}\t{}\t<reason>   # {}",
                finding.kind,
                finding.key,
                finding.detail.replace('\n', " / ")
            )
        })
        .collect();
    if !new.is_empty() {
        problems.push(format!(
            "code written twice across crates: call the crate that owns it, or \
             list the finding in the allow list with its reason:\n{}",
            new.join("\n")
        ));
    }
    let stale: Vec<String> = allowed
        .difference(&named)
        .map(|(kind, key)| format!("{kind}\t{key}"))
        .collect();
    if !stale.is_empty() {
        problems.push(format!(
            "the allow list names findings that no longer occur; remove them \
             (the list only shrinks):\n{}",
            stale.join("\n")
        ));
    }
    if problems.is_empty() {
        Ok(())
    } else {
        Err(problems.join("\n\n"))
    }
}

#[cfg(test)]
#[path = "lib_tests.rs"]
mod tests;

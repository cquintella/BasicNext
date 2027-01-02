//! The production text of a file: what is left without its test items.

use std::collections::BTreeSet;

use super::{Token, tokens, without_comments};

/// What marks a test item at the top level of a file.
const TEST_ITEM: &str = "#[cfg(test)]";

/// `text` without its top-level `#[cfg(test)]` items, each replaced by as many
/// empty lines: what comes after a test item is production code too.
#[must_use]
pub fn production(text: &str) -> String {
    if !text.lines().any(|line| line.starts_with(TEST_ITEM)) {
        return text.to_owned();
    }
    let tokens = tokens(&without_comments(text));
    let mut test_lines = BTreeSet::new();
    for (index, line) in text.lines().enumerate() {
        let first = index + 1;
        if line.starts_with(TEST_ITEM) && !test_lines.contains(&first) {
            let start = tokens.partition_point(|token| token.line < first);
            let last = item_end(&tokens, start).map_or(usize::MAX, |end| tokens[end].line);
            test_lines.extend(first..=last.min(text.lines().count()));
        }
    }
    let mut kept = String::with_capacity(text.len());
    for (index, line) in text.split_inclusive('\n').enumerate() {
        kept.push_str(if test_lines.contains(&(index + 1)) {
            "\n"
        } else {
            line
        });
    }
    kept
}

/// The last token of the item whose attributes start at `start`: the `;` or
/// the closing brace that ends it, or `None` when the file ends first.
fn item_end(tokens: &[Token], start: usize) -> Option<usize> {
    let mut depth = 0_usize;
    let mut in_attribute = false;
    for (at, token) in tokens.iter().enumerate().skip(start) {
        match token.normal.as_str() {
            "#" if depth == 0 => in_attribute = true,
            "(" | "[" | "{" => depth += 1,
            closing @ (")" | "]" | "}") => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    if closing == "}" && !in_attribute {
                        return Some(at);
                    }
                    if closing == "]" {
                        in_attribute = false;
                    }
                }
            }
            ";" if depth == 0 => return Some(at),
            _ => {}
        }
    }
    None
}

//! Delimiters and precedence in written types.

use std::ops::Range;

/// Top-level parts of a type or parameter list. A bare FUNCTION starts a
/// member whose return type consumes the remaining ORs in that part.
pub(crate) fn type_parts<'a>(
    tokens: &'a [String],
    separator: &'a str,
) -> impl Iterator<Item = Range<usize>> + 'a {
    let mut start = 0;
    let mut depth = 0;
    (0..=tokens.len()).filter_map(move |index| {
        match tokens.get(index).map(String::as_str) {
            Some("LeftParen" | "LeftBracket") => depth += 1,
            Some("RightParen" | "RightBracket") => depth -= 1,
            Some(word)
                if depth == 0
                    && word == separator
                    && !(separator == "OR" && tokens[start] == "FUNCTION") =>
            {
                let part = start..index;
                start = index + 1;
                return Some(part);
            }
            None => return Some(start..index),
            _ => {}
        }
        None
    })
}

pub(crate) fn matching_right_paren(tokens: &[String]) -> Option<usize> {
    if tokens.first()?.as_str() != "LeftParen" {
        return None;
    }
    let mut depth = 0;
    for (index, token) in tokens.iter().enumerate() {
        match token.as_str() {
            "LeftParen" => depth += 1,
            "RightParen" => {
                depth -= 1;
                if depth == 0 {
                    return Some(index);
                }
            }
            _ => {}
        }
    }
    None
}

pub(crate) fn grouped_function(tokens: &[String]) -> Option<&[String]> {
    let close = matching_right_paren(tokens)?;
    (close + 1 == tokens.len() && tokens.get(1)?.as_str() == "FUNCTION").then(|| &tokens[1..close])
}

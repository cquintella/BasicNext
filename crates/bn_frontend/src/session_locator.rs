// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Where the text of a turn sits in the program a session builds around it,
//! so a diagnostic names the line and column of the turn as the user typed
//! it (ide-tooling.md: the same spans as `bni check`).
//!
//! A session embeds a turn in one of two ways: its trimmed text as is (a
//! declaration, an import, an expression inside `PRINT (...)` or `_ = (...)`),
//! or each of its lines indented one level as a statement of `Start`. The
//! locator finds that fragment in the synthesized text and maps byte offsets
//! inside it back to the turn. A position the session wrote around the turn
//! (a carried declaration, the `Start` header) is reported at the turn's
//! first character, the turn being what the session was checking.

use bn_diag::Diagnostic;
use bn_source::{Position, SourceFile, SourceId, Span};

/// The indentation a statement turn's lines take inside `Start`.
const STATEMENT_INDENT: usize = 4;

/// How the turn's text was written into the synthesized program.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Embedding {
    /// The trimmed turn, byte for byte.
    Trimmed,
    /// Every line of the turn behind [`STATEMENT_INDENT`] spaces.
    Indented,
}

/// Maps spans of one synthesized program back to the turn it embeds.
#[derive(Clone, Debug)]
pub struct TurnLocator {
    /// The synthesized program as the frontend session holds it: a span of
    /// another source (an imported module) is left as it is.
    source: SourceId,
    /// The turn as typed, and its own revision.
    turn: SourceFile,
    embedding: Embedding,
    /// Byte range of the embedded fragment in the synthesized program.
    fragment_start: usize,
    fragment_end: usize,
    /// Bytes the trimming removed before the turn's text.
    leading: usize,
}

impl TurnLocator {
    /// The locator of `synthetic`, a program built around `turn`; `None`
    /// when the program does not contain the turn (an empty turn).
    #[must_use]
    pub fn new(synthetic: &str, turn: &str, source: SourceId) -> Option<Self> {
        let trimmed = turn.trim();
        if trimmed.is_empty() {
            return None;
        }
        let indented = indented(turn);
        let (embedding, fragment_start, fragment_len) = match synthetic.rfind(&indented) {
            Some(start) => (Embedding::Indented, start, indented.len()),
            None => (Embedding::Trimmed, synthetic.rfind(trimmed)?, trimmed.len()),
        };
        Some(Self {
            source,
            turn: SourceFile::new("", turn),
            embedding,
            fragment_start,
            fragment_end: fragment_start + fragment_len,
            leading: turn.len() - turn.trim_start().len(),
        })
    }

    /// Moves every span of `diagnostic` that lies in the synthesized program
    /// to the turn.
    pub fn locate(&self, diagnostic: &mut Diagnostic) {
        diagnostic.span = self.span(diagnostic.span);
        if let Some(structured) = &mut diagnostic.structured {
            for label in &mut structured.labels {
                label.span = self.span(label.span);
            }
        }
    }

    fn span(&self, span: Span) -> Span {
        if span.start().source_id != self.source {
            return span;
        }
        let start = self.turn_offset(span.start().offset);
        let end = self.turn_offset(span.end().offset).max(start);
        Span::new(
            self.position(span.start(), start),
            self.position(span.end(), end),
        )
    }

    /// The byte offset in the turn of `offset` in the synthesized program.
    fn turn_offset(&self, offset: usize) -> usize {
        if offset < self.fragment_start || offset > self.fragment_end {
            return self.leading;
        }
        let relative = offset - self.fragment_start;
        match self.embedding {
            Embedding::Trimmed => self.leading + relative,
            Embedding::Indented => {
                // Line `k` of the fragment is line `k` of the turn behind the
                // indentation; a position inside the indentation is the line's
                // first character.
                let text = &self.turn.text;
                let mut fragment_line_start = 0;
                let mut turn_line_start = 0;
                for line in text.split_inclusive('\n') {
                    let fragment_line_len = STATEMENT_INDENT + line_text(line).len() + 1;
                    if relative < fragment_line_start + fragment_line_len {
                        let column =
                            (relative - fragment_line_start).saturating_sub(STATEMENT_INDENT);
                        return turn_line_start + column.min(line.len());
                    }
                    fragment_line_start += fragment_line_len;
                    turn_line_start += line.len();
                }
                text.len()
            }
        }
    }

    fn position(&self, original: Position, offset: usize) -> Position {
        let text = &self.turn.text;
        let offset = floor_char_boundary(text, offset.min(text.len()));
        let before = &text[..offset];
        let line_start = before.rfind('\n').map_or(0, |index| index + 1);
        Position {
            source_id: original.source_id,
            revision: self.turn.revision,
            offset,
            line: before.matches('\n').count() + 1,
            column: text[line_start..offset].chars().count() + 1,
        }
    }
}

/// `source` with each line indented one level, as a statement of `Start`.
pub(crate) fn indented(source: &str) -> String {
    let indent = " ".repeat(STATEMENT_INDENT);
    source.lines().fold(String::new(), |mut body, line| {
        body.push_str(&indent);
        body.push_str(line);
        body.push('\n');
        body
    })
}

/// The largest char boundary of `text` at or before `offset`.
fn floor_char_boundary(text: &str, mut offset: usize) -> usize {
    while !text.is_char_boundary(offset) {
        offset -= 1;
    }
    offset
}

/// A line of `split_inclusive('\n')` without its ending, as `str::lines`
/// gives it (`\n` or `\r\n`).
fn line_text(line: &str) -> &str {
    let line = line.strip_suffix('\n').unwrap_or(line);
    line.strip_suffix('\r').unwrap_or(line)
}

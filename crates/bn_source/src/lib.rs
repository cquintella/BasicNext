// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Shared source identity, revision and span types.
// Identifica qual arquivo originou determinado token, erro ou trecho.

#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct SourceId(pub u64);

impl SourceId {
    pub const UNKNOWN: Self = Self(0);
}

#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct Revision(pub u64);

impl Revision {
    pub const UNKNOWN: Self = Self(0);
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct Position {
    pub source_id: SourceId,
    pub revision: Revision,
    pub offset: usize,
    pub line: usize,
    pub column: usize,
}

impl Position {
    pub const UNKNOWN_SOURCE: SourceId = SourceId::UNKNOWN;
    pub const UNKNOWN_REVISION: Revision = Revision::UNKNOWN;
}

/// One point of a source in the compact form a [`Span`] stores: byte offset,
/// line and column as `u32`. A source is at most `bn_limits::source::SOURCE_BYTES`
/// (8 MiB), so every real coordinate fits; a larger one saturates at
/// `u32::MAX` rather than wrapping.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
struct Point {
    offset: u32,
    line: u32,
    column: u32,
}

impl Point {
    fn of(position: Position) -> Self {
        Self {
            offset: Self::narrow(position.offset),
            line: Self::narrow(position.line),
            column: Self::narrow(position.column),
        }
    }

    const fn origin() -> Self {
        Self {
            offset: 0,
            line: 1,
            column: 1,
        }
    }

    fn narrow(coordinate: usize) -> u32 {
        u32::try_from(coordinate).unwrap_or(u32::MAX)
    }

    fn widen(coordinate: u32) -> usize {
        usize::try_from(coordinate).unwrap_or(usize::MAX)
    }

    fn position(self, source_id: SourceId, revision: Revision) -> Position {
        Position {
            source_id,
            revision,
            offset: Self::widen(self.offset),
            line: Self::widen(self.line),
            column: Self::widen(self.column),
        }
    }
}

/// A range of one source. It keeps the source and revision once and its two
/// ends in compact form, so the front end and the IR, which hold one per
/// token and per instruction, stay small; [`Span::start`] and [`Span::end`]
/// give the ends back as full [`Position`]s.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct Span {
    source_id: SourceId,
    revision: Revision,
    start: Point,
    end: Point,
}

impl Span {
    /// The range from `start` to `end`. A span lies in one source: it takes
    /// the source and revision of `start`.
    #[must_use]
    pub fn new(start: Position, end: Position) -> Self {
        Self {
            source_id: start.source_id,
            revision: start.revision,
            start: Point::of(start),
            end: Point::of(end),
        }
    }

    /// The span of code that has no source text: an empty range at line 1,
    /// column 1 of no source. A diagnostic or an IR node built by the
    /// toolchain itself carries it.
    #[must_use]
    pub const fn unknown() -> Self {
        Self {
            source_id: Position::UNKNOWN_SOURCE,
            revision: Position::UNKNOWN_REVISION,
            start: Point::origin(),
            end: Point::origin(),
        }
    }

    #[must_use]
    pub fn start(self) -> Position {
        self.start.position(self.source_id, self.revision)
    }

    #[must_use]
    pub fn end(self) -> Position {
        self.end.position(self.source_id, self.revision)
    }

    /// Moves the end of the range to `end`, in the same source.
    pub fn set_end(&mut self, end: Position) {
        self.end = Point::of(end);
    }

    #[must_use]
    pub const fn source_id(self) -> SourceId {
        self.source_id
    }

    #[must_use]
    pub const fn revision(self) -> Revision {
        self.revision
    }
}

#[derive(Clone, Debug)]
pub struct SourceFile {
    pub name: String,
    pub text: String,
    pub source_id: SourceId,
    pub revision: Revision,
}

impl SourceFile {
    #[must_use]
    pub fn new(name: impl Into<String>, text: impl Into<String>) -> Self {
        let name = name.into();
        let text = text.into();
        Self {
            source_id: SourceId(stable_hash(name.as_bytes())),
            revision: Revision(stable_hash(text.as_bytes())),
            name,
            text,
        }
    }

    #[must_use]
    pub fn line(&self, number: usize) -> &str {
        self.text
            .lines()
            .nth(number.saturating_sub(1))
            .unwrap_or("")
    }
}

fn stable_hash(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        hash.wrapping_mul(0x0100_0000_01b3)
            .wrapping_add(u64::from(*byte))
    })
}

#[cfg(test)]
#[path = "lib_tests.rs"]
mod tests;

// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Output held before it is forwarded (a task's output until `AWAIT`, a
//! session turn's text until its answer), bounded to its last
//! [`OUTPUT_TAIL_BYTES`] bytes (0.7.md, "Isolation and conformance").

use std::collections::VecDeque;

/// How many bytes held output keeps (256 KiB); older bytes are dropped,
/// whole lines first.
pub const OUTPUT_TAIL_BYTES: usize = 256 * 1024;

/// The byte that ends a line.
const LINE_END: u8 = b'\n';

/// One run of bytes for one stream: whether it is standard error, and the
/// bytes.
pub type OutputPart = (bool, Vec<u8>);

/// Held output, in order, keeping at most its last [`OUTPUT_TAIL_BYTES`]
/// bytes.
#[derive(Debug, Default)]
pub struct OutputTail {
    /// One entry per line, the last one possibly unfinished.
    lines: VecDeque<OutputPart>,
    /// The bytes `lines` holds.
    held: usize,
    /// Bytes dropped to keep the bound.
    dropped: u64,
}

/// What [`OutputTail::take`] hands over.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct TakenOutput {
    /// Bytes dropped before these parts.
    pub dropped: u64,
    /// The kept parts, in order, runs of one stream joined.
    pub parts: Vec<OutputPart>,
}

impl OutputTail {
    /// Empty held output.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            lines: VecDeque::new(),
            held: 0,
            dropped: 0,
        }
    }

    /// Whether nothing is held and nothing was dropped.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.lines.is_empty() && self.dropped == 0
    }

    /// Appends `bytes` written to standard error (`error`) or standard
    /// output, dropping the oldest bytes past the bound.
    pub fn push(&mut self, error: bool, bytes: &[u8]) {
        // Bytes before the last `OUTPUT_TAIL_BYTES` of this write would be
        // dropped anyway; they are counted, never copied.
        let mut skip = bytes.len().saturating_sub(OUTPUT_TAIL_BYTES);
        // Whole lines go first: a cut inside a line moves past its end,
        // unless that line is the last one.
        if skip > 0
            && bytes[skip - 1] != LINE_END
            && let Some(end) = bytes[skip..].iter().position(|byte| *byte == LINE_END)
            && skip + end + 1 < bytes.len()
        {
            skip += end + 1;
        }
        if skip > 0 {
            self.drop_all();
            self.count_dropped(skip);
        }
        for piece in bytes[skip..].split_inclusive(|byte| *byte == LINE_END) {
            match self.lines.back_mut() {
                Some((stream, line)) if *stream == error && line.last() != Some(&LINE_END) => {
                    line.extend_from_slice(piece);
                }
                _ => self.lines.push_back((error, piece.to_vec())),
            }
            self.held = self.held.saturating_add(piece.len());
            self.bound();
        }
    }

    /// Drops the oldest whole lines past the bound; a single line past it
    /// keeps its end.
    fn bound(&mut self) {
        while self.held > OUTPUT_TAIL_BYTES && self.lines.len() > 1 {
            if let Some((_, line)) = self.lines.pop_front() {
                self.held -= line.len();
                self.count_dropped(line.len());
            }
        }
        if self.held > OUTPUT_TAIL_BYTES
            && let Some((_, line)) = self.lines.front_mut()
        {
            let excess = self.held - OUTPUT_TAIL_BYTES;
            line.drain(..excess);
            self.held = OUTPUT_TAIL_BYTES;
            self.count_dropped(excess);
        }
    }

    /// Drops everything held, counting it.
    fn drop_all(&mut self) {
        let held = std::mem::take(&mut self.held);
        self.lines.clear();
        self.count_dropped(held);
    }

    fn count_dropped(&mut self, count: usize) {
        let count = u64::try_from(count).unwrap_or(u64::MAX);
        self.dropped = self.dropped.saturating_add(count);
    }

    /// Appends what another holder handed over, its dropped count included.
    pub fn append(&mut self, taken: TakenOutput) {
        self.dropped = self.dropped.saturating_add(taken.dropped);
        for (error, bytes) in taken.parts {
            self.push(error, &bytes);
        }
    }

    /// The held output, leaving none.
    pub fn take(&mut self) -> TakenOutput {
        let dropped = std::mem::take(&mut self.dropped);
        self.held = 0;
        let mut parts: Vec<OutputPart> = Vec::new();
        for (error, line) in std::mem::take(&mut self.lines) {
            match parts.last_mut() {
                Some((stream, text)) if *stream == error => text.extend_from_slice(&line),
                _ => parts.push((error, line)),
            }
        }
        TakenOutput { dropped, parts }
    }
}

impl TakenOutput {
    /// The line that reports the dropped bytes, or `None` when none were.
    #[must_use]
    pub fn dropped_notice(&self) -> Option<String> {
        (self.dropped > 0).then(|| {
            let mut notice = bn_catalog::fill(
                "console",
                "output.tail_dropped",
                &[("bytes", &self.dropped), ("limit", &OUTPUT_TAIL_BYTES)],
            );
            notice.push(char::from(LINE_END));
            notice
        })
    }
}

#[cfg(test)]
#[path = "output_tail_tests.rs"]
mod tests;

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

/// One run of held bytes for one stream: whether it is standard error, and
/// how many bytes it covers.
#[derive(Debug, Clone, Copy)]
struct Run {
    error: bool,
    len: usize,
}

/// Held output, in order, keeping at most its last [`OUTPUT_TAIL_BYTES`]
/// bytes. The bytes sit in one deque and each run of one stream is a count:
/// memory stays bounded by the bytes, whatever the number of lines.
#[derive(Debug, Default)]
pub struct OutputTail {
    /// The held bytes, oldest first.
    bytes: VecDeque<u8>,
    /// The streams of `bytes`, in order; neighbours differ in stream.
    runs: VecDeque<Run>,
    /// Index in `bytes` of the last line end, if one is held.
    last_line_end: Option<usize>,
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
            bytes: VecDeque::new(),
            runs: VecDeque::new(),
            last_line_end: None,
            dropped: 0,
        }
    }

    /// Whether nothing is held and nothing was dropped.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.bytes.is_empty() && self.dropped == 0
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
        let kept = &bytes[skip..];
        if kept.is_empty() {
            return;
        }
        if let Some(end) = kept.iter().rposition(|byte| *byte == LINE_END) {
            self.last_line_end = Some(self.bytes.len() + end);
        }
        self.bytes.extend(kept);
        match self.runs.back_mut() {
            Some(run) if run.error == error => run.len += kept.len(),
            _ => self.runs.push_back(Run {
                error,
                len: kept.len(),
            }),
        }
        self.bound();
    }

    /// Drops the oldest whole lines past the bound; a single line past it
    /// keeps its end.
    fn bound(&mut self) {
        let held = self.bytes.len();
        let Some(excess) = held
            .checked_sub(OUTPUT_TAIL_BYTES)
            .filter(|excess| *excess > 0)
        else {
            return;
        };
        // The first line end at or after `excess - 1` that leaves a line
        // held; searched only up to the last line end, so the scan never
        // passes the bytes it then drops.
        let cut = self
            .last_line_end
            .map(|last| last.min(held - 2))
            .filter(|last| *last + 1 >= excess)
            .and_then(|last| {
                self.bytes
                    .range(excess - 1..=last)
                    .position(|byte| *byte == LINE_END)
                    .map(|offset| excess + offset)
            })
            .unwrap_or(excess);
        self.drop_front(cut);
    }

    /// Drops the oldest `count` held bytes, counting them.
    fn drop_front(&mut self, count: usize) {
        self.bytes.drain(..count);
        self.last_line_end = self.last_line_end.and_then(|end| end.checked_sub(count));
        let mut rest = count;
        while rest > 0
            && let Some(run) = self.runs.front_mut()
        {
            if run.len <= rest {
                rest -= run.len;
                self.runs.pop_front();
            } else {
                run.len -= rest;
                rest = 0;
            }
        }
        self.count_dropped(count);
    }

    /// Drops everything held, counting it.
    fn drop_all(&mut self) {
        let held = self.bytes.len();
        self.bytes.clear();
        self.runs.clear();
        self.last_line_end = None;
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
        self.last_line_end = None;
        let mut bytes = std::mem::take(&mut self.bytes);
        let mut held: &[u8] = bytes.make_contiguous();
        let mut parts: Vec<OutputPart> = Vec::with_capacity(self.runs.len());
        for run in std::mem::take(&mut self.runs) {
            let (text, rest) = held.split_at(run.len);
            parts.push((run.error, text.to_vec()));
            held = rest;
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

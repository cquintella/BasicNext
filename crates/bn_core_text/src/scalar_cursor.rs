// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

/// Scalar and byte offsets for one immutable UTF-8 payload. The owner resets
/// the cursor whenever the identity of the payload changes.
#[derive(Debug, Default)]
pub struct ScalarCursor {
    scalar: usize,
    byte: usize,
    ascii: Option<(usize, bool)>,
}

/// A small working set of immutable strings being traversed together.
#[derive(Debug)]
pub struct ScalarCursors<Key> {
    entries: std::collections::VecDeque<(Key, ScalarCursor)>,
}

impl<Key> Default for ScalarCursors<Key> {
    fn default() -> Self {
        Self::new()
    }
}

impl<Key> ScalarCursors<Key> {
    const CAPACITY: usize = 4;

    #[must_use]
    pub const fn new() -> Self {
        Self {
            entries: std::collections::VecDeque::new(),
        }
    }

    pub fn take(&mut self, mut matches: impl FnMut(&Key) -> bool) -> Option<(Key, ScalarCursor)> {
        let slot = self.entries.iter().position(|(key, _)| matches(key))?;
        self.entries.remove(slot)
    }

    pub fn remember(&mut self, key: Key, cursor: ScalarCursor) {
        if self.entries.len() == Self::CAPACITY {
            drop(self.entries.pop_back());
        }
        self.entries.push_front((key, cursor));
    }

    pub fn retain(&mut self, mut keep: impl FnMut(&Key) -> bool) {
        self.entries.retain(|(key, _)| keep(key));
    }
}

impl ScalarCursor {
    /// Reuse the previous boundary, including for repeated reads.
    pub fn read(&mut self, bytes: &[u8], index: usize) -> Option<char> {
        // Native concatenation can extend an existing allocation in place.
        let ascii = match self.ascii {
            Some((len, ascii)) if len == bytes.len() => ascii,
            _ => {
                let ascii = bytes.is_ascii();
                self.ascii = Some((bytes.len(), ascii));
                ascii
            }
        };
        if ascii {
            return bytes.get(index).copied().map(char::from);
        }
        if index < self.scalar {
            self.scalar = 0;
            self.byte = 0;
        }
        let tail = bytes.get(self.byte..)?;
        // A parser often skips punctuation. Do not validate the whole
        // remaining input for a short forward jump.
        let mut offset = 0;
        for _ in self.scalar..index {
            offset += scalar_prefix(tail.get(offset..)?)?.len_utf8();
        }
        let ch = scalar_prefix(tail.get(offset..)?)?;
        self.byte += offset;
        self.scalar = index;
        Some(ch)
    }
}

fn scalar_prefix(bytes: &[u8]) -> Option<char> {
    const MAX_SCALAR_BYTES: usize = 4;
    bytes[..bytes.len().min(MAX_SCALAR_BYTES)]
        .utf8_chunks()
        .next()?
        .valid()
        .chars()
        .next()
}

#[cfg(test)]
#[path = "scalar_cursor_tests.rs"]
mod tests;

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
    /// A miss costs a pass over the text, a hit at the end of the list some
    /// tens of comparisons.
    const CAPACITY: usize = 64;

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
    /// The word of a text that nobody has read.
    pub const UNREAD: u64 = 0;
    const ASCII: u64 = 1 << 62;
    const WIDE: u64 = 1 << 63;
    const OFFSET_BITS: u32 = 31;
    const OFFSET_MASK: u64 = (1 << Self::OFFSET_BITS) - 1;

    /// The cursor in one word, for an owner that keeps it in an atomic: both
    /// offsets in 31 bits each, the limit of a `STRING`. A cursor past that
    /// limit, or that read nothing, is [`Self::UNREAD`].
    #[must_use]
    pub fn to_word(&self) -> u64 {
        let (scalar, byte) = (self.scalar as u64, self.byte as u64);
        match self.ascii {
            Some((_, true)) => Self::ASCII,
            Some((_, false)) if scalar.max(byte) <= Self::OFFSET_MASK => {
                Self::WIDE | (scalar << Self::OFFSET_BITS) | byte
            }
            _ => Self::UNREAD,
        }
    }

    /// The cursor of a word made by [`Self::to_word`] for the same text, now
    /// `length` bytes long.
    #[must_use]
    pub fn from_word(word: u64, length: usize) -> Option<Self> {
        if word == Self::UNREAD {
            return None;
        }
        Some(Self {
            scalar: usize::try_from((word >> Self::OFFSET_BITS) & Self::OFFSET_MASK).ok()?,
            byte: usize::try_from(word & Self::OFFSET_MASK).ok()?,
            ascii: Some((length, Self::word_is_ascii(word))),
        })
    }

    #[must_use]
    pub const fn word_is_ascii(word: u64) -> bool {
        word & Self::ASCII != 0
    }

    /// Walks to `index` from the previous boundary, or from the start of the
    /// text when that is nearer.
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
        if index < self.scalar / 2 {
            self.scalar = 0;
            self.byte = 0;
        }
        while index < self.scalar {
            self.byte = previous_boundary(bytes, self.byte)?;
            self.scalar -= 1;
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

/// Where the character that ends before `byte` starts; `None` at the start.
fn previous_boundary(bytes: &[u8], byte: usize) -> Option<usize> {
    const CONTINUATION_MASK: u8 = 0b1100_0000;
    const CONTINUATION: u8 = 0b1000_0000;
    bytes
        .get(..byte)?
        .iter()
        .rposition(|unit| unit & CONTINUATION_MASK != CONTINUATION)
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

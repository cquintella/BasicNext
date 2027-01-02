// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! `text[index]` in time that grows with the distance from the last read of the
//! text, or from its start when that is nearer: each text keeps one position.

use super::{StringPrefix, prefix_of};
use bn_core_text::scalar_cursor::{ScalarCursor, ScalarCursors};
use std::cell::RefCell;
use std::ffi::c_char;
use std::sync::atomic::Ordering;

/// A shorter text is read from its start: the walk costs less than the position.
const MIN_BYTES: usize = 256;

/// The position of a text that nobody has read.
pub(super) const UNREAD: u64 = ScalarCursor::UNREAD;

thread_local! {
    /// Positions in static literals, which have no prefix. A literal is never
    /// freed, so its address names it for as long as the program runs.
    static LITERALS: RefCell<ScalarCursors<usize>> = const { RefCell::new(ScalarCursors::new()) };
}

/// The character at `index` of `text`, a live STRING whose bytes are `bytes`.
pub(super) fn read(text: *const c_char, bytes: &[u8], index: usize) -> Option<char> {
    if bytes.len() < MIN_BYTES {
        return std::str::from_utf8(bytes).ok()?.chars().nth(index);
    }
    let Some(prefix) = prefix_of(text) else {
        return read_literal(bytes, index);
    };
    // Threads may read one text at once. Each word is a whole position of this
    // text, so the last one written is right for all of them.
    let before = prefix.position.load(Ordering::Relaxed);
    let mut cursor = opened(ScalarCursor::from_word(before, bytes.len()), bytes)?;
    let result = cursor.read(bytes, index);
    let after = cursor.to_word();
    // ASCII text needs no position: its word stays, and readers share the line.
    if after != before {
        prefix.position.store(after, Ordering::Relaxed);
    }
    result
}

/// `cursor`, or the start of `bytes` when nobody read them, after the check
/// that they are text.
fn opened(cursor: Option<ScalarCursor>, bytes: &[u8]) -> Option<ScalarCursor> {
    if cursor.is_none() {
        std::str::from_utf8(bytes).ok()?;
    }
    Some(cursor.unwrap_or_default())
}

fn read_literal(bytes: &[u8], index: usize) -> Option<char> {
    let address = bytes.as_ptr().addr();
    let known = LITERALS
        .try_with(|cursors| {
            let (_, cursor) = cursors
                .try_borrow_mut()
                .ok()?
                .take(|owner| *owner == address)?;
            Some(cursor)
        })
        .ok()
        .flatten();
    let mut cursor = opened(known, bytes)?;
    let result = cursor.read(bytes, index);
    let _ = LITERALS.try_with(|cursors| {
        if let Ok(mut cursors) = cursors.try_borrow_mut() {
            cursors.remember(address, cursor);
        }
    });
    result
}

/// Keeps the position of a text right after `added` was put at its end. Only
/// the one holder of the text calls it, before the new length is seen.
pub(super) fn appended(prefix: &StringPrefix, added: &[u8]) {
    let before = prefix.position.load(Ordering::Relaxed);
    if ScalarCursor::word_is_ascii(before) && !added.is_ascii() {
        prefix.position.store(UNREAD, Ordering::Relaxed);
    }
}

#[cfg(test)]
#[path = "scalar_index_tests.rs"]
mod tests;

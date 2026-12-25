// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

use bn_core_text::scalar_cursor::{ScalarCursor, ScalarCursors};
use std::ffi::c_char;
use std::sync::{Mutex, PoisonError};

// Keep short temporary strings out of the cursor used by a longer scan.
const MIN_BYTES: usize = 256;
static POSITIONS: Mutex<ScalarCursors<usize>> = Mutex::new(ScalarCursors::new());

pub(super) fn read(bytes: &[u8], index: usize) -> Option<char> {
    if bytes.len() < MIN_BYTES {
        return std::str::from_utf8(bytes).ok()?.chars().nth(index);
    }
    let address = bytes.as_ptr().addr();
    let cached = POSITIONS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .take(|owner| *owner == address);
    let mut cursor = if let Some((_, cursor)) = cached {
        cursor
    } else {
        std::str::from_utf8(bytes).ok()?;
        ScalarCursor::default()
    };
    // Readers keep their STRING alive throughout this call. Do not hold
    // the process lock while reading bytes or walking Unicode boundaries.
    let result = cursor.read(bytes, index);
    let mut positions = POSITIONS.lock().unwrap_or_else(PoisonError::into_inner);
    positions.retain(|owner| *owner != address);
    positions.remember(address, cursor);
    result
}

// In-place concatenation only extends the existing prefix. Final release
// must invalidate the address before the allocator can reuse it.
pub(super) fn forget(ptr: *const c_char, len: u64) {
    if len >= MIN_BYTES as u64 {
        POSITIONS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .retain(|owner| *owner != ptr.addr());
    }
}

#[cfg(test)]
#[path = "scalar_index_tests.rs"]
mod tests;

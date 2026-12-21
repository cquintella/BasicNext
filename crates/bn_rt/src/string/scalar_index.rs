// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

use bn_core_text::scalar_cursor::ScalarCursor;
use std::ffi::c_char;
use std::sync::{Mutex, PoisonError};

// Keep short temporary strings out of the cursor used by a longer scan.
const MIN_BYTES: usize = 256;
static POSITION: Mutex<Option<(usize, ScalarCursor)>> = Mutex::new(None);

pub(super) fn read(bytes: &[u8], index: usize) -> Option<char> {
    if bytes.len() < MIN_BYTES {
        return std::str::from_utf8(bytes).ok()?.chars().nth(index);
    }
    let address = bytes.as_ptr().addr();
    let mut slot = POSITION.lock().unwrap_or_else(PoisonError::into_inner);
    if slot.as_ref().is_none_or(|(owner, _)| *owner != address) {
        std::str::from_utf8(bytes).ok()?;
        *slot = Some((address, ScalarCursor::default()));
    }
    slot.as_mut()?.1.read(bytes, index)
}

// In-place concatenation only extends the existing prefix. Final release
// must invalidate the address before the allocator can reuse it.
pub(super) fn forget(ptr: *const c_char, len: u64) {
    if len >= MIN_BYTES as u64 {
        let mut slot = POSITION.lock().unwrap_or_else(PoisonError::into_inner);
        if slot.as_ref().is_some_and(|(owner, _)| *owner == ptr.addr()) {
            *slot = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn release_invalidates_the_cursor_before_address_reuse() {
        let mut bytes = "😀".repeat(MIN_BYTES).into_bytes();
        assert_eq!(read(&bytes, 1), Some('😀'));
        forget(bytes.as_ptr().cast(), bytes.len() as u64);
        bytes.fill(b'a');
        bytes[2] = b'b';
        assert_eq!(read(&bytes, 2), Some('b'));
    }
}

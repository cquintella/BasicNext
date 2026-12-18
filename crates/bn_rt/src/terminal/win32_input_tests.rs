// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! The Win32 drain reads real console input records: the test writes key and
//! focus records into a console input buffer (`CONIN$`) and drains them.

use super::win32::{
    EventUnion, FOCUS_EVENT_TYPE, InputRecord, KEY_EVENT_TYPE, KeyEventRecord, drain_console_input,
};
use bn_core_text::keyboard::KeyboardState;
use bn_types::error_codes::keyboard::{KEY_NONE, KEY_SHIFT};
use std::ffi::c_void;

const GENERIC_READ: u32 = 0x8000_0000;
const GENERIC_WRITE: u32 = 0x4000_0000;
const FILE_SHARE_READ: u32 = 0x0000_0001;
const FILE_SHARE_WRITE: u32 = 0x0000_0002;
const OPEN_EXISTING: u32 = 3;
const VK_SHIFT: u16 = 0x10;
const SCAN_LEFT_SHIFT: u16 = 0x2A;
const SHIFT_PRESSED: u32 = 0x0010;

// SAFETY: foreign signatures match the Win32 Kernel32 ABI.
unsafe extern "system" {
    fn AllocConsole() -> i32;
    fn CreateFileW(
        file_name: *const u16,
        desired_access: u32,
        share_mode: u32,
        security_attributes: *mut c_void,
        creation_disposition: u32,
        flags_and_attributes: u32,
        template_file: *mut c_void,
    ) -> *mut c_void;
    fn CloseHandle(handle: *mut c_void) -> i32;
    fn FlushConsoleInputBuffer(console_input: *mut c_void) -> i32;
    fn WriteConsoleInputW(
        console_input: *mut c_void,
        buffer: *const InputRecord,
        length: u32,
        events_written: *mut u32,
    ) -> i32;
}

/// The input buffer of this process's console, created when the process has
/// none (a CI runner); closed on drop.
struct ConsoleInput(*mut c_void);

impl ConsoleInput {
    fn open() -> Self {
        // SAFETY: fails harmlessly when the process already has a console.
        let _ = unsafe { AllocConsole() };
        let name: Vec<u16> = "CONIN$\0".encode_utf16().collect();
        // SAFETY: `name` is NUL-terminated UTF-16 and outlives the call.
        let handle = unsafe {
            CreateFileW(
                name.as_ptr(),
                GENERIC_READ | GENERIC_WRITE,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                std::ptr::null_mut(),
                OPEN_EXISTING,
                0,
                std::ptr::null_mut(),
            )
        };
        let invalid = std::ptr::without_provenance_mut::<c_void>(usize::MAX);
        assert!(
            !handle.is_null() && handle != invalid,
            "open CONIN$: {}",
            std::io::Error::last_os_error()
        );
        // SAFETY: `handle` is a console input handle opened above.
        assert_ne!(
            unsafe { FlushConsoleInputBuffer(handle) },
            0,
            "flush CONIN$"
        );
        Self(handle)
    }

    fn write(&self, records: &[InputRecord]) {
        let length = u32::try_from(records.len()).expect("record count fits u32");
        let mut written = 0_u32;
        // SAFETY: `records` holds `length` initialized records.
        let wrote =
            unsafe { WriteConsoleInputW(self.0, records.as_ptr(), length, &raw mut written) };
        assert_ne!(
            wrote,
            0,
            "WriteConsoleInputW: {}",
            std::io::Error::last_os_error()
        );
        assert_eq!(written, length, "every record reaches the input buffer");
    }
}

impl Drop for ConsoleInput {
    fn drop(&mut self) {
        // SAFETY: closes the handle `open` returned, once.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

fn key(down: bool, virtual_key: u16, scan: u16, unicode: u16, state: u32) -> InputRecord {
    InputRecord {
        event_type: KEY_EVENT_TYPE,
        _reserved: 0,
        event: EventUnion {
            key_event: KeyEventRecord {
                key_down: i32::from(down),
                repeat_count: 1,
                virtual_key_code: virtual_key,
                virtual_scan_code: scan,
                unicode_char: unicode,
                control_key_state: state,
            },
        },
    }
}

fn focus(set: bool) -> InputRecord {
    InputRecord {
        event_type: FOCUS_EVENT_TYPE,
        _reserved: 0,
        event: EventUnion {
            focus_set: i32::from(set),
        },
    }
}

#[test]
fn console_records_reach_the_decoder() {
    let console = ConsoleInput::open();
    let a = u16::from(b'a');
    let vk_a = u16::from(b'A');
    console.write(&[
        key(true, vk_a, 0x1E, a, 0),
        key(false, vk_a, 0x1E, a, 0),
        key(true, VK_SHIFT, SCAN_LEFT_SHIFT, 0, SHIFT_PRESSED),
    ]);
    let mut state = KeyboardState::new(true);
    drain_console_input(console.0, &mut state).expect("drain console input");
    assert_eq!(state.poll_key(), i32::from(b'a'));
    assert_eq!(state.poll_key(), KEY_NONE);
    assert_eq!(state.is_down(KEY_SHIFT), Some(true));

    // Focus loss releases the held Shift: no key-up arrives for it.
    console.write(&[focus(false)]);
    drain_console_input(console.0, &mut state).expect("drain focus record");
    assert_eq!(state.is_down(KEY_SHIFT), Some(false));
}

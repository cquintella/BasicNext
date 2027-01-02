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
use std::fs::{File, OpenOptions};
use std::os::windows::io::AsRawHandle as _;

const VK_SHIFT: u16 = 0x10;
const SCAN_LEFT_SHIFT: u16 = 0x2A;
const SHIFT_PRESSED: u32 = 0x0010;

// SAFETY: foreign signatures match the Win32 Kernel32 ABI.
unsafe extern "system" {
    fn AllocConsole() -> i32;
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
struct ConsoleInput(File);

impl ConsoleInput {
    fn open() -> Self {
        // SAFETY: fails harmlessly when the process already has a console.
        let _ = unsafe { AllocConsole() };
        let input = OpenOptions::new()
            .read(true)
            .write(true)
            .open("CONIN$")
            .expect("open CONIN$");
        // SAFETY: `input` is an open console input handle.
        let flushed = unsafe { FlushConsoleInputBuffer(input.as_raw_handle()) };
        assert_ne!(flushed, 0, "flush CONIN$");
        Self(input)
    }

    fn handle(&self) -> *mut c_void {
        self.0.as_raw_handle()
    }

    fn write(&self, records: &[InputRecord]) {
        let length = u32::try_from(records.len()).expect("record count fits u32");
        let mut written = 0_u32;
        // SAFETY: `records` holds `length` initialized records.
        let wrote = unsafe {
            WriteConsoleInputW(self.handle(), records.as_ptr(), length, &raw mut written)
        };
        assert_ne!(
            wrote,
            0,
            "WriteConsoleInputW: {}",
            std::io::Error::last_os_error()
        );
        assert_eq!(written, length, "every record reaches the input buffer");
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
#[ignore = "other processes of the same console take the records; needs a console of its own"]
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
    drain_console_input(console.handle(), &mut state).expect("drain console input");
    assert_eq!(state.poll_key(), i32::from(b'a'));
    assert_eq!(state.poll_key(), KEY_NONE);
    assert_eq!(state.is_down(KEY_SHIFT), Some(true));

    // Focus loss releases the held Shift: no key-up arrives for it.
    console.write(&[focus(false)]);
    drain_console_input(console.handle(), &mut state).expect("drain focus record");
    assert_eq!(state.is_down(KEY_SHIFT), Some(false));
}

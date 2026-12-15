// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Pure safe keyboard input decoder, bounded FIFO queue, and live key-down state
//! shared by `bn_rt` and `bn_interpret_driver` (`language/0.7/keyboard.md`).

#![forbid(unsafe_code)]

use std::collections::{BTreeSet, VecDeque};

use bn_types::error_codes::keyboard as keys;

/// Fixed upper bound on pending unread keys (DEC-70 bounded memory).
pub const MAX_KEYBOARD_QUEUE: usize = 1024;
/// Fixed upper bound on simultaneously tracked held keys.
const MAX_DOWN_KEYS: usize = 128;
/// Fixed upper bound on an in-progress terminal escape sequence.
const MAX_ESC_SEQ_BYTES: usize = 32;

/// Pure keyboard queue, ANSI/Kitty escape decoder, and held-key state.
#[derive(Debug, Default)]
pub struct KeyboardState {
    queue: VecDeque<i32>,
    down: BTreeSet<i32>,
    key_up_supported: bool,
    esc_buf: [u8; MAX_ESC_SEQ_BYTES],
    esc_len: usize,
}

impl KeyboardState {
    #[must_use]
    pub fn new(key_up_supported: bool) -> Self {
        Self {
            queue: VecDeque::new(),
            down: BTreeSet::new(),
            key_up_supported,
            esc_buf: [0; MAX_ESC_SEQ_BYTES],
            esc_len: 0,
        }
    }

    pub fn set_key_up_supported(&mut self, supported: bool) {
        self.key_up_supported = supported;
        if !supported {
            self.down.clear();
        }
    }

    #[must_use]
    pub const fn key_up_supported(&self) -> bool {
        self.key_up_supported
    }

    #[must_use]
    pub fn key_available(&self) -> bool {
        !self.queue.is_empty()
    }

    pub fn poll_key(&mut self) -> i32 {
        self.queue.pop_front().unwrap_or(keys::KEY_NONE)
    }

    /// Returns `None` when the host/terminal does not deliver key-release events.
    #[must_use]
    pub fn is_down(&self, code: i32) -> Option<bool> {
        if !self.key_up_supported {
            return None;
        }
        Some(self.down.contains(&code))
    }

    /// Discards all pending unread keys and any partial escape sequence without
    /// altering live held-key state.
    pub fn flush(&mut self) {
        self.queue.clear();
        self.esc_len = 0;
    }

    fn push_key(&mut self, code: i32) {
        if code == keys::KEY_NONE {
            return;
        }
        if self.queue.len() < MAX_KEYBOARD_QUEUE {
            self.queue.push_back(code);
        }
    }

    fn apply_event(&mut self, code: i32, event_type: KeyEventType) {
        if code == keys::KEY_NONE {
            return;
        }
        match event_type {
            KeyEventType::Press | KeyEventType::Repeat => {
                if self.key_up_supported && self.down.len() < MAX_DOWN_KEYS {
                    self.down.insert(code);
                }
                self.push_key(code);
            }
            KeyEventType::Release => {
                if self.key_up_supported {
                    self.down.remove(&code);
                }
            }
        }
    }

    /// Decodes a chunk of raw terminal stdin bytes (ASCII, CSI, SS3, and Kitty CSI-u).
    pub fn feed_bytes(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            self.feed_byte(byte);
        }
    }

    /// Flushes a standalone pending `0x1B` byte as `KEY_ESC` once stdin has no
    /// immediately following bytes.
    pub fn finish_pending_escape(&mut self) {
        if self.esc_len == 1 && self.esc_buf[0] == 0x1B {
            self.esc_len = 0;
            self.push_key(keys::KEY_ESC);
        }
    }

    /// Translates one Win32 `KEY_EVENT_RECORD` into the portable key model.
    pub fn feed_win32_key(&mut self, virtual_key: u16, unicode_char: u16, key_down: bool) {
        let code = translate_win32_key(virtual_key, unicode_char);
        if code == keys::KEY_NONE {
            return;
        }
        let event = if key_down {
            KeyEventType::Press
        } else {
            KeyEventType::Release
        };
        self.apply_event(code, event);
    }

    fn feed_byte(&mut self, byte: u8) {
        if self.esc_len == 0 {
            if byte == 0x1B {
                self.esc_buf[0] = byte;
                self.esc_len = 1;
                return;
            }
            if let Some(code) = decode_single_byte(byte) {
                self.push_key(code);
            }
            return;
        }

        if self.esc_len == 1 {
            if byte == b'[' || byte == b'O' {
                self.esc_buf[1] = byte;
                self.esc_len = 2;
                return;
            }
            // Previous ESC was standalone; flush it and re-process `byte`.
            self.esc_len = 0;
            self.push_key(keys::KEY_ESC);
            self.feed_byte(byte);
            return;
        }

        if self.esc_len >= MAX_ESC_SEQ_BYTES {
            self.esc_len = 0;
            return;
        }
        self.esc_buf[self.esc_len] = byte;
        self.esc_len += 1;

        match self.esc_buf[1] {
            b'O' => {
                // SS3 sequence: ESC O <final>
                let final_byte = byte;
                self.esc_len = 0;
                if let Some(code) = decode_ss3(final_byte) {
                    self.push_key(code);
                }
            }
            b'[' => {
                if (0x40..=0x7E).contains(&byte) {
                    let len = self.esc_len;
                    let mut seq = [0_u8; MAX_ESC_SEQ_BYTES];
                    seq[..len].copy_from_slice(&self.esc_buf[..len]);
                    self.esc_len = 0;
                    if let Some((code, event_type)) = decode_csi(&seq[2..len]) {
                        self.apply_event(code, event_type);
                    }
                }
            }
            _ => {
                self.esc_len = 0;
            }
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum KeyEventType {
    Press,
    Repeat,
    Release,
}

fn decode_single_byte(byte: u8) -> Option<i32> {
    match byte {
        0x08 | 0x7F => Some(keys::KEY_BACKSPACE),
        0x09 => Some(keys::KEY_TAB),
        0x0A | 0x0D => Some(keys::KEY_ENTER),
        0x20..=0x7E => Some(i32::from(byte)),
        _ => None,
    }
}

fn decode_ss3(final_byte: u8) -> Option<i32> {
    match final_byte {
        b'A' => Some(keys::KEY_UP),
        b'B' => Some(keys::KEY_DOWN),
        b'C' => Some(keys::KEY_RIGHT),
        b'D' => Some(keys::KEY_LEFT),
        b'H' => Some(keys::KEY_HOME),
        b'F' => Some(keys::KEY_END),
        b'P' => Some(keys::KEY_F1),
        b'Q' => Some(keys::KEY_F2),
        b'R' => Some(keys::KEY_F3),
        b'S' => Some(keys::KEY_F4),
        _ => None,
    }
}

fn decode_csi(body: &[u8]) -> Option<(i32, KeyEventType)> {
    let (&final_byte, params) = body.split_last()?;
    let (primary, event_type) = parse_csi_params(params);
    let code = match final_byte {
        b'A' => keys::KEY_UP,
        b'B' => keys::KEY_DOWN,
        b'C' => keys::KEY_RIGHT,
        b'D' => keys::KEY_LEFT,
        b'H' => keys::KEY_HOME,
        b'F' => keys::KEY_END,
        b'P' => keys::KEY_F1,
        b'Q' => keys::KEY_F2,
        b'R' => keys::KEY_F3,
        b'S' => keys::KEY_F4,
        b'~' => decode_tilde_key(primary)?,
        b'u' => decode_kitty_codepoint(primary)?,
        _ => return None,
    };
    Some((code, event_type))
}

fn decode_tilde_key(param: u32) -> Option<i32> {
    match param {
        1 | 7 => Some(keys::KEY_HOME),
        2 => Some(keys::KEY_INSERT),
        3 => Some(keys::KEY_DELETE),
        4 | 8 => Some(keys::KEY_END),
        5 => Some(keys::KEY_PAGE_UP),
        6 => Some(keys::KEY_PAGE_DOWN),
        11 => Some(keys::KEY_F1),
        12 => Some(keys::KEY_F2),
        13 => Some(keys::KEY_F3),
        14 => Some(keys::KEY_F4),
        15 => Some(keys::KEY_F5),
        17 => Some(keys::KEY_F6),
        18 => Some(keys::KEY_F7),
        19 => Some(keys::KEY_F8),
        20 => Some(keys::KEY_F9),
        21 => Some(keys::KEY_F10),
        23 => Some(keys::KEY_F11),
        24 => Some(keys::KEY_F12),
        _ => None,
    }
}

fn decode_kitty_codepoint(codepoint: u32) -> Option<i32> {
    match codepoint {
        8 | 127 => Some(keys::KEY_BACKSPACE),
        9 => Some(keys::KEY_TAB),
        13 => Some(keys::KEY_ENTER),
        27 => Some(keys::KEY_ESC),
        32..=126 => i32::try_from(codepoint).ok(),
        // Kitty functional key codepoints for modifiers (left/right Shift, Ctrl, Alt).
        57441 | 57447 => Some(keys::KEY_SHIFT),
        57442 | 57448 => Some(keys::KEY_CTRL),
        57443 | 57449 => Some(keys::KEY_ALT),
        _ => None,
    }
}

/// Parses CSI parameter bytes of the form `primary[:shifted][;mod[:event_type]]`.
fn parse_csi_params(params: &[u8]) -> (u32, KeyEventType) {
    let mut parts = params.split(|&b| b == b';');
    let first = parts.next().unwrap_or(&[]);
    let mut first_subs = first.split(|&b| b == b':');
    let base = first_subs.next().and_then(parse_ascii_u32).unwrap_or(0);
    let shifted = first_subs.next().and_then(parse_ascii_u32);
    let second = parts.next();
    let modifier = second
        .and_then(|s| s.split(|&b| b == b':').next())
        .and_then(parse_ascii_u32)
        .unwrap_or(1);
    let shift_active = modifier.saturating_sub(1) & 1 != 0;
    let primary = if shift_active {
        shifted.unwrap_or(base)
    } else {
        base
    };
    let event_type = second
        .and_then(|s| s.split(|&b| b == b':').nth(1))
        .and_then(parse_ascii_u32)
        .map_or(KeyEventType::Press, |ev| match ev {
            2 => KeyEventType::Repeat,
            3 => KeyEventType::Release,
            _ => KeyEventType::Press,
        });
    (primary, event_type)
}

fn parse_ascii_u32(bytes: &[u8]) -> Option<u32> {
    if bytes.is_empty() {
        return None;
    }
    let mut value = 0_u32;
    for &byte in bytes {
        if !byte.is_ascii_digit() {
            return None;
        }
        value = value.checked_mul(10)?.checked_add(u32::from(byte - b'0'))?;
    }
    Some(value)
}

fn translate_win32_key(virtual_key: u16, unicode_char: u16) -> i32 {
    match virtual_key {
        0x08 => keys::KEY_BACKSPACE,
        0x09 => keys::KEY_TAB,
        0x0D => keys::KEY_ENTER,
        0x10 => keys::KEY_SHIFT,
        0x11 => keys::KEY_CTRL,
        0x12 => keys::KEY_ALT,
        0x1B => keys::KEY_ESC,
        0x20 => keys::KEY_SPACE,
        0x21 => keys::KEY_PAGE_UP,
        0x22 => keys::KEY_PAGE_DOWN,
        0x23 => keys::KEY_END,
        0x24 => keys::KEY_HOME,
        0x25 => keys::KEY_LEFT,
        0x26 => keys::KEY_UP,
        0x27 => keys::KEY_RIGHT,
        0x28 => keys::KEY_DOWN,
        0x2D => keys::KEY_INSERT,
        0x2E => keys::KEY_DELETE,
        0x70 => keys::KEY_F1,
        0x71 => keys::KEY_F2,
        0x72 => keys::KEY_F3,
        0x73 => keys::KEY_F4,
        0x74 => keys::KEY_F5,
        0x75 => keys::KEY_F6,
        0x76 => keys::KEY_F7,
        0x77 => keys::KEY_F8,
        0x78 => keys::KEY_F9,
        0x79 => keys::KEY_F10,
        0x7A => keys::KEY_F11,
        0x7B => keys::KEY_F12,
        _ => {
            if (0x20..=0x7E).contains(&unicode_char) {
                i32::from(unicode_char)
            } else {
                keys::KEY_NONE
            }
        }
    }
}

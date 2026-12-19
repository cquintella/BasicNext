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
/// Delay in milliseconds before a lone `0x1B` byte resolves as `KEY_ESC`.
pub const ESC_DISAMBIGUATION_MS: u64 = 25;
/// Fixed upper bound on simultaneously tracked held keys.
const MAX_DOWN_KEYS: usize = 128;
/// Fixed upper bound on an in-progress terminal escape sequence payload.
const MAX_ESC_SEQ_BYTES: usize = 32;

const MOD_LSHIFT: u16 = 1 << 0;
const MOD_RSHIFT: u16 = 1 << 1;
const MOD_GEN_SHIFT: u16 = 1 << 2;
const MOD_SHIFT_MASK: u16 = MOD_LSHIFT | MOD_RSHIFT | MOD_GEN_SHIFT;

const MOD_LCTRL: u16 = 1 << 3;
const MOD_RCTRL: u16 = 1 << 4;
const MOD_GEN_CTRL: u16 = 1 << 5;
const MOD_CTRL_MASK: u16 = MOD_LCTRL | MOD_RCTRL | MOD_GEN_CTRL;

const MOD_LALT: u16 = 1 << 6;
const MOD_RALT: u16 = 1 << 7;
const MOD_GEN_ALT: u16 = 1 << 8;
const MOD_ALT_MASK: u16 = MOD_LALT | MOD_RALT | MOD_GEN_ALT;

// One modifier key: its own bit, the aggregate code `IsDown` reports, and
// the bits of its group (both sides and the side-less generic key).
const LSHIFT: DecodedKey = modifier(MOD_LSHIFT, keys::KEY_SHIFT, MOD_SHIFT_MASK);
const RSHIFT: DecodedKey = modifier(MOD_RSHIFT, keys::KEY_SHIFT, MOD_SHIFT_MASK);
const GEN_SHIFT: DecodedKey = modifier(MOD_GEN_SHIFT, keys::KEY_SHIFT, MOD_SHIFT_MASK);
const LCTRL: DecodedKey = modifier(MOD_LCTRL, keys::KEY_CTRL, MOD_CTRL_MASK);
const RCTRL: DecodedKey = modifier(MOD_RCTRL, keys::KEY_CTRL, MOD_CTRL_MASK);
const GEN_CTRL: DecodedKey = modifier(MOD_GEN_CTRL, keys::KEY_CTRL, MOD_CTRL_MASK);
const LALT: DecodedKey = modifier(MOD_LALT, keys::KEY_ALT, MOD_ALT_MASK);
const RALT: DecodedKey = modifier(MOD_RALT, keys::KEY_ALT, MOD_ALT_MASK);
const GEN_ALT: DecodedKey = modifier(MOD_GEN_ALT, keys::KEY_ALT, MOD_ALT_MASK);

const fn modifier(bit: u16, aggregate: i32, group_mask: u16) -> DecodedKey {
    DecodedKey::Modifier {
        bit,
        aggregate,
        group_mask,
    }
}

/// Kitty keyboard protocol codes of the modifier keys.
const KITTY_MODIFIERS: [(u32, DecodedKey); 6] = [
    (57441, LSHIFT),
    (57447, RSHIFT),
    (57442, LCTRL),
    (57448, RCTRL),
    (57443, LALT),
    (57449, RALT),
];

/// First byte of a parameter-less two-byte escape that opens a sequence.
const CSI_INTRODUCER: u8 = b'[';
const SS3_INTRODUCER: u8 = b'O';
/// Final byte range of CSI and SS3 sequences (ECMA-48).
const SEQUENCE_FINAL: std::ops::RangeInclusive<u8> = 0x40..=0x7E;
/// Parameter and intermediate byte range of CSI sequences (ECMA-48).
const CSI_PARAMETER: std::ops::RangeInclusive<u8> = 0x20..=0x3F;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum EscState {
    #[default]
    Idle,
    /// Standalone `0x1B` received at `since_ms`; may start a CSI/SS3 sequence.
    Esc { since_ms: u64 },
    /// `ESC O` received; collecting optional modifier digits before final byte.
    Ss3 {
        buf: [u8; MAX_ESC_SEQ_BYTES],
        len: usize,
    },
    /// `ESC [` received; collecting parameter bytes until final byte `0x40..=0x7E`.
    Csi {
        buf: [u8; MAX_ESC_SEQ_BYTES],
        len: usize,
    },
    /// Consuming remainder of an overflowed or flushed CSI/SS3 sequence until final byte.
    DiscardSequence,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum KeyEventType {
    Press,
    Repeat,
    Release,
}

/// Identity of the physical key behind a key event, stable across modifier
/// changes between its press and its release.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
enum PhysicalKey {
    /// Kitty base (unshifted) key codepoint.
    Kitty(u32),
    /// Win32 virtual-key code.
    /// Win32 scan code with the enhanced flag, or the virtual key when the
    /// record carries no scan code.
    Win32(u32),
    /// A key whose sequence names it directly (arrows, `~` keys).
    Code(i32),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum DecodedKey {
    Key {
        code: i32,
        physical: PhysicalKey,
        /// Pressed while Ctrl or Alt was held: updates `IsDown` but is not queued
        /// unless it is a control key.
        chord: bool,
    },
    Modifier {
        bit: u16,
        aggregate: i32,
        group_mask: u16,
    },
    CtrlC,
}

/// Pure keyboard queue, ANSI/Kitty escape decoder, and held-key state.
#[derive(Debug, Default)]
pub struct KeyboardState {
    queue: VecDeque<i32>,
    /// Aggregate modifier codes (`KEY_SHIFT`, `KEY_CTRL`, `KEY_ALT`) held down.
    modifiers_down: BTreeSet<i32>,
    /// Held non-modifier keys: each physical key with every code it produced
    /// since its press (a modifier may change while it is held).
    held: BTreeSet<(PhysicalKey, i32)>,
    mod_bits: u16,
    key_up_supported: bool,
    ctrl_c_requested: bool,
    esc: EscState,
    /// The last Win32 record was a fresh Left Ctrl press, which `AltGr` sends.
    win32_fake_ctrl_candidate: bool,
}

impl KeyboardState {
    #[must_use]
    pub fn new(key_up_supported: bool) -> Self {
        Self {
            queue: VecDeque::new(),
            modifiers_down: BTreeSet::new(),
            held: BTreeSet::new(),
            mod_bits: 0,
            key_up_supported,
            ctrl_c_requested: false,
            esc: EscState::Idle,
            win32_fake_ctrl_candidate: false,
        }
    }

    pub fn set_key_up_supported(&mut self, supported: bool) {
        self.key_up_supported = supported;
        if !supported {
            self.clear_held();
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

    /// Returns `true` once when a Kitty-encoded `Ctrl+C` press was observed.
    pub fn take_ctrl_c_requested(&mut self) -> bool {
        std::mem::take(&mut self.ctrl_c_requested)
    }

    /// Returns `None` when the host/terminal does not deliver key-release events.
    #[must_use]
    pub fn is_down(&self, code: i32) -> Option<bool> {
        if !self.key_up_supported {
            return None;
        }
        Some(self.modifiers_down.contains(&code) || self.held.iter().any(|&(_, held)| held == code))
    }

    /// Discards all pending unread keys without altering live held-key state.
    /// Any in-progress CSI/SS3 sequence transitions to discard mode so trailing
    /// bytes arriving after `Flush()` cannot be forged into printable keys.
    pub fn flush(&mut self) {
        self.queue.clear();
        self.esc = match self.esc {
            EscState::Idle | EscState::Esc { .. } => EscState::Idle,
            EscState::Ss3 { .. } | EscState::Csi { .. } | EscState::DiscardSequence => {
                EscState::DiscardSequence
            }
        };
    }

    /// Resets queue, escape parser, and held-key state when leaving raw keyboard mode.
    pub fn reset_all(&mut self) {
        self.queue.clear();
        self.clear_held();
        self.key_up_supported = false;
        self.ctrl_c_requested = false;
        self.esc = EscState::Idle;
        self.win32_fake_ctrl_candidate = false;
    }

    fn push_key(&mut self, code: i32) {
        if code == keys::KEY_NONE {
            return;
        }
        if self.queue.len() < MAX_KEYBOARD_QUEUE {
            self.queue.push_back(code);
        }
    }

    fn clear_held(&mut self) {
        self.modifiers_down.clear();
        self.held.clear();
        self.mod_bits = 0;
    }

    fn held_count(&self) -> usize {
        self.modifiers_down.len() + self.held.len()
    }

    /// Frees every code the physical key produced while it was held.
    fn release_physical(&mut self, physical: PhysicalKey) {
        self.held.retain(|&(key, _)| key != physical);
    }

    fn apply_decoded(&mut self, decoded: DecodedKey, event_type: KeyEventType) {
        match decoded {
            DecodedKey::CtrlC => {
                if event_type == KeyEventType::Press {
                    self.ctrl_c_requested = true;
                }
            }
            DecodedKey::Modifier {
                bit,
                aggregate,
                group_mask,
            } => self.apply_modifier(bit, aggregate, group_mask, event_type),
            DecodedKey::Key {
                code,
                physical,
                chord,
            } => self.apply_key(code, physical, chord, event_type),
        }
    }

    fn apply_modifier(&mut self, bit: u16, aggregate: i32, group_mask: u16, event: KeyEventType) {
        if !self.key_up_supported {
            return;
        }
        if event == KeyEventType::Release {
            self.mod_bits &= !bit;
            if (self.mod_bits & group_mask) == 0 {
                self.modifiers_down.remove(&aggregate);
            }
        } else {
            self.mod_bits |= bit;
            if self.held_count() < MAX_DOWN_KEYS {
                self.modifiers_down.insert(aggregate);
            }
        }
    }

    fn apply_key(&mut self, code: i32, physical: PhysicalKey, chord: bool, event: KeyEventType) {
        if code == keys::KEY_NONE {
            return;
        }
        if event == KeyEventType::Release {
            self.release_physical(physical);
            return;
        }
        if self.key_up_supported && self.held_count() < MAX_DOWN_KEYS {
            self.held.insert((physical, code));
        }
        if !chord || is_control_key(code) {
            self.push_key(code);
        }
    }

    /// Decodes a chunk of raw terminal stdin bytes at monotonic timestamp `now_ms`.
    pub fn feed_bytes_at(&mut self, bytes: &[u8], now_ms: u64) {
        for &byte in bytes {
            self.feed_byte(byte, now_ms);
        }
    }

    /// Flushes a standalone pending `0x1B` byte as `KEY_ESC` once
    /// [`ESC_DISAMBIGUATION_MS`] has elapsed with no follow-up bytes.
    pub fn finish_pending_escape_at(&mut self, now_ms: u64) {
        if let EscState::Esc { since_ms } = self.esc
            && now_ms.saturating_sub(since_ms) >= ESC_DISAMBIGUATION_MS
        {
            self.esc = EscState::Idle;
            self.push_key(keys::KEY_ESC);
        }
    }

    /// Translates a Win32 key event known only by virtual key and character
    /// (no scan code or control-key state): sides are not distinguished.
    pub fn feed_win32_key(&mut self, virtual_key: u16, unicode_char: u16, key_down: bool) {
        self.feed_win32_record(Win32KeyRecord {
            virtual_key,
            scan_code: 0,
            unicode_char,
            key_down,
            control_key_state: 0,
        });
    }

    /// Translates one Win32 `KEY_EVENT_RECORD` into the portable key model.
    ///
    /// The physical key is the scan code with the enhanced-key flag, which
    /// also tells left and right modifiers apart. A key-down for a key already
    /// held is a repeat. The synthetic Left Ctrl press Windows sends right
    /// before Right Alt for `AltGr` is withdrawn when that Right Alt arrives.
    pub fn feed_win32_record(&mut self, record: Win32KeyRecord) {
        let virtual_key = sided_virtual_key(record);
        let physical = win32_physical(record);
        if record.key_down && virtual_key == VK_RMENU && self.win32_fake_ctrl_candidate {
            self.apply_decoded(LCTRL, KeyEventType::Release);
        }
        let held_before = match translate_win32_key(virtual_key, 0, physical) {
            Some(DecodedKey::Modifier { bit, .. }) => (self.mod_bits & bit) != 0,
            _ => self.held.iter().any(|&(key, _)| key == physical),
        };
        self.win32_fake_ctrl_candidate =
            record.key_down && virtual_key == VK_LCONTROL && !held_before;
        let event = match (record.key_down, held_before) {
            (false, _) => KeyEventType::Release,
            (true, true) => KeyEventType::Repeat,
            (true, false) => KeyEventType::Press,
        };
        match translate_win32_key(virtual_key, record.unicode_char, physical) {
            Some(DecodedKey::Key { code, physical, .. }) => {
                let chord = self.win32_chord(record.control_key_state);
                self.apply_decoded(
                    DecodedKey::Key {
                        code,
                        physical,
                        chord,
                    },
                    event,
                );
            }
            Some(decoded) => self.apply_decoded(decoded, event),
            // A release the record no longer names a character for (the
            // modifier changed while held) still frees its physical key.
            None if !record.key_down => self.release_physical(physical),
            None => {}
        }
    }

    /// Releases every held key and modifier, as when the console loses focus
    /// and no further key-up event will arrive; the queue is kept.
    pub fn release_all_keys(&mut self) {
        self.clear_held();
        self.win32_fake_ctrl_candidate = false;
    }

    /// Ctrl or Alt is held, from the console record or the tracked state.
    /// Both together are `AltGr` (or Ctrl+Alt), which composes a character the
    /// way a terminal delivers it unmodified, so it is no chord.
    const fn win32_chord(&self, control_key_state: u32) -> bool {
        let ctrl =
            (control_key_state & WIN32_CTRL_PRESSED) != 0 || (self.mod_bits & MOD_CTRL_MASK) != 0;
        let alt =
            (control_key_state & WIN32_ALT_PRESSED) != 0 || (self.mod_bits & MOD_ALT_MASK) != 0;
        ctrl != alt
    }

    /// A byte outside the sequence grammar ends it; a control key such as
    /// Enter or Tab keeps its meaning instead of being swallowed.
    fn abort_sequence_with(&mut self, byte: u8) {
        self.esc = EscState::Idle;
        self.push_single_byte(byte);
    }

    fn feed_byte(&mut self, byte: u8, now_ms: u64) {
        // A byte arriving after the disambiguation delay does not extend a
        // pending `ESC`: that `ESC` was a key of its own.
        self.finish_pending_escape_at(now_ms);
        if byte == 0x1B {
            if matches!(self.esc, EscState::Esc { .. }) {
                self.push_key(keys::KEY_ESC);
            }
            self.esc = EscState::Esc { since_ms: now_ms };
            return;
        }
        match self.esc {
            EscState::Idle => self.push_single_byte(byte),
            EscState::Esc { .. } => self.feed_after_esc(byte),
            EscState::Ss3 { buf, len } => self.feed_ss3(byte, buf, len),
            EscState::Csi { buf, len } => self.feed_csi(byte, buf, len),
            EscState::DiscardSequence => self.feed_discarded(byte),
        }
    }

    fn push_single_byte(&mut self, byte: u8) {
        if let Some(code) = decode_single_byte(byte) {
            self.push_key(code);
        }
    }

    /// The byte after `ESC`: a sequence introducer, or the key of an Alt
    /// chord typed inside the disambiguation delay, of which only a control
    /// key enters the queue.
    fn feed_after_esc(&mut self, byte: u8) {
        let empty = [0; MAX_ESC_SEQ_BYTES];
        self.esc = match byte {
            CSI_INTRODUCER => EscState::Csi { buf: empty, len: 0 },
            SS3_INTRODUCER => EscState::Ss3 { buf: empty, len: 0 },
            _ => {
                if let Some(code) = decode_single_byte(byte).filter(|&code| is_control_key(code)) {
                    self.push_key(code);
                }
                EscState::Idle
            }
        };
    }

    fn feed_ss3(&mut self, byte: u8, buf: [u8; MAX_ESC_SEQ_BYTES], len: usize) {
        if SEQUENCE_FINAL.contains(&byte) {
            self.esc = EscState::Idle;
            if ss3_params_valid(&buf[..len])
                && let Some(code) = decode_ss3(byte)
            {
                self.push_key(code);
            }
        } else if byte.is_ascii_digit() || byte == b';' {
            self.esc = append_param(buf, len, byte, |buf, len| EscState::Ss3 { buf, len });
        } else {
            self.abort_sequence_with(byte);
        }
    }

    fn feed_csi(&mut self, byte: u8, buf: [u8; MAX_ESC_SEQ_BYTES], len: usize) {
        if SEQUENCE_FINAL.contains(&byte) {
            self.esc = EscState::Idle;
            if let Some((decoded, event_type)) = decode_csi(&buf[..len], byte) {
                self.apply_decoded(decoded, event_type);
            }
        } else if CSI_PARAMETER.contains(&byte) {
            self.esc = append_param(buf, len, byte, |buf, len| EscState::Csi { buf, len });
        } else {
            self.abort_sequence_with(byte);
        }
    }

    /// The rest of an overflowed or flushed sequence is dropped up to its
    /// final byte; a byte outside the grammar ends it and keeps its key.
    fn feed_discarded(&mut self, byte: u8) {
        if SEQUENCE_FINAL.contains(&byte) {
            self.esc = EscState::Idle;
        } else if !CSI_PARAMETER.contains(&byte) {
            self.abort_sequence_with(byte);
        }
    }
}

/// Control keys keep their code even when typed as a Ctrl or Alt chord.
const fn is_control_key(code: i32) -> bool {
    matches!(
        code,
        keys::KEY_BACKSPACE | keys::KEY_TAB | keys::KEY_ENTER | keys::KEY_ESC
    )
}

/// The state after appending one parameter byte, or discard mode once the
/// fixed bound is reached.
fn append_param(
    mut buf: [u8; MAX_ESC_SEQ_BYTES],
    len: usize,
    byte: u8,
    state: fn([u8; MAX_ESC_SEQ_BYTES], usize) -> EscState,
) -> EscState {
    match buf.get_mut(len) {
        Some(slot) => {
            *slot = byte;
            state(buf, len + 1)
        }
        None => EscState::DiscardSequence,
    }
}

fn ss3_params_valid(params: &[u8]) -> bool {
    params.iter().all(|&b| b.is_ascii_digit() || b == b';')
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

fn decode_csi(params: &[u8], final_byte: u8) -> Option<(DecodedKey, KeyEventType)> {
    // Reject private prefixes (`?`, `>`, `<`, `=`) and intermediate bytes.
    if !params
        .iter()
        .all(|&b| b.is_ascii_digit() || b == b';' || b == b':')
    {
        return None;
    }
    let parsed = parse_csi_params(params)?;
    let decoded = match final_byte {
        b'A' | b'B' | b'C' | b'D' | b'H' | b'F' | b'P' | b'Q' | b'R' | b'S' => {
            // Cursor Position Reports (`ESC [ row ; col R`) and other multi-param
            // responses have `base > 1` or more than 2 fields; reject them.
            if (parsed.base != 0 && parsed.base != 1) || parsed.extra_fields {
                return None;
            }
            let code = decode_ss3(final_byte)?;
            DecodedKey::Key {
                code,
                physical: PhysicalKey::Code(code),
                chord: parsed.is_chord(),
            }
        }
        b'~' => {
            let code = decode_tilde_key(parsed.base)?;
            DecodedKey::Key {
                code,
                physical: PhysicalKey::Code(code),
                chord: parsed.is_chord(),
            }
        }
        b'u' => decode_kitty_csi_u(parsed)?,
        _ => return None,
    };
    Some((decoded, parsed.event_type))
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

fn decode_kitty_csi_u(parsed: CsiParams) -> Option<DecodedKey> {
    let mods = parsed.modifier.saturating_sub(1);
    let shift = (mods & 1) != 0;
    let ctrl_only = (mods & !(64 | 128)) == 4;
    let caps_lock = (mods & 64) != 0;

    if ctrl_only && matches!(parsed.base, 67 | 99) {
        return Some(DecodedKey::CtrlC);
    }

    if let Some(decoded) = lookup(&KITTY_MODIFIERS, parsed.base) {
        return Some(decoded);
    }

    let effective = if (97..=122).contains(&parsed.base) {
        if shift ^ caps_lock {
            if shift && !caps_lock {
                parsed.shifted.unwrap_or(parsed.base - 32)
            } else {
                parsed.base - 32
            }
        } else {
            parsed.base
        }
    } else if shift {
        parsed.shifted.unwrap_or(parsed.base)
    } else {
        parsed.base
    };

    let code = decode_kitty_scalar(effective)?;
    Some(DecodedKey::Key {
        code,
        physical: PhysicalKey::Kitty(parsed.base),
        chord: parsed.is_chord(),
    })
}

// Kitty keyboard protocol functional codes of the numeric keypad.
const KITTY_KP_0: u32 = 57399;
const KITTY_KP_9: u32 = 57408;
const KITTY_KP_DECIMAL: u32 = 57409;
const KITTY_KP_DIVIDE: u32 = 57410;
const KITTY_KP_MULTIPLY: u32 = 57411;
const KITTY_KP_SUBTRACT: u32 = 57412;
const KITTY_KP_ADD: u32 = 57413;
const KITTY_KP_ENTER: u32 = 57414;
const KITTY_KP_EQUAL: u32 = 57415;
const KITTY_KP_SEPARATOR: u32 = 57416;
const KITTY_KP_LEFT: u32 = 57417;
const KITTY_KP_RIGHT: u32 = 57418;
const KITTY_KP_UP: u32 = 57419;
const KITTY_KP_DOWN: u32 = 57420;
const KITTY_KP_PAGE_UP: u32 = 57421;
const KITTY_KP_PAGE_DOWN: u32 = 57422;
const KITTY_KP_HOME: u32 = 57423;
const KITTY_KP_END: u32 = 57424;
const KITTY_KP_INSERT: u32 = 57425;
const KITTY_KP_DELETE: u32 = 57426;

fn decode_kitty_scalar(codepoint: u32) -> Option<i32> {
    match codepoint {
        KITTY_KP_0..=KITTY_KP_9 => i32::try_from(codepoint - KITTY_KP_0)
            .ok()
            .map(|digit| i32::from(b'0') + digit),
        KITTY_KP_DECIMAL => Some(i32::from(b'.')),
        KITTY_KP_DIVIDE => Some(i32::from(b'/')),
        KITTY_KP_MULTIPLY => Some(i32::from(b'*')),
        KITTY_KP_SUBTRACT => Some(i32::from(b'-')),
        KITTY_KP_ADD => Some(i32::from(b'+')),
        KITTY_KP_ENTER => Some(keys::KEY_ENTER),
        KITTY_KP_EQUAL => Some(i32::from(b'=')),
        KITTY_KP_SEPARATOR => Some(i32::from(b',')),
        KITTY_KP_LEFT => Some(keys::KEY_LEFT),
        KITTY_KP_RIGHT => Some(keys::KEY_RIGHT),
        KITTY_KP_UP => Some(keys::KEY_UP),
        KITTY_KP_DOWN => Some(keys::KEY_DOWN),
        KITTY_KP_PAGE_UP => Some(keys::KEY_PAGE_UP),
        KITTY_KP_PAGE_DOWN => Some(keys::KEY_PAGE_DOWN),
        KITTY_KP_HOME => Some(keys::KEY_HOME),
        KITTY_KP_END => Some(keys::KEY_END),
        KITTY_KP_INSERT => Some(keys::KEY_INSERT),
        KITTY_KP_DELETE => Some(keys::KEY_DELETE),
        8 | 127 => Some(keys::KEY_BACKSPACE),
        9 => Some(keys::KEY_TAB),
        13 => Some(keys::KEY_ENTER),
        27 => Some(keys::KEY_ESC),
        32..=126 => i32::try_from(codepoint).ok(),
        _ => None,
    }
}

#[derive(Clone, Copy, Debug)]
struct CsiParams {
    base: u32,
    shifted: Option<u32>,
    modifier: u32,
    event_type: KeyEventType,
    extra_fields: bool,
}

/// Kitty and xterm modifier bits, after subtracting one from the parameter.
const CSI_MOD_ALT: u32 = 2;
const CSI_MOD_CTRL: u32 = 4;

impl CsiParams {
    /// The key was pressed while Ctrl or Alt was held.
    const fn is_chord(&self) -> bool {
        (self.modifier.saturating_sub(1) & (CSI_MOD_ALT | CSI_MOD_CTRL)) != 0
    }
}

/// Parses CSI parameter bytes of the form `base[:shifted][;mod[:event_type]][;text]`.
fn parse_csi_params(params: &[u8]) -> Option<CsiParams> {
    if params.is_empty() {
        return Some(CsiParams {
            base: 0,
            shifted: None,
            modifier: 1,
            event_type: KeyEventType::Press,
            extra_fields: false,
        });
    }
    let mut parts = params.split(|&b| b == b';');
    let first = parts.next().unwrap_or(&[]);
    let mut first_subs = first.split(|&b| b == b':');
    let base_bytes = first_subs.next().unwrap_or(&[]);
    let base = if base_bytes.is_empty() {
        0
    } else {
        parse_ascii_u32(base_bytes)?
    };
    let shifted = match first_subs.next() {
        Some(bytes) if !bytes.is_empty() => Some(parse_ascii_u32(bytes)?),
        _ => None,
    };
    let second = parts.next();
    let extra_fields = parts.next().is_some();
    let modifier = match second.and_then(|s| s.split(|&b| b == b':').next()) {
        Some(bytes) if !bytes.is_empty() => parse_ascii_u32(bytes)?,
        _ => 1,
    };
    let event_type = match second.and_then(|s| s.split(|&b| b == b':').nth(1)) {
        Some(bytes) if !bytes.is_empty() => match parse_ascii_u32(bytes)? {
            2 => KeyEventType::Repeat,
            3 => KeyEventType::Release,
            _ => KeyEventType::Press,
        },
        _ => KeyEventType::Press,
    };
    Some(CsiParams {
        base,
        shifted,
        modifier,
        event_type,
        extra_fields,
    })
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

/// One Win32 console `KEY_EVENT_RECORD`, as the keyboard decoder needs it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Win32KeyRecord {
    /// `wVirtualKeyCode`.
    pub virtual_key: u16,
    /// `wVirtualScanCode`; `0` when the event names no physical key.
    pub scan_code: u16,
    /// `uChar.UnicodeChar`.
    pub unicode_char: u16,
    /// `bKeyDown`.
    pub key_down: bool,
    /// `dwControlKeyState`.
    pub control_key_state: u32,
}

/// `dwControlKeyState` flags of the Win32 console API.
pub const WIN32_RIGHT_ALT_PRESSED: u32 = 0x0001;
pub const WIN32_LEFT_ALT_PRESSED: u32 = 0x0002;
pub const WIN32_RIGHT_CTRL_PRESSED: u32 = 0x0004;
pub const WIN32_LEFT_CTRL_PRESSED: u32 = 0x0008;
pub const WIN32_ENHANCED_KEY: u32 = 0x0100;
const WIN32_ALT_PRESSED: u32 = WIN32_RIGHT_ALT_PRESSED | WIN32_LEFT_ALT_PRESSED;
const WIN32_CTRL_PRESSED: u32 = WIN32_RIGHT_CTRL_PRESSED | WIN32_LEFT_CTRL_PRESSED;

// Win32 virtual keys of the modifiers, generic and sided.
const VK_SHIFT: u16 = 0x10;
const VK_CONTROL: u16 = 0x11;
const VK_MENU: u16 = 0x12;
const VK_LSHIFT: u16 = 0xA0;
const VK_RSHIFT: u16 = 0xA1;
const VK_LCONTROL: u16 = 0xA2;
const VK_RCONTROL: u16 = 0xA3;
const VK_LMENU: u16 = 0xA4;
const VK_RMENU: u16 = 0xA5;
/// Set-1 scan code of the right Shift key (left Shift is `0x2A`).
const SCAN_RIGHT_SHIFT: u16 = 0x36;
/// Physical identities without a scan code live above every scan code.
const WIN32_PHYSICAL_ENHANCED: u32 = 1 << 16;
const WIN32_PHYSICAL_VIRTUAL_KEY: u32 = 1 << 24;

/// Win32 virtual keys of the modifier keys.
const WIN32_MODIFIERS: [(u16, DecodedKey); 9] = [
    (VK_SHIFT, GEN_SHIFT),
    (VK_LSHIFT, LSHIFT),
    (VK_RSHIFT, RSHIFT),
    (VK_CONTROL, GEN_CTRL),
    (VK_LCONTROL, LCTRL),
    (VK_RCONTROL, RCTRL),
    (VK_MENU, GEN_ALT),
    (VK_LMENU, LALT),
    (VK_RMENU, RALT),
];

/// Win32 virtual keys that name a portable key whatever character they carry.
const WIN32_NAMED_KEYS: [(u16, i32); 27] = [
    (0x08, keys::KEY_BACKSPACE),
    (0x09, keys::KEY_TAB),
    (0x0D, keys::KEY_ENTER),
    (0x1B, keys::KEY_ESC),
    (0x20, keys::KEY_SPACE),
    (0x21, keys::KEY_PAGE_UP),
    (0x22, keys::KEY_PAGE_DOWN),
    (0x23, keys::KEY_END),
    (0x24, keys::KEY_HOME),
    (0x25, keys::KEY_LEFT),
    (0x26, keys::KEY_UP),
    (0x27, keys::KEY_RIGHT),
    (0x28, keys::KEY_DOWN),
    (0x2D, keys::KEY_INSERT),
    (0x2E, keys::KEY_DELETE),
    (0x70, keys::KEY_F1),
    (0x71, keys::KEY_F2),
    (0x72, keys::KEY_F3),
    (0x73, keys::KEY_F4),
    (0x74, keys::KEY_F5),
    (0x75, keys::KEY_F6),
    (0x76, keys::KEY_F7),
    (0x77, keys::KEY_F8),
    (0x78, keys::KEY_F9),
    (0x79, keys::KEY_F10),
    (0x7A, keys::KEY_F11),
    (0x7B, keys::KEY_F12),
];

/// The value paired with `key` in a lookup table.
fn lookup<K: PartialEq + Copy, V: Copy>(table: &[(K, V)], key: K) -> Option<V> {
    table
        .iter()
        .find(|&&(entry, _)| entry == key)
        .map(|&(_, value)| value)
}

/// The sided virtual key of a generic modifier, from the scan code (Shift) or
/// the enhanced-key flag (Ctrl, Alt), when the record carries a scan code.
const fn sided_virtual_key(record: Win32KeyRecord) -> u16 {
    if record.scan_code == 0 {
        return record.virtual_key;
    }
    let enhanced = (record.control_key_state & WIN32_ENHANCED_KEY) != 0;
    match record.virtual_key {
        VK_SHIFT if record.scan_code == SCAN_RIGHT_SHIFT => VK_RSHIFT,
        VK_SHIFT => VK_LSHIFT,
        VK_CONTROL if enhanced => VK_RCONTROL,
        VK_CONTROL => VK_LCONTROL,
        VK_MENU if enhanced => VK_RMENU,
        VK_MENU => VK_LMENU,
        other => other,
    }
}

/// The physical key of a record: scan code plus enhanced flag, or the
/// virtual key when there is no scan code.
const fn win32_physical(record: Win32KeyRecord) -> PhysicalKey {
    if record.scan_code == 0 {
        return PhysicalKey::Win32(WIN32_PHYSICAL_VIRTUAL_KEY | record.virtual_key as u32);
    }
    let enhanced = if (record.control_key_state & WIN32_ENHANCED_KEY) != 0 {
        WIN32_PHYSICAL_ENHANCED
    } else {
        0
    };
    PhysicalKey::Win32(enhanced | record.scan_code as u32)
}

fn translate_win32_key(
    virtual_key: u16,
    unicode_char: u16,
    physical: PhysicalKey,
) -> Option<DecodedKey> {
    if let Some(decoded) = lookup(&WIN32_MODIFIERS, virtual_key) {
        return Some(decoded);
    }
    let code = lookup(&WIN32_NAMED_KEYS, virtual_key).or_else(|| {
        (0x20..=0x7E)
            .contains(&unicode_char)
            .then(|| i32::from(unicode_char))
    })?;
    Some(DecodedKey::Key {
        code,
        physical,
        chord: false,
    })
}

/// The Kitty support query: `CSI ? u` (current progressive enhancement flags)
/// followed by a primary device attributes request (`CSI c`). Every terminal
/// answers the second; only a terminal with the Kitty Keyboard Protocol answers
/// the first, and it does so before the second.
pub const KITTY_SUPPORT_QUERY: &[u8] = b"\x1b[?u\x1b[c";

/// Escape byte that opens a terminal answer.
const ESC: u8 = 0x1B;
/// Private-parameter marker of both answers (`CSI ?`).
const PRIVATE_MARKER: u8 = b'?';
/// Final byte of the Kitty flags answer (`CSI ? flags u`).
const KITTY_FLAGS_FINAL: u8 = b'u';
/// Final byte of the primary device attributes answer (`CSI ? attrs c`).
const DEVICE_ATTRIBUTES_FINAL: u8 = b'c';

/// What the bytes read so far say about the answer to [`KITTY_SUPPORT_QUERY`].
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum KittyProbe {
    /// The device attributes answer has not arrived yet.
    Pending,
    /// The device attributes answer arrived. `supported` is whether a Kitty
    /// flags answer came before it; `other` holds, in order, every byte read
    /// that belongs to neither answer (keys the user typed meanwhile).
    Answered { supported: bool, other: Vec<u8> },
}

/// Length of a complete `CSI ? digits/; final` answer at the start of `bytes`,
/// with its final byte; `Ok(None)` when `bytes` is not such an answer and
/// `Err(())` when it is a prefix of one that has not fully arrived.
fn private_answer(bytes: &[u8]) -> Result<Option<(usize, u8)>, ()> {
    let opener = [ESC, CSI_INTRODUCER, PRIVATE_MARKER];
    let shared = bytes.len().min(opener.len());
    if bytes.get(..shared) != opener.get(..shared) {
        return Ok(None);
    }
    if shared < opener.len() {
        return Err(());
    }
    for (offset, &byte) in bytes.iter().enumerate().skip(opener.len()) {
        if byte.is_ascii_digit() || byte == b';' {
            continue;
        }
        return Ok(Some((offset + 1, byte)));
    }
    Err(())
}

/// Scans the bytes read from the terminal since [`KITTY_SUPPORT_QUERY`] was written.
#[must_use]
pub fn scan_kitty_probe(bytes: &[u8]) -> KittyProbe {
    let mut supported = false;
    let mut other = Vec::new();
    let mut index = 0;
    while let Some(rest) = bytes.get(index..) {
        if rest.is_empty() {
            break;
        }
        match private_answer(rest) {
            Err(()) => return KittyProbe::Pending,
            Ok(Some((len, DEVICE_ATTRIBUTES_FINAL))) => {
                other.extend_from_slice(rest.get(len..).unwrap_or_default());
                return KittyProbe::Answered { supported, other };
            }
            Ok(Some((len, KITTY_FLAGS_FINAL))) => {
                supported = true;
                index += len;
            }
            Ok(Some((len, _))) => {
                other.extend_from_slice(rest.get(..len).unwrap_or_default());
                index += len;
            }
            Ok(None) => {
                other.extend_from_slice(rest.get(..1).unwrap_or_default());
                index += 1;
            }
        }
    }
    KittyProbe::Pending
}

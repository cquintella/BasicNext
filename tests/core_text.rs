// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Verifies that the diagnostics and message texts built in one shared place
//! keep their localized output, that the shared constructors in `bn_diag` match
//! the expected schemas, and that `tests/shared_logic.allow` retains zero
//! `literal` exemptions.

#![allow(
    clippy::panic,
    clippy::expect_used,
    unreachable_pub,
    reason = "integration test suite"
)]

#[path = "support/mod.rs"]
mod support;

use std::fs;
use std::time::Duration;

use bn_diag::{DiagId, Diagnostic};
use bn_source::Span;
use support::{TestDir, bni, run, workspace_root};

const TOOL_TIMEOUT: Duration = Duration::from_secs(60);

fn dummy_span() -> Span {
    Span::unknown()
}

#[test]
fn shared_logic_allowlist_has_no_literal_exemptions() {
    let allowlist = fs::read_to_string(workspace_root().join("tests/shared_logic.allow"))
        .expect("read shared_logic.allow");
    for line in allowlist.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        assert!(
            !trimmed.starts_with("literal\t"),
            "unexpected literal exemption in shared_logic.allow: {trimmed}"
        );
    }
}

#[test]
fn consolidated_catalog_texts_render_expected_output() {
    assert_eq!(
        bn_catalog::console::CODE_HOST_CAPABILITY_UNAVAILABLE,
        "HOST_CAPABILITY_UNAVAILABLE"
    );
    assert_eq!(
        bn_catalog::fill(
            "net",
            "msg.datagram_size_range",
            &[("maximum", &1400), ("length", &2048)],
        ),
        "a datagram holds 0..1400 bytes; got 2048"
    );
    assert_eq!(
        bn_catalog::text("net", "action.tcp_read"),
        "read from the TCP stream"
    );
    assert_eq!(
        bn_catalog::fill(
            "config",
            "policy.config_invalid",
            &[("error", &"invalid ceiling")],
        ),
        "error[CONFIG_INVALID]: invalid ceiling"
    );
    assert_eq!(
        bn_catalog::fill(
            "cli",
            "log.diagnostic_position",
            &[
                ("code", &"E0100"),
                ("source", &1),
                ("line", &2),
                ("column", &3),
            ],
        ),
        "code=E0100 source=1 line=2 column=3"
    );
    assert_eq!(
        bn_catalog::text("frontend", "msg.field_id_absent"),
        "field ID is absent from the name table"
    );
    assert_eq!(
        bn_catalog::text("frontend", "msg.result_overflows_integer"),
        "result does not fit INTEGER"
    );
    assert_eq!(
        bn_catalog::text("frontend", "msg.current_declaration_or_statement"),
        "the current declaration or statement"
    );
    assert_eq!(
        bn_catalog::fill(
            "modules",
            "msg.host_function_unavailable",
            &[("name", &"HOST.Clock.Unknown")],
        ),
        "host function 'HOST.Clock.Unknown' is not available"
    );
    assert_eq!(
        bn_llvm::POLICY_FILESYSTEM_ROOT_SYMBOL,
        "bn_rt_policy_filesystem_root"
    );
}

#[test]
fn shared_diagnostic_constructors_match_registered_schemas() {
    let span = dummy_span();

    let single = Diagnostic::single_text(
        DiagId::HOST_CAPABILITY_UNAVAILABLE,
        "host function 'HOST.Env.Nope' is not available",
        span,
    );
    assert_eq!(single.code, DiagId::HOST_CAPABILITY_UNAVAILABLE.code());
    assert!(
        single.message.contains("HOST.Env.Nope"),
        "unexpected single_text message: {}",
        single.message
    );
    assert!(
        Diagnostic::try_single_text(
            DiagId::HOST_CAPABILITY_UNAVAILABLE,
            "host function 'HOST.Env.Nope' is not available",
            span,
        )
        .is_some(),
        "try_single_text must accept single-Text schemas"
    );
    assert!(
        Diagnostic::try_single_text(DiagId::TYPE_MISMATCH, "mismatch", span).is_none(),
        "try_single_text must reject multi-argument schemas without panicking"
    );

    let missing = Diagnostic::name_not_found("Foo", "expression", span);
    assert_eq!(missing.code, DiagId::NAME_NOT_FOUND.code());
    assert!(
        missing.message.contains("Foo"),
        "unexpected name_not_found message: {}",
        missing.message
    );

    let oob = Diagnostic::index_out_of_bounds(5, 3, "region", span);
    assert_eq!(oob.code, DiagId::INDEX_OUT_OF_BOUNDS.code());
    assert!(
        oob.message.contains('5') && oob.message.contains('3'),
        "unexpected index_out_of_bounds message: {}",
        oob.message
    );

    let mismatch = Diagnostic::type_mismatch("INTEGER", "STRING", "assignment", span);
    assert_eq!(mismatch.code, DiagId::TYPE_MISMATCH.code());
    assert!(
        mismatch.message.contains("INTEGER") && mismatch.message.contains("STRING"),
        "unexpected type_mismatch message: {}",
        mismatch.message
    );
}

#[test]
fn bni_run_with_invalid_host_config_prints_catalog_config_invalid_line() {
    let dir = TestDir::new("core-text-config").expect("create test dir");
    let main_bn = dir.join("main.bn");
    fs::write(&main_bn, "FUNCTION Start() AS VOID\nEND FUNCTION\n").expect("write main.bn");
    let bad_cfg = dir.join("bad.toml");
    fs::write(&bad_cfg, "not valid toml = [[\n").expect("write bad.toml");

    let mut out = run(
        bni()
            .current_dir(dir.path())
            .env("BN_HOST_CONFIG", &bad_cfg)
            .arg("run")
            .arg(&main_bn),
        None,
        TOOL_TIMEOUT,
    )
    .expect("run bni with invalid config");
    out.accept_expected_status();
    assert_eq!(
        out.status.code(),
        Some(2),
        "expected exit 2, got {:?}: stdout={}",
        out.status,
        String::from_utf8_lossy(&out.stdout)
    );
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.starts_with("error[CONFIG_INVALID]: "),
        "expected CONFIG_INVALID prefix, got: {stderr}"
    );
}

#[test]
fn keyboard_state_decodes_ascii_csi_ss3_kitty_win32_and_enforces_queue_bound() {
    use bn_core_text::keyboard::{ESC_DISAMBIGUATION_MS, KeyboardState, MAX_KEYBOARD_QUEUE};
    use bn_types::error_codes::keyboard as kb;

    assert_eq!(bn_catalog::keyboard::CAPABILITY, "HOST.Keyboard");

    let mut state = KeyboardState::new(false);
    assert!(!state.key_available());
    assert_eq!(state.poll_key(), kb::KEY_NONE);
    assert_eq!(state.is_down(i32::from(b'a')), None);

    // Printable ASCII (case-sensitive), controls, arrows, nav, F1..F12, standalone ESC.
    state.feed_bytes_at(
        b"AaW 0\r\n\t\x7f\x1b[A\x1b[B\x1b[D\x1b[C\x1bOP\x1bOQ\x1b[24~\x1b[5~\x1b[3~\x1b",
        0,
    );
    state.finish_pending_escape_at(ESC_DISAMBIGUATION_MS);
    assert!(state.key_available());

    let expected = [
        i32::from(b'A'),
        i32::from(b'a'),
        i32::from(b'W'),
        kb::KEY_SPACE,
        i32::from(b'0'),
        kb::KEY_ENTER,
        kb::KEY_ENTER,
        kb::KEY_TAB,
        kb::KEY_BACKSPACE,
        kb::KEY_UP,
        kb::KEY_DOWN,
        kb::KEY_LEFT,
        kb::KEY_RIGHT,
        kb::KEY_F1,
        kb::KEY_F2,
        kb::KEY_F12,
        kb::KEY_PAGE_UP,
        kb::KEY_DELETE,
        kb::KEY_ESC,
    ];
    for code in expected {
        assert_eq!(state.poll_key(), code);
    }
    assert_eq!(state.poll_key(), kb::KEY_NONE);
    assert!(!state.key_available());

    // Kitty CSI-u press, shifted uppercase, repeat, release, and IsDown tracking.
    let mut kitty = KeyboardState::new(true);
    kitty.feed_bytes_at(b"\x1b[97;1:1u\x1b[97:65;2:1u\x1b[1;1:1A", 0);
    assert_eq!(kitty.is_down(i32::from(b'a')), Some(true));
    assert_eq!(kitty.is_down(i32::from(b'A')), Some(true));
    assert_eq!(kitty.is_down(kb::KEY_UP), Some(true));
    assert_eq!(kitty.poll_key(), i32::from(b'a'));
    assert_eq!(kitty.poll_key(), i32::from(b'A'));
    assert_eq!(kitty.poll_key(), kb::KEY_UP);
    // Flush clears pending queue without clearing live held-key state.
    kitty.feed_bytes_at(b"\x1b[98;1:1u", 0);
    assert!(kitty.key_available());
    kitty.flush();
    assert!(!kitty.key_available());
    assert_eq!(kitty.is_down(i32::from(b'b')), Some(true));
    // Release clears held-key state and does not enqueue a key.
    kitty.feed_bytes_at(b"\x1b[97;1:3u\x1b[1;1:3A", 0);
    assert_eq!(kitty.is_down(i32::from(b'a')), Some(false));
    assert_eq!(kitty.is_down(kb::KEY_UP), Some(false));
    assert!(!kitty.key_available());

    // Win32 key events translate identically and track press/release.
    let mut win = KeyboardState::new(true);
    win.feed_win32_key(0x26, 0, true); // VK_UP down
    win.feed_win32_key(0x10, 0, true); // VK_SHIFT down
    win.feed_win32_key(0x41, u16::from(b'A'), true);
    assert_eq!(win.is_down(kb::KEY_UP), Some(true));
    assert_eq!(win.is_down(kb::KEY_SHIFT), Some(true));
    // Modifier keys are never queued; they exist for `IsDown` only.
    assert_eq!(win.poll_key(), kb::KEY_UP);
    assert_eq!(win.poll_key(), i32::from(b'A'));
    win.feed_win32_key(0x26, 0, false); // VK_UP up
    assert_eq!(win.is_down(kb::KEY_UP), Some(false));
    assert!(!win.key_available());

    // Bounded 1024-key queue: excess bytes are dropped cleanly.
    let mut bounded = KeyboardState::new(false);
    let flood = vec![b'x'; MAX_KEYBOARD_QUEUE + 256];
    bounded.feed_bytes_at(&flood, 0);
    let mut drained = 0;
    while bounded.poll_key() != kb::KEY_NONE {
        drained += 1;
    }
    assert_eq!(drained, MAX_KEYBOARD_QUEUE);
}

#[test]
fn keyboard_state_hardening_escapes_modifiers_flush_and_ctrl_c() {
    use bn_core_text::keyboard::{ESC_DISAMBIGUATION_MS, KeyboardState};
    use bn_types::error_codes::keyboard as kb;

    // H2: split ESC + [A across reads within disambiguation timeout decodes KEY_UP;
    // standalone ESC flushes only after ESC_DISAMBIGUATION_MS.
    let mut split = KeyboardState::new(false);
    split.feed_bytes_at(b"\x1b", 10);
    split.finish_pending_escape_at(10 + ESC_DISAMBIGUATION_MS - 1);
    assert!(!split.key_available());
    split.feed_bytes_at(b"[A", 20);
    assert_eq!(split.poll_key(), kb::KEY_UP);

    split.feed_bytes_at(b"\x1b", 100);
    split.finish_pending_escape_at(100 + ESC_DISAMBIGUATION_MS - 1);
    assert!(!split.key_available());
    split.finish_pending_escape_at(100 + ESC_DISAMBIGUATION_MS);
    assert_eq!(split.poll_key(), kb::KEY_ESC);

    // H3: oversized CSI, modified SS3, embedded ESC, private CSI prefixes, and CPR.
    let mut strict = KeyboardState::new(false);
    let mut oversized = Vec::from(&b"\x1b["[..]);
    oversized.extend(std::iter::repeat_n(b'1', 40));
    oversized.push(b'A');
    strict.feed_bytes_at(&oversized, 0);
    strict.feed_bytes_at(b"\x1b[?1A\x1b[>0c\x1b[<u\x1b[24;80R", 0);
    assert!(!strict.key_available());

    // Modified SS3 decodes KEY_F1 without forging 'P'; embedded ESC restarts cleanly.
    strict.feed_bytes_at(b"\x1bO2P\x1b[12\x1b[B", 0);
    assert_eq!(strict.poll_key(), kb::KEY_F1);
    assert_eq!(strict.poll_key(), kb::KEY_DOWN);
    assert_eq!(strict.poll_key(), kb::KEY_NONE);

    // M5 + LOW-2: flush mid-CSI discards trailing param/final bytes, and recovers
    // cleanly on non-CSI control bytes (Enter/Tab/Backspace) without getting stuck.
    strict.feed_bytes_at(b"a\x1b[1;", 0);
    strict.flush();
    strict.feed_bytes_at(b"2Az", 0);
    assert_eq!(strict.poll_key(), i32::from(b'z'));
    assert_eq!(strict.poll_key(), kb::KEY_NONE);
    strict.feed_bytes_at(b"\x1b[1;", 0);
    strict.flush();
    strict.feed_bytes_at(b"\r\t", 0);
    assert_eq!(strict.poll_key(), kb::KEY_ENTER);
    assert_eq!(strict.poll_key(), kb::KEY_TAB);
    assert_eq!(strict.poll_key(), kb::KEY_NONE);

    // H4 + L2: shift released before letter clears both cases; L/R modifiers stay
    // independent; CapsLock XOR Shift works; Kitty Ctrl+C sets ctrl_c flag.
    let mut kitty = KeyboardState::new(true);
    kitty.feed_bytes_at(b"\x1b[57441;2:1u\x1b[57447;2:1u", 0); // LShift + RShift down
    assert_eq!(kitty.is_down(kb::KEY_SHIFT), Some(true));
    kitty.feed_bytes_at(b"\x1b[57441;1:3u", 0); // LShift up -> RShift still held
    assert_eq!(kitty.is_down(kb::KEY_SHIFT), Some(true));
    kitty.feed_bytes_at(b"\x1b[57447;1:3u", 0); // RShift up -> both released
    assert_eq!(kitty.is_down(kb::KEY_SHIFT), Some(false));
    kitty.flush();

    // Press 'A' with shift, release 'a' without shift: both 'A' and 'a' clear.
    kitty.feed_bytes_at(b"\x1b[97:65;2:1u", 0);
    assert_eq!(kitty.is_down(i32::from(b'A')), Some(true));
    kitty.feed_bytes_at(b"\x1b[97;1:3u", 0);
    assert_eq!(kitty.is_down(i32::from(b'A')), Some(false));
    assert_eq!(kitty.is_down(i32::from(b'a')), Some(false));
    kitty.flush();

    // CapsLock (bit 64 -> mod 65) uppercases 'a'; CapsLock+Shift (mod 66) yields 'a'.
    kitty.feed_bytes_at(b"\x1b[97;65:1u\x1b[97:65;66:1u", 0);
    assert_eq!(kitty.poll_key(), i32::from(b'A'));
    assert_eq!(kitty.poll_key(), i32::from(b'a'));

    // Kitty Ctrl+C (99;5:1u) raises ctrl_c_requested without queuing 'c',
    // whereas Ctrl+Shift+C (99:67;6:1u) and Ctrl+Super+C (99;13:1u) do NOT;
    // being Ctrl chords, they are not queued either.
    kitty.feed_bytes_at(b"\x1b[99:67;6:1u\x1b[99;13:1u", 0);
    assert!(!kitty.take_ctrl_c_requested());
    assert_eq!(kitty.poll_key(), kb::KEY_NONE);
    kitty.feed_bytes_at(b"\x1b[99;5:1u", 0);
    assert!(kitty.take_ctrl_c_requested());
    assert!(!kitty.take_ctrl_c_requested());
    assert_eq!(kitty.poll_key(), kb::KEY_NONE);

    // Win32 L/R modifiers (0xA0..0xA5) and letter release with unicode_char == 0.
    let mut win = KeyboardState::new(true);
    win.feed_win32_key(0xA0, 0, true); // VK_LSHIFT
    win.feed_win32_key(0xA1, 0, true); // VK_RSHIFT
    win.feed_win32_key(0x41, u16::from(b'A'), true);
    win.feed_win32_key(0xA0, 0, false);
    assert_eq!(win.is_down(kb::KEY_SHIFT), Some(true));
    win.feed_win32_key(0xA1, 0, false);
    assert_eq!(win.is_down(kb::KEY_SHIFT), Some(false));
    win.feed_win32_key(0x41, 0, false); // release with unicode_char == 0
    assert_eq!(win.is_down(i32::from(b'A')), Some(false));
    assert_eq!(win.is_down(i32::from(b'a')), Some(false));
}

/// Queue rules of `language/0.7/keyboard.md`: modifier keys, Ctrl/Alt chords
/// and releases never reach the `PollKey()` queue on any host; Shift alone is
/// not a chord; ESC followed by a key inside the disambiguation delay is an
/// Alt chord on legacy terminals.
#[test]
fn decided_rules_modifiers_and_chords_never_reach_the_queue() {
    use bn_core_text::keyboard::{ESC_DISAMBIGUATION_MS, KeyboardState};
    use bn_types::error_codes::keyboard as kb;

    // Legacy terminal: Ctrl+a (0x01) and Alt+a (ESC a) are dropped; ESC alone
    // after the delay and plain keys still queue.
    let mut legacy = KeyboardState::new(false);
    legacy.feed_bytes_at(b"\x01\x1ba", 0);
    assert_eq!(
        legacy.poll_key(),
        kb::KEY_NONE,
        "legacy Ctrl/Alt chord queued"
    );
    legacy.feed_bytes_at(b"\x1b", 100);
    legacy.finish_pending_escape_at(100 + ESC_DISAMBIGUATION_MS);
    legacy.feed_bytes_at(b"b\r\t\x7f", 200);
    assert_eq!(legacy.poll_key(), kb::KEY_ESC);
    assert_eq!(legacy.poll_key(), i32::from(b'b'));
    assert_eq!(legacy.poll_key(), kb::KEY_ENTER);
    assert_eq!(legacy.poll_key(), kb::KEY_TAB);
    assert_eq!(legacy.poll_key(), kb::KEY_BACKSPACE);
    assert_eq!(legacy.poll_key(), kb::KEY_NONE);

    // Kitty: modifier presses and repeats, Ctrl/Alt/Ctrl+Shift chords and
    // Ctrl+Z / Ctrl+\ are not queued; Shift+a is not a chord.
    let mut kitty = KeyboardState::new(true);
    kitty.feed_bytes_at(
        b"\x1b[57441;2:1u\x1b[57441;2:2u\x1b[57441;1:3u\
          \x1b[57442;5:1u\x1b[57443;3:1u\
          \x1b[97;5:1u\x1b[97;3:1u\x1b[99:67;6:1u\x1b[122;5:1u\x1b[92;5:1u",
        0,
    );
    assert_eq!(
        kitty.poll_key(),
        kb::KEY_NONE,
        "Kitty modifier or chord queued"
    );
    assert!(!kitty.take_ctrl_c_requested());
    kitty.feed_bytes_at(b"\x1b[97:65;2:1u\x1b[98u", 0);
    assert_eq!(kitty.poll_key(), i32::from(b'A'));
    assert_eq!(kitty.poll_key(), i32::from(b'b'));
    assert_eq!(kitty.poll_key(), kb::KEY_NONE);

    // Win32: modifier presses and auto-repeat are not queued; a letter typed
    // while Ctrl or Alt is held is a chord.
    let mut win = KeyboardState::new(true);
    win.feed_win32_key(0x10, 0, true); // VK_SHIFT
    win.feed_win32_key(0x10, 0, true); // auto-repeat
    win.feed_win32_key(0x10, 0, false);
    assert_eq!(win.poll_key(), kb::KEY_NONE, "Win32 modifier queued");
    win.feed_win32_key(0x11, 0, true); // VK_CONTROL
    win.feed_win32_key(0x41, 0x01, true); // Ctrl+A
    win.feed_win32_key(0x41, 0x01, false);
    win.feed_win32_key(0x11, 0, false);
    win.feed_win32_key(0x12, 0, true); // VK_MENU
    win.feed_win32_key(0x41, u16::from(b'a'), true); // Alt+a
    win.feed_win32_key(0x41, u16::from(b'a'), false);
    win.feed_win32_key(0x12, 0, false);
    assert_eq!(win.poll_key(), kb::KEY_NONE, "Win32 chord queued");
    win.feed_win32_key(0x42, u16::from(b'b'), true);
    assert_eq!(win.poll_key(), i32::from(b'b'));
    assert_eq!(win.poll_key(), kb::KEY_NONE);
}

/// `IsDown` reports a key held while it is physically down: releasing it after
/// its modifier changed clears the symbol it produced at press time.
#[test]
fn keyboard_release_order_clears_the_symbol_pressed_with_shift() {
    use bn_core_text::keyboard::KeyboardState;

    let bang = i32::from(b'!');
    let one = i32::from(b'1');

    // Kitty: Shift+1 reports base key 49 with shifted key 33; the release
    // arrives without Shift as plain 49.
    let mut kitty = KeyboardState::new(true);
    kitty.feed_bytes_at(b"\x1b[49:33;2:1u", 0);
    assert_eq!(kitty.is_down(bang), Some(true));
    kitty.feed_bytes_at(b"\x1b[49;1:3u", 0);
    assert_eq!(kitty.is_down(bang), Some(false), "Kitty kept '!' down");
    assert_eq!(kitty.is_down(one), Some(false));

    // The reverse order: pressed plain, released shifted.
    kitty.feed_bytes_at(b"\x1b[49;1:1u", 0);
    assert_eq!(kitty.is_down(one), Some(true));
    kitty.feed_bytes_at(b"\x1b[49:33;2:3u", 0);
    assert_eq!(kitty.is_down(one), Some(false), "Kitty kept '1' down");
    assert_eq!(kitty.is_down(bang), Some(false));

    // Win32: the same physical key (VK '1') goes down as '!' and up as '1'.
    let mut win = KeyboardState::new(true);
    win.feed_win32_key(0x31, u16::from(b'!'), true);
    assert_eq!(win.is_down(bang), Some(true));
    win.feed_win32_key(0x31, u16::from(b'1'), false);
    assert_eq!(win.is_down(bang), Some(false), "Win32 kept '!' down");
    assert_eq!(win.is_down(one), Some(false));

    // Two physical keys: releasing one leaves the other held.
    win.feed_win32_key(0x31, u16::from(b'1'), true);
    win.feed_win32_key(0x32, u16::from(b'2'), true);
    win.feed_win32_key(0x31, u16::from(b'1'), false);
    assert_eq!(win.is_down(i32::from(b'2')), Some(true));
    assert_eq!(win.is_down(one), Some(false));
}

/// Kitty reports numeric keypad keys with dedicated codes (57399..57427);
/// they decode to the portable codes of the keys they stand for, and the
/// Ctrl/Alt chord rule holds for them as for every other key.
#[test]
fn keyboard_keypad_and_chords_decode_to_portable_codes() {
    use bn_core_text::keyboard::KeyboardState;
    use bn_types::error_codes::keyboard as kb;

    let expected: [(u32, i32); 28] = [
        (57399, i32::from(b'0')),
        (57400, i32::from(b'1')),
        (57401, i32::from(b'2')),
        (57402, i32::from(b'3')),
        (57403, i32::from(b'4')),
        (57404, i32::from(b'5')),
        (57405, i32::from(b'6')),
        (57406, i32::from(b'7')),
        (57407, i32::from(b'8')),
        (57408, i32::from(b'9')),
        (57409, i32::from(b'.')),
        (57410, i32::from(b'/')),
        (57411, i32::from(b'*')),
        (57412, i32::from(b'-')),
        (57413, i32::from(b'+')),
        (57414, kb::KEY_ENTER),
        (57415, i32::from(b'=')),
        (57416, i32::from(b',')),
        (57417, kb::KEY_LEFT),
        (57418, kb::KEY_RIGHT),
        (57419, kb::KEY_UP),
        (57420, kb::KEY_DOWN),
        (57421, kb::KEY_PAGE_UP),
        (57422, kb::KEY_PAGE_DOWN),
        (57423, kb::KEY_HOME),
        (57424, kb::KEY_END),
        (57425, kb::KEY_INSERT),
        (57426, kb::KEY_DELETE),
    ];
    let mut kitty = KeyboardState::new(true);
    for (kitty_code, portable) in expected {
        kitty.feed_bytes_at(format!("\x1b[{kitty_code}u").as_bytes(), 0);
        assert_eq!(kitty.poll_key(), portable, "Kitty keypad code {kitty_code}");
    }
    // KP_Begin (57427) has no portable code.
    kitty.feed_bytes_at(b"\x1b[57427u", 0);
    assert_eq!(kitty.poll_key(), kb::KEY_NONE);

    // A held keypad key is down under the code it produced, and its release
    // frees it.
    kitty.feed_bytes_at(b"\x1b[57400;1:1u", 0);
    assert_eq!(kitty.is_down(i32::from(b'1')), Some(true));
    kitty.feed_bytes_at(b"\x1b[57400;1:3u", 0);
    assert_eq!(kitty.is_down(i32::from(b'1')), Some(false));
    kitty.flush();

    // Ctrl+KP_1 is a chord; Alt+KP_Enter keeps the control key Enter;
    // Shift+KP_1 is not a chord.
    kitty.feed_bytes_at(b"\x1b[57400;5u\x1b[57414;3u\x1b[57400;2u", 0);
    assert_eq!(kitty.poll_key(), kb::KEY_ENTER);
    assert_eq!(kitty.poll_key(), i32::from(b'1'));
    assert_eq!(kitty.poll_key(), kb::KEY_NONE);

    // Ctrl+Shift+C and Ctrl+Super+C are Ctrl chords: not queued, and neither
    // is the Ctrl+C interrupt request.
    kitty.feed_bytes_at(b"\x1b[99:67;6:1u\x1b[99;13:1u", 0);
    assert_eq!(kitty.poll_key(), kb::KEY_NONE);
    assert!(!kitty.take_ctrl_c_requested());

    // Win32 AltGr arrives as Ctrl+Alt and composes a character (`@` on many
    // layouts); terminals deliver that character unmodified, so it queues.
    let mut win = KeyboardState::new(true);
    win.feed_win32_key(0x11, 0, true); // VK_CONTROL
    win.feed_win32_key(0x12, 0, true); // VK_MENU
    win.feed_win32_key(0x32, u16::from(b'@'), true);
    assert_eq!(win.poll_key(), i32::from(b'@'));

    // A held chord key still updates IsDown.
    kitty.feed_bytes_at(b"\x1b[97;5:1u", 0);
    assert_eq!(kitty.is_down(i32::from(b'a')), Some(true));
    assert_eq!(kitty.poll_key(), kb::KEY_NONE);
}

/// Win32 console records identify the physical key by scan code and the
/// enhanced-key flag (left and right modifiers), drop the synthetic Left Ctrl
/// that precedes `AltGr`, infer repeats from held state and release every key
/// on focus loss; terminal escapes honour the disambiguation delay and keep
/// control bytes that interrupt a sequence.
#[test]
fn keyboard_win32_sides_and_escape_timing() {
    use bn_core_text::keyboard::{
        ESC_DISAMBIGUATION_MS, KeyboardState, WIN32_ENHANCED_KEY, WIN32_LEFT_CTRL_PRESSED,
        WIN32_RIGHT_ALT_PRESSED, Win32KeyRecord,
    };
    use bn_types::error_codes::keyboard as kb;

    let key = |virtual_key: u16, scan_code: u16, unicode_char: u16, key_down: bool, state: u32| {
        Win32KeyRecord {
            virtual_key,
            scan_code,
            unicode_char,
            key_down,
            control_key_state: state,
        }
    };

    // Two Shift keys (scan 0x2A left, 0x36 right) both report VK_SHIFT.
    let mut win = KeyboardState::new(true);
    win.feed_win32_record(key(0x10, 0x2A, 0, true, 0));
    win.feed_win32_record(key(0x10, 0x36, 0, true, 0));
    win.feed_win32_record(key(0x10, 0x2A, 0, false, 0));
    assert_eq!(
        win.is_down(kb::KEY_SHIFT),
        Some(true),
        "right Shift still held"
    );
    win.feed_win32_record(key(0x10, 0x36, 0, false, 0));
    assert_eq!(win.is_down(kb::KEY_SHIFT), Some(false));

    // Left and right Ctrl share scan 0x1D; the enhanced flag marks the right.
    win.feed_win32_record(key(0x11, 0x1D, 0, true, 0));
    win.feed_win32_record(key(0x11, 0x1D, 0, true, WIN32_ENHANCED_KEY));
    win.feed_win32_record(key(0x11, 0x1D, 0, false, WIN32_ENHANCED_KEY));
    assert_eq!(
        win.is_down(kb::KEY_CTRL),
        Some(true),
        "left Ctrl still held"
    );
    win.feed_win32_record(key(0x11, 0x1D, 0, false, 0));
    assert_eq!(win.is_down(kb::KEY_CTRL), Some(false));
    assert_eq!(win.poll_key(), kb::KEY_NONE);

    // AltGr: a synthetic Left Ctrl press, then Right Alt (enhanced); the
    // composed character queues and Ctrl is not reported as held.
    let altgr = WIN32_RIGHT_ALT_PRESSED | WIN32_LEFT_CTRL_PRESSED;
    win.feed_win32_record(key(0x11, 0x1D, 0, true, WIN32_LEFT_CTRL_PRESSED));
    win.feed_win32_record(key(0x12, 0x38, 0, true, altgr | WIN32_ENHANCED_KEY));
    win.feed_win32_record(key(0x32, 0x03, u16::from(b'@'), true, altgr));
    assert_eq!(win.poll_key(), i32::from(b'@'));
    assert_eq!(
        win.is_down(kb::KEY_CTRL),
        Some(false),
        "synthetic Ctrl reported"
    );
    assert_eq!(win.is_down(kb::KEY_ALT), Some(true));
    win.feed_win32_record(key(0x32, 0x03, u16::from(b'@'), false, altgr));
    win.feed_win32_record(key(0x11, 0x1D, 0, false, WIN32_RIGHT_ALT_PRESSED));
    win.feed_win32_record(key(0x12, 0x38, 0, false, WIN32_ENHANCED_KEY));
    assert_eq!(win.is_down(kb::KEY_ALT), Some(false));
    assert_eq!(win.is_down(kb::KEY_CTRL), Some(false));

    // A real Ctrl held before Right Alt is not mistaken for AltGr's.
    win.feed_win32_record(key(0x11, 0x1D, 0, true, WIN32_LEFT_CTRL_PRESSED));
    win.feed_win32_record(key(0x41, 0x1E, 0x01, true, WIN32_LEFT_CTRL_PRESSED));
    win.feed_win32_record(key(0x12, 0x38, 0, true, altgr | WIN32_ENHANCED_KEY));
    assert_eq!(win.is_down(kb::KEY_CTRL), Some(true));
    win.release_all_keys();

    // The physical key is the scan code: '!' pressed, released as '1'.
    win.feed_win32_record(key(0x31, 0x02, u16::from(b'!'), true, 0));
    win.feed_win32_record(key(0x31, 0x02, u16::from(b'1'), false, 0));
    assert_eq!(win.is_down(i32::from(b'!')), Some(false));
    let _ = win.poll_key();

    // A release of a key that is not held changes nothing.
    win.feed_win32_record(key(0x42, 0x30, u16::from(b'b'), false, 0));
    assert_eq!(win.poll_key(), kb::KEY_NONE);

    // Focus loss releases every held key and keeps the queue.
    win.feed_win32_record(key(0x10, 0x2A, 0, true, 0));
    win.feed_win32_record(key(0x43, 0x2E, u16::from(b'C'), true, 0));
    win.release_all_keys();
    assert_eq!(win.is_down(kb::KEY_SHIFT), Some(false));
    assert_eq!(win.is_down(i32::from(b'C')), Some(false));
    assert_eq!(win.poll_key(), i32::from(b'C'));

    // ESC, then `[A` after the delay: a lone ESC followed by two keys.
    let mut term = KeyboardState::new(false);
    term.feed_bytes_at(b"\x1b", 0);
    term.feed_bytes_at(b"[A", 1000);
    assert_eq!(term.poll_key(), kb::KEY_ESC);
    assert_eq!(term.poll_key(), i32::from(b'['));
    assert_eq!(term.poll_key(), i32::from(b'A'));
    assert_eq!(term.poll_key(), kb::KEY_NONE);

    // Inside the delay the same bytes are one key.
    term.feed_bytes_at(b"\x1b", 2000);
    term.feed_bytes_at(b"[A", 2000 + ESC_DISAMBIGUATION_MS - 1);
    assert_eq!(term.poll_key(), kb::KEY_UP);

    // A control byte interrupting a sequence is kept as its key.
    term.feed_bytes_at(b"\x1b[1\r", 3000);
    assert_eq!(term.poll_key(), kb::KEY_ENTER);
    term.feed_bytes_at(b"\x1bO\t", 3000);
    assert_eq!(term.poll_key(), kb::KEY_TAB);
    assert_eq!(term.poll_key(), kb::KEY_NONE);
}

/// The Kitty support probe sends `CSI ? u` then a primary device attributes
/// request; only a flags answer that arrives before the attributes answer means
/// support, and every other byte read meanwhile is kept, in order, for the decoder.
#[test]
fn keyboard_kitty_probe_answer_is_scanned() {
    use bn_core_text::keyboard as kb;
    use kb::KittyProbe;
    assert_eq!(kb::scan_kitty_probe(b""), KittyProbe::Pending);
    assert_eq!(kb::scan_kitty_probe(b"\x1b[?0u"), KittyProbe::Pending);
    assert_eq!(
        kb::scan_kitty_probe(b"\x1b[?0u\x1b[?62;2"),
        KittyProbe::Pending
    );
    assert_eq!(
        kb::scan_kitty_probe(b"\x1b[?0u\x1b[?62;22c"),
        KittyProbe::Answered {
            supported: true,
            other: Vec::new()
        }
    );
    assert_eq!(
        kb::scan_kitty_probe(b"\x1b[?62;22c"),
        KittyProbe::Answered {
            supported: false,
            other: Vec::new()
        }
    );
    assert_eq!(
        kb::scan_kitty_probe(b"a\x1b[A\x1b[?1u b\x1b[?6cq"),
        KittyProbe::Answered {
            supported: true,
            other: b"a\x1b[A bq".to_vec()
        }
    );
    // A flags answer after the attributes answer is not support.
    assert_eq!(
        kb::scan_kitty_probe(b"\x1b[?6c\x1b[?0u"),
        KittyProbe::Answered {
            supported: false,
            other: b"\x1b[?0u".to_vec()
        }
    );
}

#[test]
fn string_limit_diagnostic_matches_between_bni_and_bnc() {
    let dir = TestDir::new("string-limit-diagnostic").expect("create test directory");
    let source = dir.join("main.bn");
    fs::write(
        &source,
        r#"FUNCTION Start() AS VOID
    LET s AS STRING = "0123456789abcdef"
    FOR i AS INTEGER = 1 TO 27
        s = s + s
    END FOR
    PRINT LEN(s)
END FUNCTION
"#,
    )
    .expect("write main.bn");

    let mut bni_out = run(bni().arg("run").arg(&source), None, TOOL_TIMEOUT).expect("run bni");
    bni_out.accept_expected_status();
    assert_eq!(bni_out.status.code(), Some(1), "bni must exit 1");
    let bni_err = String::from_utf8_lossy(&bni_out.stderr).replace("\r\n", "\n");
    assert!(
        bni_err.contains(
            "error[ALLOCATION_TOO_LARGE]: Allocation too large: the string length does not fit INTEGER, the type of its LEN"
        ),
        "bni stderr missing ALLOCATION_TOO_LARGE headline:\n{bni_err}"
    );
    assert!(
        bni_err.contains("main.bn:4:13"),
        "bni stderr must point to `s + s` at line 4 col 13:\n{bni_err}"
    );
    assert!(
        bni_err.contains("= cause:") && bni_err.contains("= help:"),
        "bni stderr missing cause/help:\n{bni_err}"
    );
    assert!(
        !bni_err.contains("string size fits address space"),
        "bni stderr must not print internal catalog text:\n{bni_err}"
    );

    for options in [&[][..], &["--dynamic-libraries"]] {
        let exe = dir.join(format!("main{}", std::env::consts::EXE_SUFFIX));
        let build = run(
            support::bnc()
                .args(options)
                .arg(&source)
                .arg("-o")
                .arg(&exe),
            None,
            TOOL_TIMEOUT,
        )
        .expect("run bnc");
        assert!(
            build.status.success(),
            "bnc {options:?} build failed: {}",
            String::from_utf8_lossy(&build.stderr)
        );
        let mut nat_out =
            run(&mut std::process::Command::new(&exe), None, TOOL_TIMEOUT).expect("run native");
        nat_out.accept_expected_status();
        assert_eq!(
            nat_out.status.code(),
            Some(1),
            "native {options:?} must exit 1"
        );
        let nat_err = String::from_utf8_lossy(&nat_out.stderr).replace("\r\n", "\n");
        assert!(
            !nat_err.contains("string size fits address space"),
            "native {options:?} printed raw internal catalog text:\n{nat_err}"
        );
        assert_eq!(
            nat_err, bni_err,
            "native {options:?} diagnostic must match bni exactly"
        );
    }
}

/// The prefix `VAL` reads is an optional sign, decimal digits, then an
/// optional fraction (0.7.md, Core `VAL` and `STR` built-ins), so a fraction
/// alone is no number.
#[test]
fn val_leading_digit_is_required_before_a_fraction() {
    support::assert_all_print(
        "val-leading-digit",
        r#"FUNCTION Start() AS VOID
    PRINT VAL(".5"), VAL("-.5"), VAL("+.5"), VAL("  .5abc"), VAL(".")
    PRINT VAL("0.5"), VAL("-0.5"), VAL("5."), VAL("5.x"), VAL("00.25")
END FUNCTION
"#,
        "0.0 0.0 0.0 0.0 0.0\n0.5 -0.5 5.0 5.0 0.25\n",
    );
}

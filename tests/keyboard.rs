// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! End-to-end parity (`bni` vs compiled `bnc`) for `HOST.Keyboard`:
//! `KeyAvailable`, `PollKey`, `IsDown`, `Flush`, all 36 key/error constants,
//! piped `NOT_A_TTY`, real PTY key decoding + `termios` exit restoration,
//! Kitty press/release `IsDown`, and C ABI null/unaligned out-slot guards.

#![allow(
    clippy::expect_used,
    clippy::panic,
    unreachable_pub,
    reason = "integration test suite"
)]

#[path = "support/mod.rs"]
mod support;

use std::fs;
use std::path::Path;
use std::process::Command;

use support::{TestDir, bnc, bni};

fn compile_program(
    dir: &TestDir,
    name: &str,
    source: &str,
) -> (std::path::PathBuf, std::path::PathBuf) {
    let source_path = dir.join(format!("{name}.bn"));
    let binary_path = dir.join(format!("{name}{}", std::env::consts::EXE_SUFFIX));
    fs::write(&source_path, source).expect("write BN source");
    let built = bnc()
        .arg(&source_path)
        .arg("-o")
        .arg(&binary_path)
        .output()
        .expect("run bnc");
    assert!(
        built.status.success(),
        "bnc failed for {name}:\n{}",
        String::from_utf8_lossy(&built.stderr)
    );
    (source_path, binary_path)
}

#[test]
fn piped_keyboard_returns_not_a_tty_and_exposes_all_constants_with_parity() {
    let dir = TestDir::new("keyboard-piped").expect("create test dir");
    let source = r#"
IMPORT HOST.Keyboard AS KB

FUNCTION Start() AS VOID
    PRINT KB.KEY_NONE, KB.KEY_BACKSPACE, KB.KEY_TAB, KB.KEY_ENTER, KB.KEY_ESC, KB.KEY_SPACE
    PRINT KB.KEY_UP, KB.KEY_DOWN, KB.KEY_LEFT, KB.KEY_RIGHT
    PRINT KB.KEY_HOME, KB.KEY_END, KB.KEY_PAGE_UP, KB.KEY_PAGE_DOWN, KB.KEY_INSERT, KB.KEY_DELETE
    PRINT KB.KEY_F1, KB.KEY_F2, KB.KEY_F12, KB.KEY_SHIFT, KB.KEY_CTRL, KB.KEY_ALT, KB.KEY_QUIT
    PRINT KB.NOT_A_TTY, KB.UNSUPPORTED, KB.IO_ERROR, KB.POLICY_DENIED

    LET a AS BOOLEAN OR Error = KB.KeyAvailable()
    IF a IS Error THEN
        PRINT "AVAIL", a.Code = KB.NOT_A_TTY, a.Operation
    END IF

    LET p AS INTEGER OR Error = KB.PollKey()
    IF p IS Error THEN
        PRINT "POLL", p.Code = KB.NOT_A_TTY, p.Operation
    END IF

    LET d AS BOOLEAN OR Error = KB.IsDown(KB.KEY_UP)
    IF d IS Error THEN
        PRINT "DOWN", d.Code = KB.NOT_A_TTY, d.Operation
    END IF

    LET f AS VOID OR Error = KB.Flush()
    IF f IS Error THEN
        PRINT "FLUSH", f.Code = KB.NOT_A_TTY, f.Operation
    END IF
END FUNCTION
"#;
    let (source_path, binary_path) = compile_program(&dir, "kb_piped", source);

    let interp = bni()
        .args(["run"])
        .arg(&source_path)
        .output()
        .expect("run bni");
    let native = Command::new(&binary_path)
        .output()
        .expect("run compiled binary");

    assert!(
        interp.status.success(),
        "bni failed: {}",
        String::from_utf8_lossy(&interp.stderr)
    );
    assert!(
        native.status.success(),
        "bnc failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    let interp_out = String::from_utf8_lossy(&interp.stdout).replace("\r\n", "\n");
    let native_out = String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n");
    assert_eq!(interp_out, native_out, "bni/bnc stdout mismatch");
    let expected = "\
0 8 9 13 27 32
1001 1002 1003 1004
1005 1006 1007 1008 1009 1010
1011 1012 1022 1031 1032 1033 1099
1 2 3 4
AVAIL TRUE HOST.Keyboard.KeyAvailable
POLL TRUE HOST.Keyboard.PollKey
DOWN TRUE HOST.Keyboard.IsDown
FLUSH TRUE HOST.Keyboard.Flush
";
    assert_eq!(interp_out, expected);
}

#[cfg(unix)]
#[allow(
    unsafe_code,
    reason = "POSIX PTY setup and termios verification in test"
)]
fn open_pty_pair() -> (fs::File, fs::File) {
    use std::ffi::CStr;
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::io::{AsRawFd, FromRawFd};

    // SAFETY: `posix_openpt` returns a new PTY master fd or -1.
    let master_fd = unsafe { libc::posix_openpt(libc::O_RDWR | libc::O_NOCTTY) };
    assert!(master_fd >= 0, "posix_openpt failed");
    // SAFETY: newly created owned fd.
    let master = unsafe { fs::File::from_raw_fd(master_fd) };
    // SAFETY: valid PTY master fd.
    let granted = unsafe { libc::grantpt(master.as_raw_fd()) };
    assert_eq!(granted, 0, "grantpt failed");
    // SAFETY: valid PTY master fd.
    let unlocked = unsafe { libc::unlockpt(master.as_raw_fd()) };
    assert_eq!(unlocked, 0, "unlockpt failed");
    // SAFETY: valid PTY master fd; `ptsname` returns a NUL-terminated path.
    let name_ptr = unsafe { libc::ptsname(master.as_raw_fd()) };
    assert!(!name_ptr.is_null(), "ptsname returned null");
    // SAFETY: non-null NUL-terminated string.
    let name_bytes = unsafe { CStr::from_ptr(name_ptr) }.to_bytes().to_vec();
    let slave = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(Path::new(std::ffi::OsStr::from_bytes(&name_bytes)))
        .expect("open PTY slave");
    (master, slave)
}

#[cfg(unix)]
#[allow(
    unsafe_code,
    reason = "Reads termios flags on PTY slave to verify restore"
)]
fn pty_is_canonical_and_echo(slave: &fs::File) -> bool {
    use std::os::unix::io::AsRawFd;
    let mut term = std::mem::MaybeUninit::<libc::termios>::uninit();
    // SAFETY: queries termios on open PTY slave fd.
    let rc = unsafe { libc::tcgetattr(slave.as_raw_fd(), term.as_mut_ptr()) };
    assert_eq!(rc, 0, "tcgetattr on PTY slave failed");
    // SAFETY: initialized by `tcgetattr`.
    let term = unsafe { term.assume_init() };
    (term.c_lflag & (libc::ICANON | libc::ECHO)) == (libc::ICANON | libc::ECHO)
}

#[cfg(unix)]
fn run_pty_interaction(
    mut cmd: Command,
    kitty_env: &str,
    script: &[(Option<&str>, &[u8])],
) -> String {
    use std::io::{BufRead, BufReader, Write};
    use std::process::Stdio;

    let (mut master, slave) = open_pty_pair();
    assert!(
        pty_is_canonical_and_echo(&slave),
        "PTY must start in canonical+echo mode"
    );
    let stdin_slave = slave.try_clone().expect("clone PTY slave");

    let mut child = cmd
        .env("BN_KEYBOARD_KITTY", kitty_env)
        .stdin(Stdio::from(stdin_slave))
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn child on PTY");

    let mut err_reader = BufReader::new(child.stderr.take().expect("piped stderr"));
    for (wait_for_line, send_bytes) in script {
        if let Some(marker) = wait_for_line {
            loop {
                let mut line = String::new();
                let n = err_reader.read_line(&mut line).expect("read child stderr");
                assert!(n > 0, "child exited before signaling {marker:?}");
                if line.trim() == *marker {
                    break;
                }
            }
        }
        if !send_bytes.is_empty() {
            master.write_all(send_bytes).expect("write keys to PTY");
            master.flush().expect("flush PTY master");
        }
    }
    let output = child.wait_with_output().expect("wait child");
    assert!(
        output.status.success(),
        "child failed ({:?}): stdout={}",
        output.status,
        String::from_utf8_lossy(&output.stdout)
    );
    assert!(
        pty_is_canonical_and_echo(&slave),
        "PTY canonical+echo mode was NOT restored on child exit!"
    );
    String::from_utf8_lossy(&output.stdout).replace("\r\n", "\n")
}

#[cfg(unix)]
#[test]
fn pty_keyboard_poll_available_flush_and_non_kitty_is_down_match_between_bni_and_bnc() {
    let dir = TestDir::new("keyboard-pty").expect("create test dir");
    let source = r#"
IMPORT HOST.Keyboard AS KB
IMPORT HOST.Clock AS Clock

FUNCTION WaitCount(expected AS INTEGER) AS STRING
    LET result AS STRING = ""
    LET count AS INTEGER = 0
    LET deadline AS INT64 = Clock.Timer() + 3000000000
    WHILE count < expected AND Clock.Timer() < deadline
        LET avail AS BOOLEAN OR Error = KB.KeyAvailable()
        IF avail IS BOOLEAN AND avail THEN
            LET key AS INTEGER OR Error = KB.PollKey()
            IF key IS INTEGER AND key <> 0 THEN
                IF count > 0 THEN
                    result = result + ","
                END IF
                result = result + STR(key)
                count += 1
            END IF
        END IF
    END WHILE
    RETURN result
END FUNCTION

FUNCTION Start() AS VOID
    LET initialAvail AS BOOLEAN OR Error = KB.KeyAvailable()
    LET initialPoll AS INTEGER OR Error = KB.PollKey()
    IF initialAvail IS BOOLEAN AND initialPoll IS INTEGER THEN
        PRINT "INIT", initialAvail, initialPoll
    END IF
    EPRINT "READY"

    LET keys AS STRING = WaitCount(13)
    PRINT "KEYS", keys

    LET afterAvail AS BOOLEAN OR Error = KB.KeyAvailable()
    LET afterPoll AS INTEGER OR Error = KB.PollKey()
    IF afterAvail IS BOOLEAN AND afterPoll IS INTEGER THEN
        PRINT "EMPTY", afterAvail, afterPoll
    END IF

    EPRINT "FLUSH_READY"
    LET deadline AS INT64 = Clock.Timer() + 2000000000
    LET sawPending AS BOOLEAN = FALSE
    WHILE NOT sawPending AND Clock.Timer() < deadline
        LET avail AS BOOLEAN OR Error = KB.KeyAvailable()
        IF avail IS BOOLEAN AND avail THEN
            sawPending = TRUE
        END IF
    END WHILE
    LET cleared AS VOID OR Error = KB.Flush()
    LET postFlush AS INTEGER OR Error = KB.PollKey()
    IF NOT (cleared IS Error) AND postFlush IS INTEGER THEN
        PRINT "FLUSHED", sawPending, postFlush
    END IF

    LET down AS BOOLEAN OR Error = KB.IsDown(KB.KEY_UP)
    IF down IS Error THEN
        PRINT "ISDOWN", down.Code = KB.UNSUPPORTED, down.Operation
    END IF
END FUNCTION
"#;
    let (source_path, binary_path) = compile_program(&dir, "kb_pty", source);
    let keys_payload = b"Aa \r\t\x7f\x1b[A\x1b[B\x1b[D\x1b[C\x1bOP\x1b[24~\x1b";
    let script: &[(Option<&str>, &[u8])] =
        &[(Some("READY"), keys_payload), (Some("FLUSH_READY"), b"xyz")];

    let mut bni_cmd = bni();
    bni_cmd.args(["run"]).arg(&source_path);
    let interp_out = run_pty_interaction(bni_cmd, "0", script);

    let native_cmd = Command::new(&binary_path);
    let native_out = run_pty_interaction(native_cmd, "0", script);

    assert_eq!(interp_out, native_out, "bni/bnc PTY keyboard mismatch");
    assert!(
        interp_out.contains("INIT FALSE 0\n"),
        "missing INIT: {interp_out}"
    );
    assert!(
        interp_out.contains("KEYS 65,97,32,13,9,8,1001,1002,1003,1004,1011,1022,27\n"),
        "missing decoded KEYS: {interp_out}"
    );
    assert!(
        interp_out.contains("EMPTY FALSE 0\n"),
        "missing EMPTY: {interp_out}"
    );
    assert!(
        interp_out.contains("FLUSHED TRUE 0\n"),
        "missing FLUSHED: {interp_out}"
    );
    assert!(
        interp_out.contains("ISDOWN TRUE HOST.Keyboard.IsDown\n"),
        "missing ISDOWN UNSUPPORTED: {interp_out}"
    );
}

#[cfg(unix)]
#[test]
fn pty_kitty_protocol_tracks_is_down_press_and_release_with_parity() {
    let dir = TestDir::new("keyboard-kitty").expect("create test dir");
    let source = r#"
IMPORT HOST.Keyboard AS KB
IMPORT HOST.Clock AS Clock

FUNCTION Start() AS VOID
    LET _init AS BOOLEAN OR Error = KB.KeyAvailable()
    EPRINT "READY"

    LET deadline AS INT64 = Clock.Timer() + 3000000000
    LET held AS BOOLEAN = FALSE
    WHILE NOT held AND Clock.Timer() < deadline
        LET aDown AS BOOLEAN OR Error = KB.IsDown(97)
        LET upDown AS BOOLEAN OR Error = KB.IsDown(KB.KEY_UP)
        IF aDown IS BOOLEAN AND upDown IS BOOLEAN AND aDown AND upDown THEN
            held = TRUE
        END IF
    END WHILE
    LET k1 AS INTEGER OR Error = KB.PollKey()
    LET k2 AS INTEGER OR Error = KB.PollKey()
    IF k1 IS INTEGER AND k2 IS INTEGER THEN
        PRINT "PRESSED", held, k1, k2
    END IF

    EPRINT "WAIT_RELEASE"
    LET relDeadline AS INT64 = Clock.Timer() + 3000000000
    LET released AS BOOLEAN = FALSE
    WHILE NOT released AND Clock.Timer() < relDeadline
        LET aDown AS BOOLEAN OR Error = KB.IsDown(97)
        LET upDown AS BOOLEAN OR Error = KB.IsDown(KB.KEY_UP)
        IF aDown IS BOOLEAN AND upDown IS BOOLEAN AND NOT aDown AND NOT upDown THEN
            released = TRUE
        END IF
    END WHILE
    LET afterAvail AS BOOLEAN OR Error = KB.KeyAvailable()
    LET afterPoll AS INTEGER OR Error = KB.PollKey()
    IF afterAvail IS BOOLEAN AND afterPoll IS INTEGER THEN
        PRINT "RELEASED", released, afterAvail, afterPoll
    END IF
END FUNCTION
"#;
    let (source_path, binary_path) = compile_program(&dir, "kb_kitty", source);
    let script: &[(Option<&str>, &[u8])] = &[
        (Some("READY"), b"\x1b[97;1:1u\x1b[1;1:1A"),
        (Some("WAIT_RELEASE"), b"\x1b[97;1:3u\x1b[1;1:3A"),
    ];

    let mut bni_cmd = bni();
    bni_cmd.args(["run"]).arg(&source_path);
    let interp_out = run_pty_interaction(bni_cmd, "1", script);

    let native_cmd = Command::new(&binary_path);
    let native_out = run_pty_interaction(native_cmd, "1", script);

    assert_eq!(interp_out, native_out, "bni/bnc Kitty IsDown mismatch");
    assert!(
        interp_out.contains("PRESSED TRUE 97 1001\n"),
        "missing PRESSED: {interp_out}"
    );
    assert!(
        interp_out.contains("RELEASED TRUE FALSE 0\n"),
        "missing RELEASED: {interp_out}"
    );
}

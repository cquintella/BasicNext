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
fn run_pty_interaction_with_stdout_pty(
    mut cmd: Command,
    kitty_env: &str,
    script: &[(Option<&str>, &[u8])],
) -> (String, String) {
    use std::io::{BufRead, BufReader, Read, Write};
    use std::process::Stdio;

    let (mut in_master, in_slave) = open_pty_pair();
    let (mut out_master, out_slave) = open_pty_pair();
    assert!(
        pty_is_canonical_and_echo(&in_slave),
        "stdin PTY must start in canonical+echo mode"
    );
    let stdin_slave = in_slave.try_clone().expect("clone stdin PTY slave");
    let stdout_slave = out_slave.try_clone().expect("clone stdout PTY slave");

    let mut child = cmd
        .env("BN_KEYBOARD_KITTY", kitty_env)
        .stdin(Stdio::from(stdin_slave))
        .stdout(Stdio::from(stdout_slave))
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn child on stdin+stdout PTYs");

    // Drop `cmd` and `out_slave` so no parent fd keeps the stdout PTY slave open,
    // allowing `out_master.read_to_end` to observe EOF once the child exits.
    drop(cmd);
    drop(out_slave);

    // The opted-in runtime enables Kitty only after the terminal answers its
    // support query, so this harness answers it as a Kitty terminal would.
    let answer_kitty = kitty_env == "1";
    let mut responder = in_master.try_clone().expect("clone stdin PTY master");
    let out_reader = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let mut chunk = [0_u8; 256];
        let mut answered = false;
        loop {
            match out_master.read(&mut chunk) {
                Ok(0) | Err(_) => break,
                Ok(n) => buf.extend_from_slice(&chunk[..n]),
            }
            if answer_kitty && !answered && buf.windows(KITTY_QUERY.len()).any(|w| w == KITTY_QUERY)
            {
                answered = true;
                drop(responder.write_all(KITTY_ANSWER));
                drop(responder.flush());
            }
        }
        String::from_utf8_lossy(&buf).replace("\r\n", "\n")
    });

    let mut err_reader = BufReader::new(child.stderr.take().expect("piped stderr"));
    let mut stderr_log = String::new();
    for (wait_for_line, send_bytes) in script {
        if let Some(marker) = wait_for_line {
            loop {
                let mut line = String::new();
                let n = err_reader.read_line(&mut line).expect("read child stderr");
                assert!(
                    n > 0,
                    "child exited before signaling {marker:?}; stderr={stderr_log}"
                );
                stderr_log.push_str(&line);
                if line.trim() == *marker {
                    break;
                }
            }
        }
        if !send_bytes.is_empty() {
            in_master.write_all(send_bytes).expect("write keys to PTY");
            in_master.flush().expect("flush PTY master");
        }
    }
    let status = child.wait().expect("wait child");
    drop(err_reader.read_to_string(&mut stderr_log));
    let stdout_text = out_reader.join().expect("join stdout PTY reader");
    assert!(
        status.success(),
        "child failed ({status:?}): stdout={stdout_text:?} stderr={stderr_log:?}"
    );
    assert!(
        pty_is_canonical_and_echo(&in_slave),
        "PTY canonical+echo mode was NOT restored on child exit!"
    );
    (stdout_text, stderr_log)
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
    let (interp_out, _) = run_pty_interaction_with_stdout_pty(bni_cmd, "1", script);

    let native_cmd = Command::new(&binary_path);
    let (native_out, _) = run_pty_interaction_with_stdout_pty(native_cmd, "1", script);

    assert_eq!(interp_out, native_out, "bni/bnc Kitty IsDown mismatch");
    assert!(
        interp_out.contains("\x1b[>15u"),
        "missing Kitty flags 15 push: {interp_out:?}"
    );
    assert!(
        interp_out.contains("\x1b[<u"),
        "missing Kitty pop on restore: {interp_out:?}"
    );
    assert!(
        interp_out.contains("PRESSED TRUE 97 1001\n"),
        "missing PRESSED: {interp_out:?}"
    );
    assert!(
        interp_out.contains("RELEASED TRUE FALSE 0\n"),
        "missing RELEASED: {interp_out:?}"
    );

    // C4: When stdout is piped (not a TTY), even BN_KEYBOARD_KITTY=1 must NOT enable Kitty.
    let piped_check_source = r#"
IMPORT HOST.Keyboard AS KB

FUNCTION Start() AS VOID
    LET d AS BOOLEAN OR Error = KB.IsDown(KB.KEY_UP)
    IF d IS Error THEN
        PRINT "PIPED_STDOUT_UNSUPPORTED", d.Code = KB.UNSUPPORTED
    END IF
END FUNCTION
"#;
    let (piped_src, piped_bin) = compile_program(&dir, "kb_kitty_piped_out", piped_check_source);
    let mut bni_piped = bni();
    bni_piped.args(["run"]).arg(&piped_src);
    let interp_piped = run_pty_interaction(bni_piped, "1", &[]);
    let native_piped = run_pty_interaction(Command::new(&piped_bin), "1", &[]);
    assert_eq!(interp_piped, native_piped);
    assert_eq!(interp_piped, "PIPED_STDOUT_UNSUPPORTED TRUE\n");
}

#[test]
fn compiled_keyboard_loop_uses_entry_alloca_without_stack_overflow() {
    let dir = TestDir::new("keyboard-loop-alloca").expect("create test dir");
    let source = r#"
IMPORT HOST.Keyboard AS KB

FUNCTION Start() AS VOID
    LET i AS INTEGER = 0
    LET errors AS INTEGER = 0
    WHILE i < 600000
        LET p AS INTEGER OR Error = KB.PollKey()
        IF p IS Error THEN
            errors += 1
        END IF
        LET a AS BOOLEAN OR Error = KB.KeyAvailable()
        IF a IS Error THEN
            errors += 1
        END IF
        LET d AS BOOLEAN OR Error = KB.IsDown(65)
        IF d IS Error THEN
            errors += 1
        END IF
        i += 1
    END WHILE
    PRINT "DONE", errors
END FUNCTION
"#;
    let (_source_path, binary_path) = compile_program(&dir, "kb_loop", source);
    let output = Command::new(&binary_path)
        .output()
        .expect("run compiled 600k keyboard loop");
    assert!(
        output.status.success(),
        "compiled keyboard loop crashed (likely loop-body alloca stack overflow): {:?}\n{}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&output.stdout).replace("\r\n", "\n"),
        "DONE 1800000\n"
    );
}

#[cfg(unix)]
#[test]
fn pty_keyboard_followed_by_input_restores_canonical_mode_with_parity() {
    let dir = TestDir::new("keyboard-then-input").expect("create test dir");
    let source = r#"
IMPORT HOST.Keyboard AS KB
IMPORT HOST.Clock AS Clock

FUNCTION Start() AS VOID
    LET _init AS BOOLEAN OR Error = KB.KeyAvailable()
    EPRINT "READY_KEY"
    LET deadline AS INT64 = Clock.Timer() + 3000000000
    LET key AS INTEGER = 0
    WHILE key = 0 AND Clock.Timer() < deadline
        LET p AS INTEGER OR Error = KB.PollKey()
        IF p IS INTEGER AND p <> 0 THEN
            key = p
        END IF
    END WHILE
    PRINT "KEY", key
    EPRINT "READY_LINE"
    LET line AS STRING OR EOF = INPUT()
    IF line IS STRING THEN
        PRINT "LINE", line
    END IF
END FUNCTION
"#;
    let (source_path, binary_path) = compile_program(&dir, "kb_then_input", source);
    let script: &[(Option<&str>, &[u8])] = &[
        (Some("READY_KEY"), b"x"),
        (Some("READY_LINE"), b"hello world\n"),
    ];

    let mut bni_cmd = bni();
    bni_cmd.args(["run"]).arg(&source_path);
    let interp_out = run_pty_interaction(bni_cmd, "0", script);

    let native_out = run_pty_interaction(Command::new(&binary_path), "0", script);

    assert_eq!(interp_out, native_out, "bni/bnc keyboard->INPUT mismatch");
    assert_eq!(interp_out, "KEY 120\nLINE hello world\n");
}

#[cfg(unix)]
#[test]
#[allow(
    unsafe_code,
    reason = "Sends SIGINT to child process to verify async-signal-safe termios restoration"
)]
fn pty_sigint_restores_termios_mode_for_bni_and_bnc() {
    use std::io::{BufRead, BufReader};
    use std::os::unix::process::CommandExt;
    use std::process::Stdio;

    let dir = TestDir::new("keyboard-sigint").expect("create test dir");
    let source = r#"
IMPORT HOST.Keyboard AS KB
IMPORT HOST.Clock AS Clock

FUNCTION Start() AS VOID
    LET _init AS BOOLEAN OR Error = KB.KeyAvailable()
    EPRINT "READY_SIGINT"
    LET deadline AS INT64 = Clock.Timer() + 5000000000
    WHILE Clock.Timer() < deadline
        LET _p AS INTEGER OR Error = KB.PollKey()
    END WHILE
END FUNCTION
"#;
    let (source_path, binary_path) = compile_program(&dir, "kb_sigint", source);

    for (label, mut cmd) in [
        ("bni", {
            let mut c = bni();
            c.args(["run"]).arg(&source_path);
            c
        }),
        ("bnc", Command::new(&binary_path)),
    ] {
        let (_master, slave) = open_pty_pair();
        assert!(pty_is_canonical_and_echo(&slave));
        let stdin_slave = slave.try_clone().expect("clone PTY slave");
        // The program keeps an interrupt it was started to ignore (a background
        // job, `nohup`), so a harness that starts this test that way would
        // make the child ignore SIGINT. The case under test is a terminal
        // interrupt with its default disposition: start the child with it.
        let default_interrupt = || {
            // SAFETY: restores the default disposition of one signal.
            unsafe { libc::signal(libc::SIGINT, libc::SIG_DFL) };
            Ok(())
        };
        // SAFETY: the hook makes one call between `fork` and `exec`, `signal`,
        // which is async-signal-safe.
        unsafe { cmd.pre_exec(default_interrupt) };
        let mut child = cmd
            .env("BN_KEYBOARD_KITTY", "0")
            .stdin(Stdio::from(stdin_slave))
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn child");

        let mut err_reader = BufReader::new(child.stderr.take().expect("piped stderr"));
        loop {
            let mut line = String::new();
            let n = err_reader.read_line(&mut line).expect("read stderr");
            assert!(n > 0, "{label} exited before READY_SIGINT");
            if line.trim() == "READY_SIGINT" {
                break;
            }
        }
        assert!(
            !pty_is_canonical_and_echo(&slave),
            "{label} should have entered raw/cbreak mode before SIGINT"
        );
        let pid = i32::try_from(child.id()).expect("pid fits i32");
        // SAFETY: sends SIGINT to the spawned test child process.
        let rc = unsafe { libc::kill(pid, libc::SIGINT) };
        assert_eq!(rc, 0, "kill(SIGINT) failed for {label}");
        let status = child.wait().expect("wait signaled child");
        assert!(
            !status.success(),
            "{label} should terminate on SIGINT, got {status:?}"
        );
        assert!(
            pty_is_canonical_and_echo(&slave),
            "{label} did NOT restore canonical+echo mode on SIGINT!"
        );
    }
}

#[test]
fn policy_denied_via_bnconfig_and_sandbox_pre_start_refusal() {
    let dir = TestDir::new("keyboard-policy").expect("create test dir");
    let config_path = dir.join("bnconfig.toml");
    fs::write(&config_path, "[host.keyboard]\nmode = \"deny\"\n").expect("write bnconfig.toml");
    let source = r#"
IMPORT HOST.Keyboard AS KB

FUNCTION Start() AS VOID
    LET a AS BOOLEAN OR Error = KB.KeyAvailable()
    IF a IS Error THEN
        PRINT "AVAIL", a.Code = KB.POLICY_DENIED, a.Operation
    END IF
    LET p AS INTEGER OR Error = KB.PollKey()
    IF p IS Error THEN
        PRINT "POLL", p.Code = KB.POLICY_DENIED, p.Operation
    END IF
    LET d AS BOOLEAN OR Error = KB.IsDown(KB.KEY_UP)
    IF d IS Error THEN
        PRINT "DOWN", d.Code = KB.POLICY_DENIED, d.Operation
    END IF
    LET f AS VOID OR Error = KB.Flush()
    IF f IS Error THEN
        PRINT "FLUSH", f.Code = KB.POLICY_DENIED, f.Operation
    END IF
END FUNCTION
"#;
    let (source_path, binary_path) = compile_program(&dir, "kb_policy", source);

    let interp = bni()
        .env("BN_HOST_CONFIG", &config_path)
        .args(["run"])
        .arg(&source_path)
        .output()
        .expect("run bni with deny config");
    let native = Command::new(&binary_path)
        .env("BN_HOST_CONFIG", &config_path)
        .output()
        .expect("run bnc binary with deny config");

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
    assert_eq!(interp_out, native_out, "bni/bnc POLICY_DENIED mismatch");
    let expected = "\
AVAIL TRUE HOST.Keyboard.KeyAvailable
POLL TRUE HOST.Keyboard.PollKey
DOWN TRUE HOST.Keyboard.IsDown
FLUSH TRUE HOST.Keyboard.Flush
";
    assert_eq!(interp_out, expected);

    // H5 + C3: HostEnv::sandbox() and HostEnv::without_keyboard() refuse HOST.Keyboard before Start
    // in both standalone execution and InteractiveSession turns.
    let graph = bn_frontend::module_graph::load(&source_path).expect("load source");
    let models = bn_frontend::semantic::analyze_modules(&graph).expect("analyze source");
    let validated =
        bn_frontend::lowering::lower_graph_validated(&graph, &models).expect("lower validated");
    for host in [
        bn_interp::HostEnv::sandbox(Vec::new()),
        bn_interp::HostEnv::system(Vec::new()).without_keyboard(),
    ] {
        assert!(!host.provides_keyboard());
        let mut input = std::io::Cursor::new(Vec::<u8>::new());
        let mut output = Vec::<u8>::new();
        let err =
            bn_interp::execute_validated_with_host(&validated, &mut input, &mut output, &host)
                .expect_err("expected HOST_CAPABILITY_UNAVAILABLE before Start");
        assert_eq!(
            err.code,
            bn_catalog::console::CODE_HOST_CAPABILITY_UNAVAILABLE
        );

        let mut session = bn_interp::InteractiveSession::new(host);
        let mut session_in = std::io::Cursor::new(Vec::<u8>::new());
        let mut session_out = Vec::<u8>::new();
        let session_err = session
            .execute_submission(
                &validated,
                &std::collections::HashMap::new(),
                &mut session_in,
                &mut session_out,
            )
            .expect_err("expected session HOST_CAPABILITY_UNAVAILABLE before Start");
        assert_eq!(
            session_err.code,
            bn_catalog::console::CODE_HOST_CAPABILITY_UNAVAILABLE
        );
    }

    // HIGH-3: composing sandbox/without_keyboard must remain fail-closed (`provides_keyboard == false`).
    let host_allowed = bn_interp::HostEnv::system(Vec::new());
    assert!(host_allowed.provides_keyboard());
    assert!(!host_allowed.without_keyboard().provides_keyboard());
}

// ---------------------------------------------------------------------------
// Decided rules of `language/0.7/keyboard.md` (queue contents,
// Kitty opt-in, job control), each run on `bni` and the compiled program.
// ---------------------------------------------------------------------------

/// Kitty support query the runtime sends before enabling the protocol.
#[cfg(unix)]
const KITTY_QUERY: &[u8] = b"\x1b[?u";
/// A terminal's answer: current flags 0, then primary device attributes.
#[cfg(unix)]
const KITTY_ANSWER: &[u8] = b"\x1b[?0u\x1b[?62;22c";
/// Kitty progressive enhancement push.
#[cfg(unix)]
const KITTY_PUSH_PREFIX: &str = "\x1b[>";

#[cfg(unix)]
#[allow(unsafe_code, reason = "Reads termios local flags of a PTY slave")]
fn pty_local_flags(slave: &fs::File) -> libc::tcflag_t {
    use std::os::unix::io::AsRawFd;
    let mut term = std::mem::MaybeUninit::<libc::termios>::uninit();
    // SAFETY: queries termios on an open PTY slave fd.
    let rc = unsafe { libc::tcgetattr(slave.as_raw_fd(), term.as_mut_ptr()) };
    assert_eq!(rc, 0, "tcgetattr on PTY slave failed");
    // SAFETY: initialized by `tcgetattr`.
    unsafe { term.assume_init() }.c_lflag
}

/// Result of one decided-rules PTY session.
#[cfg(unix)]
struct RulesSession {
    stdout: String,
    /// `c_lflag` of the stdin PTY sampled when the first marker arrived.
    lflag_at_first_marker: libc::tcflag_t,
}

/// Runs `cmd` with stdin and stdout on PTYs, a clean keyboard environment plus
/// `env`, answering the Kitty query only when `answer_kitty` is set.
#[cfg(unix)]
fn run_rules_session(
    mut cmd: Command,
    env: &[(&str, &str)],
    answer_kitty: bool,
    script: &[(&str, &[u8])],
) -> RulesSession {
    use std::io::{BufRead, BufReader, Read, Write};
    use std::process::Stdio;

    let (mut in_master, in_slave) = open_pty_pair();
    let (mut out_master, out_slave) = open_pty_pair();
    let mut responder = in_master.try_clone().expect("clone stdin PTY master");
    let stdin_slave = in_slave.try_clone().expect("clone stdin PTY slave");
    let stdout_slave = out_slave.try_clone().expect("clone stdout PTY slave");

    cmd.env_remove("BN_KEYBOARD_KITTY")
        .env_remove("KITTY_WINDOW_ID")
        .env_remove("TMUX")
        .env_remove("STY")
        .env("TERM", "xterm-256color");
    for (key, value) in env {
        cmd.env(key, value);
    }
    let mut child = cmd
        .stdin(Stdio::from(stdin_slave))
        .stdout(Stdio::from(stdout_slave))
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn child on stdin+stdout PTYs");
    drop(cmd);
    drop(out_slave);

    let out_reader = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let mut chunk = [0_u8; 256];
        let mut answered = false;
        loop {
            match out_master.read(&mut chunk) {
                Ok(0) | Err(_) => break,
                Ok(n) => buf.extend_from_slice(&chunk[..n]),
            }
            if answer_kitty && !answered && buf.windows(KITTY_QUERY.len()).any(|w| w == KITTY_QUERY)
            {
                answered = true;
                drop(responder.write_all(KITTY_ANSWER));
                drop(responder.flush());
            }
        }
        String::from_utf8_lossy(&buf).replace("\r\n", "\n")
    });

    let mut err_reader = BufReader::new(child.stderr.take().expect("piped stderr"));
    let mut stderr_log = String::new();
    let mut lflag_at_first_marker = None;
    for (marker, send_bytes) in script {
        loop {
            let mut line = String::new();
            let n = err_reader.read_line(&mut line).expect("read child stderr");
            assert!(n > 0, "child exited before {marker:?}; stderr={stderr_log}");
            stderr_log.push_str(&line);
            if line.trim() == *marker {
                break;
            }
        }
        lflag_at_first_marker.get_or_insert_with(|| pty_local_flags(&in_slave));
        if !send_bytes.is_empty() {
            in_master.write_all(send_bytes).expect("write keys to PTY");
            in_master.flush().expect("flush PTY master");
        }
    }
    let status = child.wait().expect("wait child");
    drop(err_reader.read_to_string(&mut stderr_log));
    let stdout = out_reader.join().expect("join stdout PTY reader");
    assert!(
        status.success(),
        "child failed ({status:?}): stdout={stdout:?} stderr={stderr_log:?}"
    );
    assert!(
        pty_is_canonical_and_echo(&in_slave),
        "PTY canonical+echo mode was NOT restored on child exit"
    );
    RulesSession {
        stdout,
        lflag_at_first_marker: lflag_at_first_marker.expect("script has a marker"),
    }
}

/// Program: enters keyboard mode, signals READY, waits for one queued key
/// (3 s), prints it, whether more keys are queued, and `IsDown` support.
#[cfg(unix)]
const RULES_PROGRAM: &str = r#"
IMPORT HOST.Keyboard AS KB
IMPORT HOST.Clock AS Clock

FUNCTION Start() AS VOID
    LET _init AS BOOLEAN OR Error = KB.KeyAvailable()
    EPRINT "READY"
    LET deadline AS INT64 = Clock.Timer() + 3000000000
    LET key AS INTEGER = 0
    WHILE key = 0 AND Clock.Timer() < deadline
        LET polled AS INTEGER OR Error = KB.PollKey()
        IF polled IS INTEGER THEN
            key = polled
        END IF
    END WHILE
    LET more AS BOOLEAN OR Error = KB.KeyAvailable()
    IF more IS BOOLEAN THEN
        PRINT "KEY", key, more
    END IF
    LET down AS BOOLEAN OR Error = KB.IsDown(KB.KEY_SHIFT)
    IF down IS Error THEN
        PRINT "ISDOWN UNSUPPORTED", down.Code = KB.UNSUPPORTED
    ELSE
        PRINT "ISDOWN SUPPORTED"
    END IF
END FUNCTION
"#;

#[cfg(unix)]
fn rules_backends(dir: &TestDir, name: &str) -> [(&'static str, Command); 2] {
    let (source_path, binary_path) = compile_program(dir, name, RULES_PROGRAM);
    let mut interp = bni();
    interp.args(["run"]).arg(&source_path);
    [("bni", interp), ("bnc", Command::new(binary_path))]
}

/// Kitty off by default: without the opt-in the protocol stays off even in a terminal that
/// names itself Kitty, so the terminal keeps turning Ctrl+C into SIGINT.
#[cfg(unix)]
#[test]
fn decided_rules_kitty_off_by_default_keeps_isig() {
    let dir = TestDir::new("keyboard-rules-default").expect("create test dir");
    for (label, cmd) in rules_backends(&dir, "kb_rules_default") {
        let session = run_rules_session(
            cmd,
            &[("TERM", "xterm-kitty"), ("KITTY_WINDOW_ID", "1")],
            true,
            &[("READY", b"q")],
        );
        assert_ne!(
            session.lflag_at_first_marker & libc::ISIG,
            0,
            "{label}: ISIG cleared without the opt-in"
        );
        assert!(
            !session.stdout.contains(KITTY_PUSH_PREFIX),
            "{label}: Kitty enabled without the opt-in: {:?}",
            session.stdout
        );
        assert!(
            session.stdout.contains("KEY 113 FALSE\n")
                && session.stdout.contains("ISDOWN UNSUPPORTED TRUE\n"),
            "{label}: {:?}",
            session.stdout
        );
    }
}

/// Kitty opt-in: `BN_KEYBOARD_KITTY=1` enables the protocol only after the terminal
/// answers the support query; a silent terminal leaves it off.
#[cfg(unix)]
#[test]
fn decided_rules_kitty_opt_in_requires_the_terminal_answer() {
    let dir = TestDir::new("keyboard-rules-silent").expect("create test dir");
    for (label, cmd) in rules_backends(&dir, "kb_rules_silent") {
        let session = run_rules_session(
            cmd,
            &[("BN_KEYBOARD_KITTY", "1"), ("TERM", "xterm-kitty")],
            false,
            &[("READY", b"q")],
        );
        assert!(
            session.stdout.contains("\x1b[?u"),
            "{label}: opt-in did not query the terminal: {:?}",
            session.stdout
        );
        assert!(
            !session.stdout.contains(KITTY_PUSH_PREFIX),
            "{label}: Kitty enabled without an answer: {:?}",
            session.stdout
        );
        assert!(
            session.stdout.contains("ISDOWN UNSUPPORTED TRUE\n"),
            "{label}: {:?}",
            session.stdout
        );
    }
}

/// Queue rules under the Kitty opt-in with an answering terminal, modifier
/// presses, Ctrl/Alt chords, Ctrl+Z and Ctrl+\ are not queued and do not stop
/// or quit the process; the next plain key is the first one queued.
#[cfg(unix)]
#[test]
fn decided_rules_kitty_opt_in_queues_no_modifier_or_chord() {
    let dir = TestDir::new("keyboard-rules-kitty").expect("create test dir");
    let keys: &[u8] = b"\x1b[57441;2:1u\x1b[57441;2:2u\x1b[57441;1:3u\
\x1b[97;5:1u\x1b[97;3:1u\x1b[122;5:1u\x1b[92;5:1u\x1b[98u";
    for (label, cmd) in rules_backends(&dir, "kb_rules_kitty") {
        let session = run_rules_session(
            cmd,
            &[("BN_KEYBOARD_KITTY", "1"), ("TERM", "xterm-kitty")],
            true,
            &[("READY", keys)],
        );
        assert!(
            session.stdout.contains(KITTY_PUSH_PREFIX),
            "{label}: answered opt-in did not enable Kitty: {:?}",
            session.stdout
        );
        assert!(
            session.stdout.contains("KEY 98 FALSE\n")
                && session.stdout.contains("ISDOWN SUPPORTED\n"),
            "{label}: {:?}",
            session.stdout
        );
    }
}

/// Chord rule on a legacy terminal: Ctrl+a and ESC+a inside the disambiguation delay
/// are chords and are not queued.
#[cfg(unix)]
#[test]
fn decided_rules_legacy_chords_are_not_queued() {
    let dir = TestDir::new("keyboard-rules-legacy").expect("create test dir");
    for (label, cmd) in rules_backends(&dir, "kb_rules_legacy") {
        let session = run_rules_session(cmd, &[], false, &[("READY", b"\x01\x1bab")]);
        assert!(
            session.stdout.contains("KEY 98 FALSE\n"),
            "{label}: {:?}",
            session.stdout
        );
    }
}

/// Waits up to `limit` for `pid` to report a stop (`true`) or keeps running.
#[cfg(unix)]
#[allow(unsafe_code, reason = "waitpid with WUNTRACED on the spawned child")]
fn wait_for_stop(pid: libc::pid_t, limit: std::time::Duration) -> bool {
    let start = std::time::Instant::now();
    while start.elapsed() < limit {
        let mut status = 0;
        // SAFETY: non-blocking wait on our own child; `status` is a valid out-pointer.
        let rc = unsafe { libc::waitpid(pid, &raw mut status, libc::WNOHANG | libc::WUNTRACED) };
        if rc == pid && libc::WIFSTOPPED(status) {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    false
}

/// Waits up to `limit` for the PTY to leave canonical+echo mode.
#[cfg(unix)]
fn wait_for_raw(slave: &fs::File, limit: std::time::Duration) -> bool {
    let start = std::time::Instant::now();
    while start.elapsed() < limit {
        if !pty_is_canonical_and_echo(slave) {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    false
}

/// Spawns `cmd` on a stdin PTY with default dispositions for the job-control
/// signals and waits for its READY marker.
#[cfg(unix)]
#[allow(
    unsafe_code,
    reason = "Restores default signal dispositions before exec"
)]
fn spawn_job_control_child(
    mut cmd: Command,
) -> (
    std::process::Child,
    fs::File,
    fs::File,
    std::io::BufReader<std::process::ChildStderr>,
) {
    use std::io::BufRead;
    use std::os::unix::process::CommandExt;
    use std::process::Stdio;

    let (master, slave) = open_pty_pair();
    let stdin_slave = slave.try_clone().expect("clone PTY slave");
    let default_job_signals = || {
        // A job of its own, like a shell job: a stop signal sent to an orphaned
        // process group is discarded, so the child leads a new group whose
        // parent, this test, sits in another group of the same session.
        // SAFETY: `setpgid` is async-signal-safe.
        unsafe { libc::setpgid(0, 0) };
        for signal in [libc::SIGINT, libc::SIGTSTP, libc::SIGCONT, libc::SIGQUIT] {
            // SAFETY: restores the default disposition of one signal.
            unsafe { libc::signal(signal, libc::SIG_DFL) };
        }
        Ok(())
    };
    // SAFETY: the hook only calls `setpgid` and `signal`, both async-signal-safe.
    unsafe { cmd.pre_exec(default_job_signals) };
    let mut child = cmd
        .env_remove("BN_KEYBOARD_KITTY")
        .stdin(Stdio::from(stdin_slave))
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn job-control child");
    let mut err_reader = std::io::BufReader::new(child.stderr.take().expect("piped stderr"));
    loop {
        let mut line = String::new();
        let n = err_reader.read_line(&mut line).expect("read stderr");
        assert!(n > 0, "child exited before READY");
        if line.trim() == "READY" {
            break;
        }
    }
    assert!(
        wait_for_raw(&slave, std::time::Duration::from_secs(2)),
        "child never left canonical mode"
    );
    (child, master, slave, err_reader)
}

/// Job control: SIGTSTP restores the terminal before the process stops; SIGCONT
/// re-applies the keyboard mode and discards input typed while stopped.
#[cfg(unix)]
#[test]
#[allow(unsafe_code, reason = "Sends job-control signals to the spawned child")]
fn decided_rules_sigtstp_restores_and_sigcont_reapplies_discarding_input() {
    use std::io::Write;
    use std::time::Duration;

    let dir = TestDir::new("keyboard-rules-tstp").expect("create test dir");
    for (label, cmd) in rules_backends(&dir, "kb_rules_tstp") {
        let (child, mut master, slave, _err) = spawn_job_control_child(cmd);
        let pid = libc::pid_t::try_from(child.id()).expect("pid fits pid_t");
        // SAFETY: signals the spawned test child.
        assert_eq!(unsafe { libc::kill(pid, libc::SIGTSTP) }, 0);
        let stopped = wait_for_stop(pid, Duration::from_secs(2));
        let restored = pty_is_canonical_and_echo(&slave);
        master.write_all(b"x").expect("type while stopped");
        master.flush().expect("flush PTY master");
        // SAFETY: signals the spawned test child.
        assert_eq!(unsafe { libc::kill(pid, libc::SIGCONT) }, 0);
        let reapplied = wait_for_raw(&slave, Duration::from_secs(2));
        std::thread::sleep(Duration::from_millis(100));
        master.write_all(b"y").expect("type after resume");
        master.flush().expect("flush PTY master");
        let output = child.wait_with_output().expect("wait child");
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(stopped, "{label}: SIGTSTP did not stop the process");
        assert!(
            restored,
            "{label}: SIGTSTP stopped with the terminal in keyboard mode"
        );
        assert!(
            reapplied,
            "{label}: SIGCONT did not re-apply the keyboard mode"
        );
        assert!(
            stdout.contains("KEY 121 FALSE\n"),
            "{label}: input typed while stopped was not discarded: {stdout:?}"
        );
        assert!(
            pty_is_canonical_and_echo(&slave),
            "{label}: not restored at exit"
        );
    }
}

/// Job control: a termination signal that arrives while the process is
/// stopped (`kill -TERM` then `kill -CONT`, as service managers do) still
/// leaves the terminal restored, whichever thread handles it.
#[cfg(unix)]
#[test]
#[allow(unsafe_code, reason = "Sends job-control signals to the spawned child")]
fn decided_rules_sigterm_while_stopped_leaves_the_terminal_restored() {
    use std::time::Duration;

    const ROUNDS: usize = 8;
    let dir = TestDir::new("keyboard-rules-term-stopped").expect("create test dir");
    for (label, cmd) in rules_backends(&dir, "kb_rules_term_stopped") {
        let program = cmd.get_program().to_owned();
        let args: Vec<_> = cmd.get_args().map(std::ffi::OsStr::to_owned).collect();
        for round in 0..ROUNDS {
            let mut again = Command::new(&program);
            again.args(&args);
            let (mut child, _master, slave, _err) = spawn_job_control_child(again);
            let pid = libc::pid_t::try_from(child.id()).expect("pid fits pid_t");
            // SAFETY: signals the spawned test child.
            assert_eq!(unsafe { libc::kill(pid, libc::SIGTSTP) }, 0);
            assert!(
                wait_for_stop(pid, Duration::from_secs(2)),
                "{label} round {round}: SIGTSTP did not stop the process"
            );
            // SAFETY: signals the spawned test child.
            assert_eq!(unsafe { libc::kill(pid, libc::SIGTERM) }, 0);
            // SAFETY: signals the spawned test child.
            assert_eq!(unsafe { libc::kill(pid, libc::SIGCONT) }, 0);
            let status = child.wait().expect("wait child");
            assert!(!status.success(), "{label} round {round}: survived SIGTERM");
            assert!(
                pty_is_canonical_and_echo(&slave),
                "{label} round {round}: SIGTERM while stopped left keyboard mode"
            );
        }
    }
}

/// Job control: SIGQUIT restores the terminal before its default action.
#[cfg(unix)]
#[test]
#[allow(unsafe_code, reason = "Sends SIGQUIT to the spawned child")]
fn decided_rules_sigquit_restores_before_its_default_action() {
    let dir = TestDir::new("keyboard-rules-quit").expect("create test dir");
    for (label, cmd) in rules_backends(&dir, "kb_rules_quit") {
        let (mut child, _master, slave, _err) = spawn_job_control_child(cmd);
        let pid = libc::pid_t::try_from(child.id()).expect("pid fits pid_t");
        // SAFETY: signals the spawned test child.
        assert_eq!(unsafe { libc::kill(pid, libc::SIGQUIT) }, 0);
        let status = child.wait().expect("wait child");
        assert!(!status.success(), "{label}: survived SIGQUIT: {status:?}");
        assert!(
            pty_is_canonical_and_echo(&slave),
            "{label}: SIGQUIT left the terminal in keyboard mode"
        );
    }
}

/// Runs `cmd` with standard input on a fresh PTY and returns its exit status,
/// its standard output and whether the PTY is canonical with echo afterwards.
#[cfg(unix)]
fn run_on_pty_and_inspect(mut cmd: Command) -> (std::process::ExitStatus, String, bool) {
    use std::process::Stdio;

    let (_master, slave) = open_pty_pair();
    let stdin_slave = slave.try_clone().expect("clone PTY slave");
    let output = cmd
        .env_remove("BN_KEYBOARD_KITTY")
        .stdin(Stdio::from(stdin_slave))
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .expect("run child on a stdin PTY");
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    (output.status, stdout, pty_is_canonical_and_echo(&slave))
}

/// A program that enters keyboard mode, proves it did, then leaves by `ending`.
#[cfg(unix)]
fn keyboard_then(ending: &str) -> String {
    format!(
        r#"
IMPORT HOST.Keyboard AS KB

FUNCTION Start() AS VOID
    LET available AS BOOLEAN OR Error = KB.KeyAvailable()
    IF available IS BOOLEAN THEN
        PRINT "ENABLED"
    END IF
    LET zero AS INTEGER = 0
{ending}
    PRINT zero
END FUNCTION
"#
    )
}

/// `STOP` restores the terminal on both backends.
#[cfg(unix)]
#[test]
fn restore_after_stop_trap_and_bnr_turn_stop() {
    let dir = TestDir::new("keyboard-restore-stop").expect("create test dir");
    let (source, binary) = compile_program(&dir, "kb_restore_stop", &keyboard_then("    STOP 3"));
    let mut interp = bni();
    interp.arg("run").arg(&source);
    for (label, cmd) in [("bni", interp), ("bnc", Command::new(&binary))] {
        let (status, stdout, restored) = run_on_pty_and_inspect(cmd);
        assert_eq!(status.code(), Some(3), "{label}: {stdout:?}");
        assert!(
            stdout.contains("ENABLED"),
            "{label}: never entered keyboard mode: {stdout:?}"
        );
        assert!(restored, "{label}: STOP left the terminal in keyboard mode");
    }
}

/// A runtime trap restores the terminal on both backends.
#[cfg(unix)]
#[test]
fn restore_after_stop_trap_and_bnr_turn_trap() {
    let dir = TestDir::new("keyboard-restore-trap").expect("create test dir");
    let ending = "    LET quotient AS INTEGER = 10 DIV zero\n    PRINT quotient";
    let (source, binary) = compile_program(&dir, "kb_restore_trap", &keyboard_then(ending));
    let mut interp = bni();
    interp.arg("run").arg(&source);
    for (label, cmd) in [("bni", interp), ("bnc", Command::new(&binary))] {
        let (status, stdout, restored) = run_on_pty_and_inspect(cmd);
        assert!(
            !status.success(),
            "{label}: the trap did not stop the program: {stdout:?}"
        );
        assert!(
            stdout.contains("ENABLED"),
            "{label}: never entered keyboard mode: {stdout:?}"
        );
        assert!(
            restored,
            "{label}: a trap left the terminal in keyboard mode"
        );
    }
}

// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! End-to-end parity (`bni` vs compiled `bnc`) for `HOST.Console` extensions:
//! cursor visibility, explicit flush, `ReadAt` shadow screen, `NumColors`,
//! `Cls(color)`, `SetForeground(color)`, `PrintAt(..., color)`, `OUT_OF_RANGE`,
//! and automatic cursor/SGR restoration on normal exit and trap.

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

fn run_piped(
    source_path: &Path,
    binary_path: &Path,
) -> (std::process::Output, std::process::Output) {
    let interp = bni()
        .args(["run"])
        .arg(source_path)
        .output()
        .expect("run bni");
    let native = Command::new(binary_path)
        .output()
        .expect("run compiled binary");
    (interp, native)
}

#[cfg(unix)]
type EnvSpec<'a> = (&'a str, Option<&'a str>);

#[cfg(unix)]
fn run_in_pty(program: &Path, args: &[&str], envs: &[EnvSpec<'_>]) -> std::process::Output {
    let mut cmd = Command::new("script");
    #[cfg(target_os = "macos")]
    {
        cmd.args([
            "-q",
            "/dev/null",
            "/bin/sh",
            "-c",
            "stty rows 24 cols 80 -echoctl 2>/dev/null; exec \"$@\"",
            "--",
        ])
        .arg(program)
        .args(args);
    }
    #[cfg(not(target_os = "macos"))]
    {
        let mut command_line = String::from("stty rows 24 cols 80 -echoctl 2>/dev/null; exec ");
        command_line.push_str(&shell_quote(&program.to_string_lossy()));
        for arg in args {
            command_line.push(' ');
            command_line.push_str(&shell_quote(arg));
        }
        cmd.args(["-q", "-e", "-c", &command_line, "/dev/null"]);
    }
    for (key, value) in envs {
        match value {
            Some(v) => {
                cmd.env(key, v);
            }
            None => {
                cmd.env_remove(key);
            }
        }
    }
    cmd.output().expect("run under pty")
}

#[cfg(unix)]
fn clean_pty_output(bytes: &[u8]) -> String {
    let text = String::from_utf8_lossy(bytes).replace("\r\n", "\n");
    text.strip_prefix("^D\u{8}\u{8}")
        .unwrap_or(&text)
        .to_owned()
}

#[cfg(all(unix, not(target_os = "macos")))]
fn shell_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

#[test]
fn piped_console_extensions_are_noop_and_validate_bounds_with_parity() {
    let dir = TestDir::new("console-ext-piped").expect("temp dir");

    let noop_program = "\
IMPORT HOST.Console AS Console

FUNCTION Start() AS VOID
    Console.HideCursor()
    Console.Cls()
    Console.Cls(0x001122)
    Console.SetForeground(0xFF0000)
    Console.ShowCursor()
    Console.Flush()
    PRINT \"ok\"
END FUNCTION
";
    let (src, bin) = compile_program(&dir, "noop", noop_program);
    let (interp, native) = run_piped(&src, &bin);
    assert!(
        interp.status.success(),
        "bni stderr: {}",
        String::from_utf8_lossy(&interp.stderr)
    );
    assert!(
        native.status.success(),
        "bnc stderr: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    let interp_out = String::from_utf8_lossy(&interp.stdout).replace("\r\n", "\n");
    let native_out = String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n");
    assert_eq!(
        interp_out, native_out,
        "piped output diverged between bni and bnc"
    );
    assert!(
        !interp_out.contains("\x1b[?25l"),
        "HideCursor must be a no-op when piped"
    );
    assert!(
        !interp_out.contains("\x1b[?25h"),
        "ShowCursor must be a no-op when piped"
    );
    assert!(
        interp_out.contains("\x1b[2J\x1b[H"),
        "Cls must emit erase+home when piped"
    );
    assert!(
        interp_out.ends_with("ok\n"),
        "piped stdout should end with ok\\n: {interp_out:?}"
    );
    assert!(interp.stderr.is_empty());
    assert!(native.stderr.is_empty());
}

#[test]
fn piped_console_extensions_enforce_tty_and_color_bounds_with_parity() {
    let dir = TestDir::new("console-ext-piped-errors").expect("temp dir");
    let cases = [
        (
            "piped_num_colors",
            "IMPORT HOST.Console AS Console\nFUNCTION Start() AS VOID\n    PRINT Console.NumColors()\nEND FUNCTION\n",
            "HOST_CAPABILITY_UNAVAILABLE",
        ),
        (
            "piped_read_at",
            "IMPORT HOST.Console AS Console\nFUNCTION Start() AS VOID\n    PRINT Console.ReadAt(1, 1)\nEND FUNCTION\n",
            "HOST_CAPABILITY_UNAVAILABLE",
        ),
        (
            "piped_print_at_color",
            "IMPORT HOST.Console AS Console\nFUNCTION Start() AS VOID\n    Console.PrintAt(1, 1, \"hi\", 0x00FF00)\nEND FUNCTION\n",
            "HOST_CAPABILITY_UNAVAILABLE",
        ),
        (
            "oor_cls",
            "IMPORT HOST.Console AS Console\nFUNCTION Start() AS VOID\n    Console.Cls(0x01000000)\nEND FUNCTION\n",
            "OUT_OF_RANGE",
        ),
        (
            "oor_fg",
            "IMPORT HOST.Console AS Console\nFUNCTION Start() AS VOID\n    Console.SetForeground(0x01000000)\nEND FUNCTION\n",
            "OUT_OF_RANGE",
        ),
        (
            "oor_print_at",
            "IMPORT HOST.Console AS Console\nFUNCTION Start() AS VOID\n    Console.PrintAt(1, 1, \"x\", 0x01000000)\nEND FUNCTION\n",
            "OUT_OF_RANGE",
        ),
    ];

    for (name, program, expected_code) in cases {
        let (src, bin) = compile_program(&dir, name, program);
        let (interp, native) = run_piped(&src, &bin);
        assert!(
            !interp.status.success(),
            "{name}: bni unexpectedly succeeded"
        );
        assert!(
            !native.status.success(),
            "{name}: bnc unexpectedly succeeded"
        );
        assert_eq!(
            interp.status.code(),
            native.status.code(),
            "{name}: exit code mismatch"
        );
        let interp_err = String::from_utf8_lossy(&interp.stderr);
        let native_err = String::from_utf8_lossy(&native.stderr);
        assert!(
            interp_err.contains(expected_code),
            "{name} bni stderr: {interp_err}"
        );
        assert!(
            native_err.contains(expected_code),
            "{name} bnc stderr: {native_err}"
        );
    }
}

#[cfg(unix)]
#[test]
fn pty_num_colors_tiers_match_between_bni_and_bnc() {
    let dir = TestDir::new("console-ext-num-colors").expect("temp dir");
    let program = "\
IMPORT HOST.Console AS Console

FUNCTION Start() AS VOID
    PRINT Console.NumColors()
END FUNCTION
";
    let (src, bin) = compile_program(&dir, "num_colors", program);
    let bni_path = Path::new(bni().get_program()).to_path_buf();
    let src_str = src.to_string_lossy().into_owned();

    let tiers: &[(&[EnvSpec<'_>], &str)] = &[
        (
            &[
                ("NO_COLOR", None),
                ("COLORTERM", Some("truecolor")),
                ("TERM", Some("xterm-256color")),
            ],
            "16777216",
        ),
        (
            &[
                ("NO_COLOR", None),
                ("COLORTERM", None),
                ("TERM", Some("xterm-256color")),
            ],
            "256",
        ),
        (
            &[
                ("NO_COLOR", None),
                ("COLORTERM", None),
                ("TERM", Some("xterm")),
            ],
            "16",
        ),
        (
            &[
                ("NO_COLOR", Some("1")),
                ("COLORTERM", Some("truecolor")),
                ("TERM", Some("xterm-256color")),
            ],
            "0",
        ),
    ];

    for (envs, expected) in tiers {
        let interp = run_in_pty(&bni_path, &["run", &src_str], envs);
        let native = run_in_pty(&bin, &[], envs);
        assert!(interp.status.success(), "bni failed under {envs:?}");
        assert!(native.status.success(), "bnc failed under {envs:?}");
        let interp_out = clean_pty_output(&interp.stdout);
        let native_out = clean_pty_output(&native.stdout);
        assert_eq!(interp_out.trim(), *expected, "bni output for {envs:?}");
        assert_eq!(native_out.trim(), *expected, "bnc output for {envs:?}");
    }
}

#[cfg(unix)]
#[test]
fn pty_shadow_screen_read_at_colors_and_exit_restore_match_between_bni_and_bnc() {
    let dir = TestDir::new("console-ext-pty-session").expect("temp dir");
    let program = "\
IMPORT HOST.Console AS Console

FUNCTION Start() AS VOID
    Console.HideCursor()
    Console.Cls(0x112233)
    Console.SetForeground(0x00FF00)
    Console.PrintAt(2, 2, \"AB\", 0xFF0000)
    Console.PrintAt(5, 2, \"Z\")
    Console.Flush()
    LET a AS STRING = Console.ReadAt(2, 2)
    LET b AS STRING = Console.ReadAt(3, 2)
    LET z AS STRING = Console.ReadAt(5, 2)
    LET blank AS STRING = Console.ReadAt(1, 1)
    IF a = \"A\" AND b = \"B\" AND z = \"Z\" AND blank = \" \" THEN
        PRINT \"READ_OK\"
    ELSE
        PRINT \"READ_BAD\"
    END IF
END FUNCTION
";
    let (src, bin) = compile_program(&dir, "session", program);
    let bni_path = Path::new(bni().get_program()).to_path_buf();
    let src_str = src.to_string_lossy().into_owned();
    let envs = [
        ("NO_COLOR", None),
        ("COLORTERM", Some("truecolor")),
        ("TERM", Some("xterm-256color")),
    ];

    let interp = run_in_pty(&bni_path, &["run", &src_str], &envs);
    let native = run_in_pty(&bin, &[], &envs);
    assert!(
        interp.status.success(),
        "bni failed: {}",
        String::from_utf8_lossy(&interp.stdout)
    );
    assert!(
        native.status.success(),
        "bnc failed: {}",
        String::from_utf8_lossy(&native.stdout)
    );

    let interp_out = clean_pty_output(&interp.stdout);
    let native_out = clean_pty_output(&native.stdout);

    for (label, out) in [("bni", &interp_out), ("bnc", &native_out)] {
        assert!(
            out.contains("\x1b[?25l"),
            "{label} missing HideCursor: {out:?}"
        );
        assert!(
            out.contains("\x1b[48;2;17;34;51m\x1b[2J\x1b[H"),
            "{label} missing Cls(color): {out:?}"
        );
        assert!(
            out.contains("\x1b[38;2;0;255;0m"),
            "{label} missing SetForeground: {out:?}"
        );
        assert!(
            out.contains("\x1b[38;2;255;0;0m"),
            "{label} missing PrintAt one-shot color: {out:?}"
        );
        assert!(out.contains("READ_OK"), "{label} missing READ_OK: {out:?}");
        assert!(
            out.contains("\x1b[?25h"),
            "{label} missing exit ShowCursor restore: {out:?}"
        );
        assert!(
            out.contains("\x1b[0m"),
            "{label} missing exit SGR reset: {out:?}"
        );
    }
    assert_eq!(
        interp_out, native_out,
        "PTY output diverged between bni and bnc"
    );
}

#[cfg(unix)]
#[test]
fn pty_read_at_oob_traps_and_restores_cursor_and_sgr_with_parity() {
    let dir = TestDir::new("console-ext-pty-oob").expect("temp dir");
    let program = "\
IMPORT HOST.Console AS Console

FUNCTION Start() AS VOID
    Console.HideCursor()
    Console.SetForeground(0xFF8800)
    Console.Flush()
    PRINT Console.ReadAt(0, 1)
END FUNCTION
";
    let (src, bin) = compile_program(&dir, "oob", program);
    let bni_path = Path::new(bni().get_program()).to_path_buf();
    let src_str = src.to_string_lossy().into_owned();
    let envs = [
        ("NO_COLOR", None),
        ("COLORTERM", Some("truecolor")),
        ("TERM", Some("xterm-256color")),
    ];

    let interp = run_in_pty(&bni_path, &["run", &src_str], &envs);
    let native = run_in_pty(&bin, &[], &envs);
    assert!(!interp.status.success(), "bni unexpectedly succeeded");
    assert!(!native.status.success(), "bnc unexpectedly succeeded");
    assert_eq!(
        interp.status.code(),
        native.status.code(),
        "OOB exit code mismatch"
    );

    for (label, output) in [("bni", &interp), ("bnc", &native)] {
        let combined = format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(
            combined.contains("INDEX_OUT_OF_BOUNDS"),
            "{label} missing INDEX_OUT_OF_BOUNDS: {combined:?}"
        );
        assert!(
            combined.contains("\x1b[?25h"),
            "{label} missing trap ShowCursor restore: {combined:?}"
        );
        assert!(
            combined.contains("\x1b[0m"),
            "{label} missing trap SGR reset: {combined:?}"
        );
    }
}

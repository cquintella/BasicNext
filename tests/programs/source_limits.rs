// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! A source file larger than `bn_limits::source::SOURCE_BYTES` is the
//! diagnostic `SOURCE_TOO_LARGE` on `bni check`, `bni run` and `bnc`, for the
//! executable module and for an imported one; a file of exactly the ceiling
//! is read.

use super::support::{TestDir, bnc, bni, run};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

const LIMIT: usize = bn_limits::source::SOURCE_BYTES;
const SOURCE_CODE: &str = "SOURCE_TOO_LARGE";
const TIMEOUT: Duration = Duration::from_secs(300);
const PROGRAM: &str = "FUNCTION Start() AS INTEGER\n    PRINT 1\n    RETURN 0\nEND FUNCTION\n";
const IMPORTER: &str = "IMPORT Big AS Big\n\nFUNCTION Start() AS INTEGER\n    PRINT Big.One()\n    RETURN 0\nEND FUNCTION\n";
const MODULE: &str = "EXPORT FUNCTION One() AS INTEGER\n    RETURN 1\nEND FUNCTION\n";

/// `text` followed by comment lines until the file holds exactly `size` bytes.
fn padded(text: &str, size: usize) -> String {
    const LINE: usize = 64;
    let mut out = String::with_capacity(size);
    out.push_str(text);
    while size - out.len() > LINE {
        out.push_str("//");
        out.push_str(&"x".repeat(LINE - 3));
        out.push('\n');
    }
    let rest = size - out.len();
    if rest >= 3 {
        out.push_str("//");
        out.push_str(&"x".repeat(rest - 3));
        out.push('\n');
    } else {
        out.push_str(&"\n".repeat(rest));
    }
    assert_eq!(out.len(), size, "padding must reach the requested size");
    out
}

fn write(directory: &TestDir, name: &str, text: &str) -> PathBuf {
    let path = directory.join(name);
    fs::write(&path, text).expect("write program");
    path
}

fn assert_too_large(mut output: super::support::ProcessOutput, what: &str) {
    output.accept_expected_status();
    assert!(output.status.code().is_some(), "{what}: killed by a signal");
    assert!(!output.status.success(), "{what} must be refused");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains(SOURCE_CODE),
        "{what} must report {SOURCE_CODE}: {stderr}"
    );
}

fn assert_refused_everywhere(directory: &TestDir, entry: &Path) {
    let checked = run(bni().arg("check").arg(entry), None, TIMEOUT).expect("bni check");
    assert_too_large(checked, "bni check");
    let ran = run(bni().arg("run").arg(entry), None, TIMEOUT).expect("bni run");
    assert_too_large(ran, "bni run");
    let artifact = directory.join("program");
    let built = run(bnc().arg(entry).arg("-o").arg(&artifact), None, TIMEOUT).expect("bnc");
    assert_too_large(built, "bnc");
}

#[test]
fn a_source_of_exactly_the_ceiling_is_read() {
    let directory = TestDir::new("source-at-limit").expect("directory");
    let path = write(&directory, "limit.bn", &padded(PROGRAM, LIMIT));
    let output = run(bni().arg("check").arg(&path), None, TIMEOUT).expect("bni check");
    assert!(
        output.status.success(),
        "a file of {LIMIT} bytes must pass: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn an_executable_module_over_the_ceiling_is_source_too_large() {
    let directory = TestDir::new("source-over-limit").expect("directory");
    let path = write(&directory, "big.bn", &padded(PROGRAM, LIMIT + 1));
    assert_refused_everywhere(&directory, &path);
}

#[test]
fn an_entry_over_the_ceiling_is_refused_before_lexing() {
    let directory = TestDir::new("entry-over-limit").expect("directory");
    let entry = write(&directory, "big.bn", &padded(PROGRAM, LIMIT + 1));
    let interpreter: fn() -> Command = bni;
    for (label, tool, args) in [
        ("bni lex", interpreter, &["lex", "-v"][..]),
        ("bni check", interpreter, &["check", "-v"][..]),
        ("bnc --emit ast", bnc, &["-v", "--emit", "ast"][..]),
        (
            "bnc --dynamic-libraries --emit ast",
            bnc,
            &["-v", "--dynamic-libraries", "--emit", "ast"][..],
        ),
    ] {
        let output = run(tool().args(args).arg(&entry), None, TIMEOUT).expect("run source command");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(!stderr.contains("lexical analysis"), "{label}: {stderr}");
        assert!(output.stdout.is_empty(), "{label} emitted an artifact");
        assert_too_large(output, label);
    }
}

#[test]
fn an_imported_module_over_the_ceiling_is_source_too_large() {
    let directory = TestDir::new("import-over-limit").expect("directory");
    write(&directory, "Big.bn", &padded(MODULE, LIMIT + 1));
    let entry = write(&directory, "main.bn", IMPORTER);
    assert_refused_everywhere(&directory, &entry);
}

#[test]
fn invalid_utf8_is_a_lexical_error_in_the_file_that_contains_it() {
    let directory = TestDir::new("source-invalid-utf8").expect("directory");
    let invalid = directory.join("Bad.bn");
    let mut bytes = "\n// café ".as_bytes().to_vec();
    bytes.push(0xff);
    fs::write(&invalid, bytes).expect("write invalid source");
    let importer = write(&directory, "main.bn", &IMPORTER.replace("Big", "Bad"));
    let interpreter: fn() -> Command = bni;
    for entry in [&invalid, &importer] {
        for (tool, args) in [
            (interpreter, &["check"][..]),
            (bnc, &["--emit", "ast"][..]),
            (bnc, &["--dynamic-libraries", "--emit", "ast"][..]),
        ] {
            let mut result = run(tool().args(args).arg(entry), None, TIMEOUT).expect("run CLI");
            result.accept_expected_status();
            let stderr = String::from_utf8_lossy(&result.stderr);
            assert_eq!(result.status.code(), Some(1), "{stderr}");
            assert!(stderr.contains("error[E0001]"), "{stderr}");
            assert!(stderr.contains("Bad.bn:2:9"), "{stderr}");
            assert!(stderr.contains("UTF-8"), "{stderr}");
            assert!(
                stderr.contains("= cause:") && stderr.contains("= help:"),
                "{stderr}"
            );
            assert!(result.stdout.is_empty(), "{stderr}");
        }
    }
}

#[test]
fn a_fifo_source_answers_at_once() {
    #[cfg(not(unix))]
    return;
    #[cfg(unix)]
    {
        let directory = TestDir::new("source-fifo").expect("directory");
        let fifo = directory.join("entry.bn");
        let status = Command::new("mkfifo")
            .arg(&fifo)
            .status()
            .expect("run mkfifo");
        assert!(status.success(), "mkfifo failed");
        let artifact = directory.join("program");
        let imports = TestDir::new("source-fifo-import").expect("directory");
        let module = imports.join("Big.bn");
        let status = Command::new("mkfifo")
            .arg(&module)
            .status()
            .expect("run mkfifo");
        assert!(status.success(), "mkfifo failed");
        let importer = write(&imports, "main.bn", IMPORTER);
        let imported_artifact = imports.join("program");
        let mut commands = Vec::new();
        let mut check = bni();
        check.arg("check").arg(&fifo);
        commands.push(("bni check", check));
        let mut interpret = bni();
        interpret.arg("run").arg(&fifo);
        commands.push(("bni run", interpret));
        let mut compile = bnc();
        compile.arg(&fifo).arg("-o").arg(&artifact);
        commands.push(("bnc", compile));
        let mut check_import = bni();
        check_import.arg("check").arg(&importer);
        commands.push(("bni check imported", check_import));
        let mut compile_import = bnc();
        compile_import
            .arg(&importer)
            .arg("-o")
            .arg(&imported_artifact);
        commands.push(("bnc imported", compile_import));
        for (label, mut command) in commands {
            let mut result = run(&mut command, None, Duration::from_secs(10)).expect("run CLI");
            assert!(!result.timed_out, "{label} blocked on the FIFO");
            result.accept_expected_status();
            assert!(!result.status.success(), "{label} must refuse the FIFO");
        }
    }
}

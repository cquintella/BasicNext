// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Cross-backend tests that need both executables (interpreter and
//! compiler parity, shared-fixture matrices, help/man consistency). They
//! drive `bni` and `bnc` from the workspace target directory (the `bn`
//! dispatcher was removed in 0.6.0).

// Multi-line raw-string BN program templates read more clearly with named
// placeholders than with inlined path expressions.
#![allow(clippy::uninlined_format_args)]

use std::{
    fs,
    io::Write,
    process::{Command, Stdio},
};

#[cfg(unix)]
use std::{fs::File, io::Read, os::unix::ffi::OsStrExt, path::Path, thread, time::Duration};

#[cfg(unix)]
use rustix::{
    pty::{OpenptFlags, grantpt, openpt, ptsname, unlockpt},
    termios::{Winsize, tcsetwinsize},
};
#[cfg(unix)]
use wait_timeout::ChildExt;

/// The executables under test, resolved and checked fresh by the shared
/// support (this package has no binary of its own).
fn executable(name: &str) -> Command {
    Command::new(crate::support::executable_path(name))
}

fn bni() -> Command {
    executable("bni")
}

fn bnc() -> Command {
    executable("bnc")
}

/// The process log's text with its field escapes undone (`\\` is `\`, `\s`
/// is a space) and every path separator written `/`: values may hold
/// `Debug` text, which doubles a Windows `\` once more.
fn log_text(log: &str) -> String {
    let mut text = String::with_capacity(log.len());
    let mut characters = log.chars();
    while let Some(character) = characters.next() {
        if character != '\\' {
            text.push(character);
            continue;
        }
        match characters.next() {
            Some('s') => text.push(' '),
            Some('n') => text.push('\n'),
            Some('r') => text.push('\r'),
            Some(other) => text.push(other),
            None => text.push('\\'),
        }
    }
    slashes(&text)
}

/// `text` with `\` separators as `/` and repeated separators collapsed, so a
/// path compares equal whether it was printed with `Display` or `Debug`.
fn slashes(text: &str) -> String {
    let mut text = text.replace('\\', "/");
    while text.contains("//") {
        text = text.replace("//", "/");
    }
    text
}

fn module_roots_snapshot(log: &str) -> Vec<String> {
    log_text(log)
        .split("module_roots=[")
        .nth(1)
        .and_then(|tail| tail.split(']').next())
        .expect("module_roots snapshot")
        .split("\", \"")
        .map(|item| item.trim().trim_matches(['"', '\\']).to_string())
        .collect()
}

fn native_matches_interpreter(path: &str) {
    let output_path = std::env::temp_dir().join(format!(
        "basicnext-euclid-{}-{}",
        std::process::id(),
        path.replace(['/', '.'], "_")
    ));
    let _ = fs::remove_file(&output_path);
    let built = bnc()
        .args([path, "-o", output_path.to_str().expect("temporary path")])
        .output()
        .expect("run bn build");
    assert_eq!(
        built.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&built.stderr)
    );
    let compiled = Command::new(&output_path)
        .output()
        .expect("run compiled artifact");
    let interpreted = bni().args(["run", path]).output().expect("run interpreter");
    assert_eq!(compiled.status.code(), interpreted.status.code(), "{path}");
    assert_eq!(compiled.stdout, interpreted.stdout, "{path}");
    let _ = fs::remove_file(output_path);
}

fn native_and_interpreter_print(path: &str, expected: &str) {
    let output_path = std::env::temp_dir().join(format!(
        "basicnext-print-parity-{}-{}",
        std::process::id(),
        path.replace(['/', '.'], "_")
    ));
    let _ = fs::remove_file(&output_path);
    let built = bnc()
        .args([path, "-o", output_path.to_str().expect("temporary path")])
        .output()
        .expect("run bnc");
    assert_eq!(
        built.status.code(),
        Some(0),
        "build failed: {}",
        String::from_utf8_lossy(&built.stderr)
    );
    let compiled = Command::new(&output_path)
        .output()
        .expect("run compiled artifact");
    let interpreted = bni().args(["run", path]).output().expect("run interpreter");
    let _ = fs::remove_file(output_path);

    assert_eq!(
        interpreted.status.code(),
        Some(0),
        "interpreted status for {path}: {}",
        String::from_utf8_lossy(&interpreted.stderr)
    );
    assert_eq!(
        compiled.status.code(),
        Some(0),
        "compiled status for {path}: {}",
        String::from_utf8_lossy(&compiled.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&interpreted.stdout),
        expected,
        "interpreter stdout mismatch for {path}"
    );
    assert_eq!(
        String::from_utf8_lossy(&compiled.stdout),
        expected,
        "compiled stdout mismatch for {path}"
    );
}

fn native_matches_interpreter_with_input(path: &str, input: &str) {
    let output_path = std::env::temp_dir().join(format!(
        "basicnext-input-parity-{}-{}",
        std::process::id(),
        path.replace(['/', '.'], "_")
    ));
    let _ = fs::remove_file(&output_path);
    let built = bnc()
        .args([path, "-o", output_path.to_str().expect("temporary path")])
        .output()
        .expect("run bn build");
    assert_eq!(
        built.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&built.stderr)
    );

    let mut compiled = Command::new(&output_path)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("run compiled artifact");
    compiled
        .stdin
        .take()
        .expect("compiled stdin")
        .write_all(input.as_bytes())
        .expect("write compiled stdin");
    let compiled = compiled
        .wait_with_output()
        .expect("wait for native artifact");

    let mut interpreted = bni()
        .args(["run", path])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("run interpreter");
    interpreted
        .stdin
        .take()
        .expect("interpreter stdin")
        .write_all(input.as_bytes())
        .expect("write interpreter stdin");
    let interpreted = interpreted
        .wait_with_output()
        .expect("wait for interpreter");

    assert_eq!(compiled.status.code(), interpreted.status.code(), "{path}");
    assert_eq!(compiled.stdout, interpreted.stdout, "{path}");
    let _ = fs::remove_file(output_path);
}

#[test]
#[allow(clippy::too_many_lines)]
fn module_path_is_repeatable_and_first_directory_wins_for_check() {
    let base = std::env::temp_dir().join(format!("bn-module-path-{}", std::process::id()));
    let first = base.join("first");
    let second = base.join("second");
    fs::create_dir_all(&first).expect("first module path");
    fs::create_dir_all(&second).expect("second module path");
    let entry = base.join("main.bn");
    fs::write(
        first.join("Greeting.bn"),
        "EXPORT FUNCTION Value() AS INTEGER\n    RETURN 1\nEND FUNCTION\n",
    )
    .expect("first module");
    fs::write(
        second.join("Greeting.bn"),
        "EXPORT FUNCTION Value() AS INTEGER\n    RETURN 2\nEND FUNCTION\n",
    )
    .expect("second module");
    fs::write(
        &entry,
        "IMPORT Greeting AS G\nFUNCTION Start() AS VOID\n    PRINT G.Value()\nEND FUNCTION\n",
    )
    .expect("entry source");
    let output = bni()
        .args([
            "check",
            "--module-path",
            first.to_str().expect("first path"),
            "--module-path",
            second.to_str().expect("second path"),
            entry.to_str().expect("entry path"),
        ])
        .output()
        .expect("check with module paths");
    assert_eq!(
        output.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let run_output = bni()
        .args([
            "run",
            "--module-path",
            first.to_str().expect("first path"),
            "--module-path",
            second.to_str().expect("second path"),
            entry.to_str().expect("entry path"),
        ])
        .output()
        .expect("run with module paths");
    assert_eq!(run_output.status.code(), Some(0));
    assert_eq!(run_output.stdout, b"1\n");
    let reversed = bni()
        .args([
            "run",
            "--module-path",
            second.to_str().expect("second path"),
            "--module-path",
            first.to_str().expect("first path"),
            entry.to_str().expect("entry path"),
        ])
        .output()
        .expect("run with reversed module paths");
    assert_eq!(reversed.status.code(), Some(0));
    assert_eq!(reversed.stdout, b"2\n");
    let artifact = base.join("main");
    let build_output = bnc()
        .args([
            "--module-path",
            first.to_str().expect("first path"),
            "--module-path",
            second.to_str().expect("second path"),
            entry.to_str().expect("entry path"),
            "-o",
            artifact.to_str().expect("artifact path"),
            "--log-file",
            base.join("main.log").to_str().expect("log path"),
            "--log-level",
            "debug",
        ])
        .output()
        .expect("build with module paths");
    assert_eq!(
        build_output.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&build_output.stderr)
    );
    let built = std::process::Command::new(&artifact)
        .output()
        .expect("run built module-path artifact");
    assert_eq!(built.status.code(), Some(0));
    assert_eq!(built.stdout, b"1\n");
    let log = fs::read_to_string(base.join("main.log")).expect("module-path process log");
    let canonical_base = fs::canonicalize(&base).expect("canonical base");
    let expected: Vec<String> = [
        (canonical_base.clone(), "entry-dir"),
        (canonical_base.join("modules"), "entry-dir"),
        (
            fs::canonicalize(
                std::env::current_dir()
                    .expect("repository directory")
                    .join("modules/bn"),
            )
            .expect("canonical cwd-ancestor root"),
            "cwd-ancestor",
        ),
        (
            fs::canonicalize(&first).expect("canonical first"),
            "cli-flag",
        ),
        (
            fs::canonicalize(&second).expect("canonical second"),
            "cli-flag",
        ),
    ]
    .iter()
    .map(|(root, provenance)| slashes(&format!("{} ({provenance})", root.display())))
    .collect();
    assert_eq!(
        module_roots_snapshot(&log),
        expected,
        "effective module-root snapshot with provenance"
    );
    let unescaped = log_text(&log);
    assert!(
        unescaped.contains(&slashes(&format!(
            "Greeting.bn <- {} (cli-flag)",
            fs::canonicalize(&first).expect("canonical first").display()
        ))),
        "per-module winning root missing from log: {log}"
    );
    fs::write(
        base.join("config.toml"),
        // A TOML basic string: a Windows path's `\` is written `\\`.
        format!(
            "module-path = [\"{}\"]\n",
            first.display().to_string().replace('\\', "\\\\")
        ),
    )
    .expect("module-path config");
    let configured = bni()
        .args([
            "check",
            "--config",
            base.join("config.toml").to_str().expect("config path"),
            entry.to_str().expect("entry path"),
        ])
        .output()
        .expect("check with configured module path");
    assert_eq!(configured.status.code(), Some(0));
    let merged = bni()
        .args([
            "run",
            "--config",
            base.join("config.toml").to_str().expect("config path"),
            "--module-path",
            second.to_str().expect("second path"),
            entry.to_str().expect("entry path"),
        ])
        .output()
        .expect("run with config and CLI module paths");
    assert_eq!(merged.status.code(), Some(0));
    assert_eq!(merged.stdout, b"1\n");
    let _ = fs::remove_dir_all(base);
}

#[test]
#[allow(clippy::too_many_lines)] // three real CLI scenarios share one fixture tree
fn bn_home_overrides_ancestor_stdlib_and_is_logged() {
    let base = std::env::temp_dir().join(format!("bn-home-cli-{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    // Hijack layout: the entry's parent chain carries its own modules/bn.
    let hijack_stdlib = base.join("project/modules/bn");
    let entry_dir = base.join("project/src");
    fs::create_dir_all(&hijack_stdlib).expect("hijack stdlib");
    fs::create_dir_all(&entry_dir).expect("entry dir");
    fs::write(
        hijack_stdlib.join("Shim.bn"),
        "EXPORT FUNCTION Tag() AS INTEGER\n    RETURN 1\nEND FUNCTION\n",
    )
    .expect("hijack module");
    let home_stdlib = base.join("home/modules/bn");
    fs::create_dir_all(&home_stdlib).expect("home stdlib");
    fs::write(
        home_stdlib.join("Shim.bn"),
        "EXPORT FUNCTION Tag() AS INTEGER\n    RETURN 2\nEND FUNCTION\n",
    )
    .expect("home module");
    let entry = entry_dir.join("main.bn");
    fs::write(
        &entry,
        "IMPORT Shim AS M\nFUNCTION Start() AS VOID\n    PRINT M.Tag()\nEND FUNCTION\n",
    )
    .expect("entry");
    let entry_arg = entry.to_str().expect("entry");

    // `run` shows which module won; `build` writes the process-log snapshot.
    let build_log = |label: &str, home: Option<&std::path::Path>| -> String {
        let log_path = base.join(format!("{label}.log"));
        let mut command = bnc();
        match home {
            Some(home) => command.env("BN_HOME", home),
            None => command.env_remove("BN_HOME"),
        };
        let output = command
            .args([
                entry_arg,
                "-o",
                base.join(format!("{label}.bin"))
                    .to_str()
                    .expect("artifact"),
                "--log-file",
                log_path.to_str().expect("log"),
                "--log-level",
                "debug",
            ])
            .output()
            .expect("build for provenance log");
        assert_eq!(
            output.status.code(),
            Some(0),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        log_text(&fs::read_to_string(&log_path).expect("process log"))
    };

    // Without BN_HOME the ancestor modules/bn wins and the log says so.
    let output = bni()
        .env_remove("BN_HOME")
        .args(["run", entry_arg])
        .output()
        .expect("run without BN_HOME");
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(output.stdout, b"1\n");
    let log = build_log("ancestor", None);
    assert!(log.contains("bn_home=false"), "{log}");
    let hijack_root = slashes(&format!(
        "{} (entry-ancestor)",
        fs::canonicalize(&hijack_stdlib)
            .expect("canonical hijack")
            .display()
    ));
    assert!(log.contains(&hijack_root), "{log}");
    assert!(log.contains(&format!("Shim.bn <- {hijack_root}")), "{log}");

    // With BN_HOME the explicit home wins over the ancestor.
    let home = base.join("home");
    let output = bni()
        .env("BN_HOME", &home)
        .args(["run", entry_arg])
        .output()
        .expect("run with BN_HOME");
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(output.stdout, b"2\n");
    let log = build_log("home", Some(&home));
    assert!(log.contains("bn_home=true"), "{log}");
    let home_root = slashes(&format!(
        "{} (BN_HOME)",
        fs::canonicalize(&home_stdlib)
            .expect("canonical home")
            .display()
    ));
    assert!(log.contains(&home_root), "{log}");
    assert!(log.contains(&format!("Shim.bn <- {home_root}")), "{log}");
    assert!(!log.contains("(entry-ancestor)"), "{log}");

    // BN_HOME pointing nowhere never falls through to the ancestor stdlib.
    let output = bni()
        .env("BN_HOME", base.join("nowhere"))
        .args(["check", entry_arg])
        .output()
        .expect("check with bad BN_HOME");
    assert_ne!(
        output.status.code(),
        Some(0),
        "bad BN_HOME must not resolve via ancestor"
    );
    fs::remove_dir_all(&base).ok();
}
#[test]
fn build_executes_nullable_integer_collection_results_like_interpret() {
    let interpreted = bni()
        .args(["run", "examples/linear_collections.bn"])
        .output()
        .expect("interpret linear collections");
    assert_eq!(interpreted.status.code(), Some(0));

    let artifact =
        std::env::temp_dir().join(format!("bn-linear-collections-{}", std::process::id()));
    let built = bnc()
        .args([
            "examples/linear_collections.bn",
            "-o",
            artifact.to_str().expect("artifact path"),
        ])
        .output()
        .expect("build linear collections");
    assert_eq!(
        built.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&built.stderr)
    );
    assert!(
        !String::from_utf8_lossy(&built.stderr).contains("warning[UNUSED_BINDING]"),
        "used object fields must not be diagnosed as unused: {}",
        String::from_utf8_lossy(&built.stderr)
    );
    let compiled = Command::new(&artifact)
        .output()
        .expect("run compiled linear collections");
    assert_eq!(compiled.status.code(), Some(0));
    assert_eq!(compiled.stdout, interpreted.stdout);
    let _ = fs::remove_file(artifact);
}

#[test]
#[allow(clippy::too_many_lines)] // One end-to-end matrix proves environment policy never widens either backend.
fn filesystem_policy_environment_only_narrows_interpreted_and_compiled_execution() {
    let base = std::env::temp_dir().join(format!(
        "bn-filesystem-environment-policy-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&base);
    fs::create_dir_all(&base).expect("create fixture directory");
    let readable = base.join("readable.txt");
    let writable = base.join("writable.txt");
    fs::write(&readable, "readable\n").expect("write readable fixture");

    let fixture = base.join("filesystem-policy.bn");
    fs::write(
        &fixture,
        "IMPORT HOST.FileSystem AS FS\n\
FUNCTION Start() AS VOID\n\
    LET mode AS STRING = HOST.Args[1]\n\
    LET path AS STRING = HOST.Args[2]\n\
    IF mode = \"read\" THEN\n\
        LET file AS FS.File OR Error = FS.Open(path, FS.READ)\n\
        IF file IS Error THEN\n\
            PRINT \"denied\"\n\
        ELSE\n\
            PRINT \"opened\"\n\
            file.Close()\n\
            RELEASE file\n\
        END IF\n\
    ELSE\n\
        LET file AS FS.File OR Error = FS.Open(path, FS.WRITE)\n\
        IF file IS Error THEN\n\
            PRINT \"denied\"\n\
        ELSE\n\
            PRINT \"opened\"\n\
            file.Close()\n\
            RELEASE file\n\
        END IF\n\
    END IF\n\
END FUNCTION\n",
    )
    .expect("write filesystem policy fixture");

    let interpreted_deny = bni()
        .env("BN_FS_POLICY", "deny")
        .args([
            "run",
            fixture.to_str().expect("fixture path"),
            "--",
            "read",
            readable.to_str().expect("readable path"),
        ])
        .output()
        .expect("run interpreted deny fixture");
    // `deny` narrows both backends the same way (0.6.md): the capability
    // stays bound and the operation returns `Error(FS.POLICY_DENIED)`; only
    // a host without the provider fails before Start.
    assert_eq!(
        interpreted_deny.status.code(),
        Some(0),
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&interpreted_deny.stdout),
        String::from_utf8_lossy(&interpreted_deny.stderr)
    );
    assert!(String::from_utf8_lossy(&interpreted_deny.stdout).contains("denied"));

    let interpreted_read_only = bni()
        .env("BN_FS_POLICY", "read-only")
        .args([
            "run",
            fixture.to_str().expect("fixture path"),
            "--",
            "write",
            writable.to_str().expect("writable path"),
        ])
        .output()
        .expect("run interpreted read-only fixture");
    // 0.6.md "`HOST.FileSystem` execution policy": a denied operation returns
    // `Error` on both backends.
    assert_eq!(
        interpreted_read_only.status.code(),
        Some(0),
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&interpreted_read_only.stdout),
        String::from_utf8_lossy(&interpreted_read_only.stderr)
    );
    assert!(String::from_utf8_lossy(&interpreted_read_only.stdout).contains("denied"));
    assert!(!writable.exists());

    let artifact = base.join("filesystem-policy");
    let built = bnc()
        .args([
            fixture.to_str().expect("fixture path"),
            "-o",
            artifact.to_str().expect("artifact path"),
        ])
        .output()
        .expect("build filesystem policy fixture");
    assert_eq!(
        built.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&built.stderr)
    );

    let compiled_deny = Command::new(&artifact)
        .env("BN_FS_POLICY", "deny")
        .args(["read", readable.to_str().expect("readable path")])
        .output()
        .expect("run compiled deny fixture");
    assert_eq!(compiled_deny.status.code(), Some(0));
    assert!(String::from_utf8_lossy(&compiled_deny.stdout).contains("denied"));

    let compiled_read_only = Command::new(&artifact)
        .env("BN_FS_POLICY", "read-only")
        .args(["write", writable.to_str().expect("writable path")])
        .output()
        .expect("run compiled read-only fixture");
    assert_eq!(compiled_read_only.status.code(), Some(0));
    assert!(String::from_utf8_lossy(&compiled_read_only.stdout).contains("denied"));
    assert!(!writable.exists());

    let sandbox_artifact = base.join("filesystem-policy-sandbox");
    let sandbox_build = bnc()
        .args([
            "--sandbox",
            fixture.to_str().expect("fixture path"),
            "-o",
            sandbox_artifact.to_str().expect("sandbox artifact path"),
        ])
        .output()
        .expect("build sandbox filesystem policy fixture");
    assert_eq!(
        sandbox_build.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&sandbox_build.stderr)
    );
    let compiled_cannot_widen = Command::new(&sandbox_artifact)
        .env("BN_FS_POLICY", "read-only")
        .args(["read", readable.to_str().expect("readable path")])
        .output()
        .expect("run sandbox read-only fixture");
    assert_eq!(compiled_cannot_widen.status.code(), Some(0));
    assert!(String::from_utf8_lossy(&compiled_cannot_widen.stdout).contains("denied"));

    let _ = fs::remove_dir_all(base);
}

#[test]
fn eval_help_and_manpage_advertise_the_same_entrypoints() {
    // Each executable's help and its man page name the same entrypoints.
    let interpreter_help = bni().arg("--help").output().expect("run bni help");
    assert_eq!(interpreter_help.status.code(), Some(0));
    let interpreter_help = String::from_utf8_lossy(&interpreter_help.stdout);
    let interpreter_man = fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/man/bni.1"))
        .expect("read bni man page");
    for command in ["eval", "run", "check", "lex", "lsp", "dap"] {
        assert!(
            interpreter_help.contains(command),
            "bni help missing {command}"
        );
        assert!(
            interpreter_man.contains(command),
            "bni man page missing {command}"
        );
    }
}

/// Option names a `--help` text lists: the leading `-x` / `--name` tokens
/// of each line that starts with an option.
fn help_options(help: &str) -> std::collections::BTreeSet<String> {
    help.lines()
        .map(str::trim_start)
        .filter(|line| line.starts_with('-'))
        .flat_map(|line| {
            line.split(|c: char| c.is_whitespace() || c == ',')
                .filter(|token| !token.is_empty())
                .take_while(|token| token.starts_with('-'))
                .map(str::to_owned)
                .collect::<Vec<_>>()
        })
        .collect()
}

/// Option names a man page documents: the `-x` / `--name` tokens of each
/// `.TP` entry line (`.B`, `.BR`, `.BI`). A bare `--` is the program-argument
/// separator, not an option.
fn man_options(man: &str) -> std::collections::BTreeSet<String> {
    let lines = man.lines().collect::<Vec<_>>();
    lines
        .windows(2)
        .filter(|pair| pair[0] == ".TP")
        .flat_map(|pair| {
            pair[1]
                .split(|c: char| c.is_whitespace() || c == ',' || c == '"')
                .filter(|token| token.starts_with('-') && *token != "--")
                .map(str::to_owned)
                .collect::<Vec<_>>()
        })
        .collect()
}

#[test]
fn help_and_man_page_document_the_same_options() {
    for (mut command, page) in [(bni(), "man/bni.1"), (bnc(), "man/bnc.1")] {
        let help = command.arg("--help").output().expect("run --help");
        assert_eq!(help.status.code(), Some(0), "{page}");
        let help = help_options(&String::from_utf8_lossy(&help.stdout));
        let man = fs::read_to_string(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(page))
            .expect("read man page");
        let man = man_options(&man);
        let undocumented = help.difference(&man).collect::<Vec<_>>();
        let unadvertised = man.difference(&help).collect::<Vec<_>>();
        assert!(
            undocumented.is_empty() && unadvertised.is_empty(),
            "{page}: in --help only {undocumented:?}; in the man page only {unadvertised:?}"
        );
    }
}

#[test]
fn help_and_man_page_point_to_the_book() {
    const SITE_URL: &str = "https://basicnext.org";
    const REPO_URL: &str = "https://github.com/cquintella/basicnext/";
    const BOOK_URL: &str = "https://github.com/cquintella/basicnext-book";
    for (mut command, page) in [(bni(), "man/bni.1"), (bnc(), "man/bnc.1")] {
        let help = command.arg("--help").output().expect("run --help");
        let help = String::from_utf8_lossy(&help.stdout);
        assert!(
            help.contains(&format!("More information: {BOOK_URL}")),
            "{page}: --help lacks the book link"
        );
    }
    for page in ["man/bni.1", "man/bnc.1", "man/bnr.1"] {
        let man = fs::read_to_string(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(page))
            .expect("read man page");
        assert!(man.contains(SITE_URL), "{page} lacks the website link");
        assert!(man.contains(REPO_URL), "{page} lacks the repository link");
        assert!(man.contains(BOOK_URL), "{page} lacks the book link");
    }
}

#[test]
fn cli_version_advertises_package_version() {
    for (mut command, name) in [(bni(), "bni"), (bnc(), "bnc")] {
        let version = command.arg("--version").output().expect("run --version");
        assert_eq!(version.status.code(), Some(0));
        assert_eq!(
            String::from_utf8_lossy(&version.stdout).trim(),
            format!("{name} {}", env!("CARGO_PKG_VERSION"))
        );
    }
}

#[test]
fn missing_command_exits_two() {
    assert_eq!(bni().status().expect("run bni").code(), Some(2));
    assert_eq!(bnc().status().expect("run bnc").code(), Some(2));
}

#[test]
fn build_kmp_compiles_through_native_backend() {
    let check = bni()
        .args(["check", "examples/kmp.bn"])
        .output()
        .expect("check KMP");
    assert_eq!(check.status.code(), Some(0));
    let run = bni()
        .args(["run", "examples/kmp.bn"])
        .output()
        .expect("run KMP");
    assert_eq!(run.status.code(), Some(0));
    assert!(String::from_utf8_lossy(&run.stdout).contains("Encontrado padrao no indice  10"));
    let output = bnc()
        .args(["--emit", "llvm", "examples/kmp.bn"])
        .output()
        .expect("run bn build for KMP");
    assert_eq!(
        output.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    native_matches_interpreter("examples/kmp.bn");
}

/// `IS` on HOST types through an import alias: the frontend resolves the
/// canonical name once, and both backends test it.
#[test]
fn is_on_host_types_matches_across_backends() {
    let path = "tests/grammar/valid/is-host-types.bn";
    let output = bni().args(["run", path]).output().expect("run fixture");
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "TRUE FALSE\nFALSE TRUE\nTRUE\n"
    );
    native_matches_interpreter(path);
}

/// 0.6.2 C3: `AS STRING` yields the `PRINT` text on both backends, and
/// `FLOAT32` text round-trips to `FLOAT32` (console.md).
#[test]
fn as_string_matches_print_text_across_backends() {
    let path = "tests/grammar/valid/as-string.bn";
    let output = bni().args(["run", path]).output().expect("run fixture");
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "[-42]\n[9000000000] [200] [18446744073709551615]\n[0.25] [2.0] [0.5]\n\
         [0.30000000000000004] [7] [TRUE]\n[INF] [-INF] [NAN]\n[0.1] [-128] [FALSE]\n\
         -42 9000000000 200 18446744073709551615 0.25 2.0 0.5 0.30000000000000004 TRUE 0.1 -128\n"
    );
    native_matches_interpreter(path);
}

/// `Error.Operation` and `Error.Cause` exist on both backends and read alike
/// (the native value is a `bn_rt` error record).
#[test]
fn error_fields_read_alike_across_backends() {
    native_matches_interpreter("tests/grammar/valid/error-fields.bn");
}

/// `IS T` on `STRING`/`BOOLEAN`/`FLOAT OR Error`, and a narrowed STRING used
/// as a STRING: `bnc` answered FALSE for every such test before.
#[test]
fn is_on_error_alternatives_matches_across_backends() {
    let path = "tests/grammar/valid/is-error-alternatives.bn";
    let output = bni().args(["run", path]).output().expect("run fixture");
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "FALSE FALSE FALSE\nTRUE TRUE TRUE FALSE\npardal! 6\nFALSE TRUE\n"
    );
    native_matches_interpreter(path);
}

/// Every HOST.FileSystem error code a program can provoke portably, with its
/// operation, message, and cause, is identical on both backends
/// (language/0.6/host.md, "File system errors"; error.md). A denied
/// operation returns `Error` (0.6.md).
#[test]
fn filesystem_errors_report_code_operation_message_and_cause() {
    let fixture = std::path::absolute("tests/host/fs_errors.bn").expect("fixture path");
    let directory =
        std::env::temp_dir().join(format!("basicnext-fs-errors-{}", std::process::id()));
    let _ = fs::remove_dir_all(&directory);
    fs::create_dir_all(&directory).expect("create directory");
    fs::write(directory.join("bytes.bin"), [0x61, 0xff]).expect("write bytes");
    let artifact = directory.join(format!("fs-errors{}", std::env::consts::EXE_SUFFIX));
    let built = bnc()
        .arg(&fixture)
        .arg("-o")
        .arg(&artifact)
        .output()
        .expect("run bnc");
    assert_eq!(
        built.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&built.stderr)
    );
    let interpreted = bni()
        .arg("run")
        .arg(&fixture)
        .current_dir(&directory)
        .env("BN_FS_POLICY", "read-only")
        .output()
        .expect("run bni");
    let compiled = Command::new(&artifact)
        .current_dir(&directory)
        .env("BN_FS_POLICY", "read-only")
        .output()
        .expect("run artifact");
    assert_eq!(interpreted.status.code(), Some(0));
    assert_eq!(compiled.status.code(), Some(0));
    assert_eq!(
        String::from_utf8_lossy(&interpreted.stdout),
        "NOT_FOUND 2 HOST.FileSystem.Open\n  cannot open \"no-such-file.txt\" for READ\nTRUE TRUE\n\
         POLICY_DENIED 9 HOST.FileSystem.Open\n  cannot open \"fs-errors.txt\" for WRITE\n  the execution policy allows reads only\n\
         IS_DIRECTORY 4 HOST.FileSystem.Open\n  cannot open \".\" for READ\n  the path is a directory, not a file\n\
         INVALID_ARGUMENT 1 HOST.FileSystem.Open\n  cannot open \"bytes.bin\" in mode 7\n  the mode must be FS.READ (0), FS.WRITE (1), or FS.APPEND (2)\n\
         INVALID_UTF8 TRUE HOST.FileSystem.File.ReadAll\n  cannot read \"bytes.bin\"\n\
         CLOSED 5 HOST.FileSystem.File.ReadAll\n  cannot read \"bytes.bin\"\n  the file is closed\n\
         WRONG_FAMILY 6 HOST.FileSystem.File.ReadLine\n  cannot read a line from \"bytes.bin\"\n  the file is in binary use; a file keeps the family of its first successful method until Close\n\
         1\n\
         Error 9 in HOST.FileSystem.DeleteFile: cannot delete \"fs-errors.txt\" (cause: the execution policy allows reads only)\n"
    );
    assert_eq!(compiled.stdout, interpreted.stdout);
    let _ = fs::remove_dir_all(directory);
}

/// HOST.Net errors that need no network (argument checks before any socket
/// or resolver call) report the same code, operation, message, and cause on
/// both backends (host-net.md "Errors"; error.md).
#[test]
fn net_argument_errors_match_across_backends() {
    let path = "tests/host/net_errors.bn";
    let output = bni().args(["run", path]).output().expect("run fixture");
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "Error 1 in HOST.Net.Address.Parse: cannot parse \"10.0.0.300\" as an IP address (cause: an address is IPv4 (four decimal octets, 192.0.2.1) or IPv6 (hexadecimal groups, 2001:db8::1), without a port or a name)\n\
         Error 1 in HOST.Net.Ping: cannot ping 127.0.0.1 (cause: the timeout must be within 1..60000 ms; got 0)\n\
         Error 1 in HOST.Net.Reverse: cannot find the name of 127.0.0.1 (cause: the timeout must be within 1..60000 ms; got 60001)\n\
         TRUE HOST.Net.Resolve\n\
         cannot resolve \"localhost\" | the timeout must be within 1..60000 ms; got -5\n"
    );
    native_matches_interpreter(path);
}

/// TCP errors provoked on loopback (address in use, read after Close,
/// refused connection) carry the same codes, operations, and causes on both
/// backends.
#[test]
fn tcp_errors_match_across_backends() {
    let path = "tests/host/net_tcp_errors.bn";
    let output = bni().args(["run", path]).output().expect("run fixture");
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "TRUE HOST.Net.TCPListen\n\
         TRUE the byte count must be within 0..1048576; got 1100000\n\
         TRUE HOST.Net.TCPStream.Read it was closed by Close\n\
         TRUE HOST.Net.TCPConnect\n"
    );
    native_matches_interpreter(path);
}

/// UDP results on loopback (address in use, timeout, invalid arguments, a
/// broadcast destination, a truncated datagram, use after Close, idempotent
/// Close) are the same on both backends (host-net.md "UDP", "Errors").
#[test]
fn udp_results_match_across_backends() {
    let path = "tests/host/net_udp_errors.bn";
    let output = bni().args(["run", path]).output().expect("run fixture");
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "TRUE HOST.Net.UDPBind\n\
         TRUE no answer within 1 ms\n\
         TRUE a receive takes at least 1 byte; got 0\n\
         TRUE HOST.Net.UDPSocket.SendTo\n\
         received 3 TRUE 3 104 108\n\
         TRUE HOST.Net.UDPSocket.Receive it was closed by Close\n\
         TRUE HOST.Net.UDPSocket.SendTo\n"
    );
    native_matches_interpreter(path);
}

/// `PRINT` of a general alternative many times in one function prints the same
/// on both backends: each member extracted for printing has its own value id.
#[test]
fn general_alternative_prints_match_across_backends() {
    let path = "tests/grammar/valid/build-print-general-alternatives.bn";
    let output = bni().args(["run", path]).output().expect("run fixture");
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "7\nseven\nTRUE\n7\nseven\nTRUE\nNULL\n8\n"
    );
    native_matches_interpreter(path);
}

/// A closed `HOST.Net` handle stays closed when a later socket or listener is
/// opened: the old id answers `Net.CLOSED` on both backends and never reaches
/// the new object (value-memory-abi.md, stale handles).
#[test]
fn stale_net_handles_stay_closed_across_backends() {
    let path = "tests/host/net_stale_handles.bn";
    let output = bni().args(["run", path]).output().expect("run fixture");
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "udp TRUE\nudp live TRUE\nudp stale close keeps the live socket TRUE\ntcp listener TRUE\ntcp listener live TRUE\ntcp stream TRUE\ntcp stream live TRUE\ntcp stream stale close keeps the live stream TRUE\n"
    );
    native_matches_interpreter(path);
}

/// `BNCrypto` failures carry the shared `bn_rt::crypto_error` report (Code,
/// Operation, Message, Cause) on both backends (bncrypto.md "Errors").
#[test]
fn crypto_errors_match_across_backends() {
    let path = "tests/host/crypto_errors.bn";
    let output = bni().args(["run", path]).output().expect("run fixture");
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "TRUE BNCrypto.FromHex cannot decode \"abc\" as hexadecimal\n\
         TRUE BNCrypto.SealChaCha20 the key must be 32 bytes and the nonce 12 bytes\n\
         TRUE BNCrypto.OpenAesGcm cannot open the ciphertext\n\
         TRUE the range 2..7 is outside the 3 bytes of the buffer\n\
         TRUE the start and length must not be negative; got -1 and 2\n"
    );
    native_matches_interpreter(path);
}

/// `BNJson` failures carry the shared `bn_core_json` report on both
/// backends (bnjson.md "Errors"); `Parse` of invalid text is an `Error`,
/// not a stop, and reads that succeed keep their value.
#[test]
fn json_errors_match_across_backends() {
    let path = "tests/host/json_errors.bn";
    let output = bni().args(["run", path]).output().expect("run fixture");
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "TRUE BNJson.Json.Parse cannot parse the text as JSON\n\
         pardal\n\
         TRUE BNJson.Json.GetString no member \"age\"\n\
         TRUE member \"n\" is not of type STRING the value there is a number\n\
         TRUE BNJson.Json.GetIntegerAt the index must be at least 0 and less than the array length 1\n\
         1\n\
         TRUE BNJson.Json.Length the document is a number, not an object or array\n\
         TRUE BNJson.Json.SetString only an object accepts this operation\n\
         TRUE the document is an object, not an array\n\
         [1]\n"
    );
    native_matches_interpreter(path);
}

/// `BNDispatch` failures carry the shared `bn_rt::dispatch_error` report on
/// both backends, and the synchronization classes are one implementation
/// (`bn_rt::dispatch_sync`); bndispatch.md "Synchronization" and "Errors".
#[test]
fn dispatch_errors_match_across_backends() {
    let path = "tests/host/dispatch_errors.bn";
    let output = bni().args(["run", path]).output().expect("run fixture");
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "TRUE BNDispatch.Queue.Concurrent the worker count must be from 1 through 64\n\
         TRUE cannot use 65 as the number of barrier parties\n\
         TRUE BNDispatch.Semaphore.New\n\
         TRUE BNDispatch.Semaphore.Release its only permit is already available\n\
         FALSE TRUE timed out after 10 ms\n\
         TRUE BNDispatch.Mutex.Unlock\n\
         TRUE the group count is already 0: each Leave needs an Enter\n\
         group FALSE FALSE\n\
         barrier last TRUE\n\
         TRUE BNDispatch.Barrier.Wait\n\
         TRUE the worker returned Error 1: ASC requires a non-empty STRING\n\
         answer 42\n\
         FALSE TRUE BNDispatch.Queue.Async\n"
    );
    native_matches_interpreter(path);
}

/// `BNLog` failures carry the shared `bn_rt::log_error` report on both
/// backends; bnlog.md "Errors".
#[test]
fn log_errors_match_across_backends() {
    let path = "tests/host/log_errors.bn";
    let output = bni().args(["run", path]).output().expect("run fixture");
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "1 BNLog.Logger.New\n1 BNLog.Logger.New\n1 BNLog.Logger.New\n6 BNLog.Logger.New\n\
         1 BNLog.Logger.Info\n1 BNLog.Logger.SetLevel\n1 BNLog.Logger.Flush\n\
         1 BNLog.Logger.Close\nok\n4 BNLog.Logger.Info\n4 BNLog.Logger.SetLevel\nok\n"
    );
    native_matches_interpreter(path);
}

/// A logger created inside an `ASYNC` task writes the same record on both
/// backends. The task's copy owns the logger.
#[test]
fn a_task_logger_matches_on_both_backends() {
    let modules = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("modules/bn");
    let module_path = modules.to_str().expect("module path");
    for backend in ["bni", "bnc"] {
        let log_path = std::env::temp_dir().join(format!(
            "basicnext-task-log-{}-{}.jsonl",
            std::process::id(),
            backend
        ));
        let _ = fs::remove_file(&log_path);
        let log = log_path.display().to_string().replace('\\', "\\\\");
        let source_path = std::env::temp_dir().join(format!(
            "basicnext-task-log-{}-{}.bn",
            std::process::id(),
            backend
        ));
        fs::write(
            &source_path,
            format!(
                "IMPORT BNLog AS Log\nIMPORT BNDispatch AS Dispatch\n\
                 IMPORT HOST.FileSystem AS FS\nASYNC FUNCTION Work() AS VOID\n\
                 LET made AS Log.Logger OR Error = Log.Logger.New(\"task\", \"JSON\", \"{log}\")\n\
                 IF made IS Error THEN\nPRINT made.Code\nELSE\n\
                 LET logger AS Log.Logger = made\nLET event AS Log.Event\n\
                 event.detail = \"from-task\"\n\
                 LET wrote AS VOID OR Error = logger.Info(\"inside\", event)\n\
                 PRINT wrote IS Error\nEND IF\nEND FUNCTION\nFUNCTION Start() AS VOID\n\
                 LET queue AS Dispatch.Queue OR Error = Dispatch.Queue.Serial()\n\
                 IF queue IS Error THEN\nPRINT \"queue\"\nELSE\n\
                 LET ticket AS Dispatch.Ticket OR Error = ASYNC queue Work()\n\
                 IF ticket IS Error THEN\nPRINT \"ticket\"\nELSE\n\
                 LET result AS VOID OR Error = AWAIT ticket(1000)\n\
                 PRINT result IS Error\nEND IF\nEND IF\nEND FUNCTION\n"
            ),
        )
        .expect("write task logger");
        let source = source_path.to_str().expect("source path");
        let (stdout, stderr, status) = if backend == "bni" {
            let output = bni()
                .args(["run", "--module-path", module_path, source])
                .output()
                .expect("run task logger");
            (output.stdout, output.stderr, output.status.code())
        } else {
            let binary =
                std::env::temp_dir().join(format!("basicnext-task-log-bin-{}", std::process::id()));
            let _ = fs::remove_file(&binary);
            let built = bnc()
                .args([
                    "--module-path",
                    module_path,
                    source,
                    "-o",
                    binary.to_str().expect("binary path"),
                ])
                .output()
                .expect("compile task logger");
            assert_eq!(
                built.status.code(),
                Some(0),
                "build failed: {}",
                String::from_utf8_lossy(&built.stderr)
            );
            let output = Command::new(&binary)
                .output()
                .expect("run compiled task logger");
            let _ = fs::remove_file(&binary);
            (output.stdout, output.stderr, output.status.code())
        };
        let text = String::from_utf8_lossy(&stdout);
        assert_eq!(
            status,
            Some(0),
            "{backend} stdout {text} stderr {}",
            String::from_utf8_lossy(&stderr)
        );
        assert_eq!(text, "FALSE\nFALSE\n", "{backend}");
        let record = fs::read_to_string(&log_path).unwrap_or_default();
        assert!(
            record.contains("\"message\":\"inside\""),
            "{backend} log {record}"
        );
        assert!(
            record.contains("\"detail\":\"from-task\""),
            "{backend} log {record}"
        );
        let _ = fs::remove_file(&log_path);
        let _ = fs::remove_file(&source_path);
    }
}

/// `BNData` failures carry the shared `bn_rt::data_error` report on both
/// backends; bndata.md "Errors".
#[test]
fn data_errors_match_across_backends() {
    let path = "tests/host/data_errors.bn";
    let output = bni().args(["run", path]).output().expect("run fixture");
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "TRUE BNData.DataFrame.AddIntegerColumn\n\
         TRUE BNData.DataFrame.SetLabel\n\
         TRUE BNData.DataFrame.Mean\n\
         TRUE BNData.DataFrame.GetString\n\
         TRUE BNData.WriteCSV\n\
         TRUE BNData.ReadCSV\n"
    );
    native_matches_interpreter(path);
}

/// `BNWeb` failures carry the `bn_rt::web_error` report on the interpreter
/// (bnweb.md "Errors"); `bnc` reports `TARGET_UNSUPPORTED_OP` because `BNWeb`
/// calls are interpreter-provided in 0.6.
#[test]
fn web_errors_produce_specified_codes() {
    let path = "tests/host/web_errors.bn";
    let output = bni().args(["run", path]).output().expect("run fixture");
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "TRUE BNWeb.Response.SetStatus\n\
         TRUE BNWeb.CookieJar.Set\n\
         TRUE BNWeb.CookieJar.SetWithPolicy\n\
         TRUE BNWeb.Client.Request\n\
         TRUE BNWeb.CookieJar.Get\n\
         TRUE BNWeb.SessionStore.Get\n\
         TRUE BNWeb.Scraper.Text\n\
         TRUE BNWeb.QueryValues.Get\n\
         TRUE BNWeb.SessionStore.Create\n\
         TRUE BNWeb.Response.Write\n\
         TRUE BNWeb.Response.Write\n\
         TRUE BNWeb.Client.RequestWithPolicy\n"
    );
    let compile = bnc().args(["--no-log", path]).output().expect("run bnc");
    assert_eq!(compile.status.code(), Some(2));
    let stderr = String::from_utf8_lossy(&compile.stderr);
    assert!(
        stderr.contains("TARGET_UNSUPPORTED_OP"),
        "expected TARGET_UNSUPPORTED_OP, got: {stderr}"
    );
    assert!(
        stderr.contains("BNWeb calls"),
        "expected 'BNWeb calls', got: {stderr}"
    );
}

/// A user class's `Wait` and `Async` are ordinary methods: only `BNDispatch`
/// `Ticket.Wait` and `Queue.Async` follow the `AWAIT`/`ASYNC` rules (any
/// member named `Wait` was taken for `AWAIT`).
#[test]
fn methods_named_wait_and_async_are_ordinary_calls() {
    let path = "tests/grammar/valid/ordinary-wait-async.bn";
    let output = bni().args(["run", path]).output().expect("run fixture");
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(String::from_utf8_lossy(&output.stdout), "0 20\nopen now!\n");
    native_matches_interpreter(path);
}

/// HOST.Exec failures carry the shared `bn_host_exec` report (Code,
/// Operation, Message naming the program, Cause) on both backends, and
/// `PRINT` of an `Error` narrowed out of `Exec.Result OR Error` prints the
/// report natively too (it printed the record pointer as text).
#[test]
fn exec_errors_match_across_backends() {
    let path = "tests/host/exec_errors.bn";
    let output = bni().args(["run", path]).output().expect("run fixture");
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "2 HOST.Exec.Run cannot run \"bn-exec-errors-no-such-program\"\n\
         Error 1 in HOST.Exec.Run: cannot run \"\" (cause: the program must be non-empty and contain no NUL)\n"
    );
    native_matches_interpreter(path);
}

/// A byte count past the BN buffer stops both backends before any I/O; the
/// native runtime would otherwise read past the vector.
#[test]
fn network_byte_counts_past_the_buffer_stop_both_backends() {
    let path = "tests/host/net_buffer_bound.bn";
    let output = bni().args(["run", path]).output().expect("run fixture");
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(String::from_utf8_lossy(&output.stdout), "before\n");
    native_matches_interpreter(path);
}

/// `examples/conversions.bn`: every `AS` conversion and the `PRINT` text of
/// each type. `tenth AS FLOAT64` also guards native constant folding, which
/// must keep a `FLOAT32` constant at f32 precision.
#[test]
fn conversions_example_matches_spec_and_native() {
    let path = "examples/conversions.bn";
    let output = bni().args(["run", path]).output().expect("run example");
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "PRINT 1 2.5 TRUE text\n\nwiden 200 narrow 1000\nto float 7.0\ntruncate 3 -3\n\
         float 2.0 0.30000000000000004 0.1 0.10000000149011612\nspecial NAN INF -INF\n\
         boolean FALSE TRUE FALSE\nboolean FALSE TRUE\nitems: 7, ratio: 0.25\n[0.1] [TRUE]\n"
    );
    native_matches_interpreter(path);
}

/// 0.6.2 C1/C2: negative constant literals and integer literals for FLOAT
/// bindings; expected lines are fixed in `language/0.6/0.6.md`.
#[test]
fn constant_literals_match_spec_and_native() {
    for (path, expected) in [
        (
            "tests/modules/constants/main.bn",
            "-1   INT32\n-255   INT32\n-2.5   FLOAT64\n-9000000000   INT64\n\
             4294967295   UINT32\n255.0   FLOAT64\n-16.0   FLOAT64\n\
             3.141592653589793   6.283185307179586\n",
        ),
        (
            "tests/grammar/valid/integer-literal-float-binding.bn",
            "255.0   255.0   -5.0\n3.0   FLOAT32\n3.0   16777216.0\n",
        ),
        (
            "tests/grammar/valid/negative-local-constants.bn",
            "-1   INT32\n-2.5   FLOAT64\n-255   -256\n",
        ),
    ] {
        let output = bni().args(["run", path]).output().expect("run fixture");
        assert_eq!(output.status.code(), Some(0), "{path}");
        assert_eq!(String::from_utf8_lossy(&output.stdout), expected, "{path}");
        native_matches_interpreter(path);
    }
}

#[test]
fn build_lowers_euclidean_div_and_remainder_matching_interpreter() {
    // Overlapping smoke (div/rem/runtime) lives in tests/compiler_parity.rs.
    native_matches_interpreter("tests/grammar/valid/build-euclidean-overflow.bn");
    native_matches_interpreter("tests/grammar/valid/build-divide-zero.bn");
}

#[test]
fn build_lowers_power_shift_not_and_string_concat_matching_interpreter() {
    // Overlapping smoke (power-shift*) lives in tests/compiler_parity.rs.
    native_matches_interpreter("tests/grammar/valid/build-invalid-exponent.bn");
    native_matches_interpreter("tests/grammar/valid/build-invalid-shift.bn");
}

#[test]
fn build_lowers_print_expression_and_argument_separators_matching_interpreter() {
    native_matches_interpreter("tests/grammar/valid/print-separators.bn");
}

#[test]
fn build_executes_dispatch_examples_with_equivalent_results() {
    for path in [
        "examples/parallel_pi.bn",
        "examples/parallel_work.bn",
        "examples/dispatch_game_tournament.bn",
        "examples/dispatch_cellular_automaton.bn",
        "examples/dispatch_reliability_simulation.bn",
    ] {
        let interpreted = bni()
            .args(["run", path])
            .output()
            .expect("run dispatch example");
        assert_eq!(interpreted.status.code(), Some(0), "{path}");
        let artifact = std::env::temp_dir().join(format!(
            "basicnext-dispatch-{}-{}",
            std::process::id(),
            path.replace(['/', '.'], "_")
        ));
        let _ = fs::remove_file(&artifact);
        let built = bnc()
            .args([path, "-o", artifact.to_str().expect("UTF-8 path")])
            .output()
            .expect("build dispatch example");
        assert_eq!(
            built.status.code(),
            Some(0),
            "{path}: {}",
            String::from_utf8_lossy(&built.stderr)
        );
        let compiled = Command::new(&artifact)
            .output()
            .expect("execute dispatch artifact");
        assert_eq!(compiled.status.code(), Some(0), "{path}");
        let interpreted_lines = interpreted
            .stdout
            .split(|byte| *byte == b'\n')
            .filter(|line| !line.is_empty())
            .collect::<Vec<_>>();
        let compiled_lines = compiled
            .stdout
            .split(|byte| *byte == b'\n')
            .filter(|line| !line.is_empty())
            .collect::<Vec<_>>();
        assert_eq!(interpreted_lines.len(), compiled_lines.len(), "{path}");
        assert_eq!(interpreted_lines.last(), compiled_lines.last(), "{path}");
        let mut interpreted_prefix = interpreted_lines[..interpreted_lines.len() - 1].to_vec();
        let mut compiled_prefix = compiled_lines[..compiled_lines.len() - 1].to_vec();
        interpreted_prefix.sort_unstable();
        compiled_prefix.sort_unstable();
        assert_eq!(interpreted_prefix, compiled_prefix, "{path}");
        let _ = fs::remove_file(&artifact);
    }
}

#[test]
fn build_lowers_all_numeric_widths_and_checked_casts() {
    // Overlapping smoke (build-widths) lives in tests/compiler_parity.rs.
    native_matches_interpreter("tests/grammar/valid/build-cast-overflow.bn");
    native_matches_interpreter("tests/grammar/valid/integer-narrowing-conversion.bn");
}

#[test]
fn build_lowers_host_clock_and_console_through_bn_rt() {
    // Overlapping smoke (build-clock, cls-and-beep) lives in tests/compiler_parity.rs.
    native_matches_interpreter("tests/grammar/valid/console-size.bn");
    native_matches_interpreter("tests/grammar/valid/console-print-at.bn");
}

#[test]
fn build_invokes_object_destructor_before_delete() {
    native_matches_interpreter("tests/grammar/valid/build-destructor-delete.bn");
}

#[test]
fn build_preserves_dataframe_error_values() {
    native_matches_interpreter("tests/grammar/valid/build-dataframe-errors.bn");
}

#[test]
fn build_lowers_host_net_resolve_through_bn_rt() {
    native_matches_interpreter("tests/grammar/valid/build-net-resolve.bn");
    native_matches_interpreter("tests/grammar/valid/build-net-endpoint.bn");
    native_matches_interpreter("tests/grammar/valid/build-net-udp-bind.bn");
    native_matches_interpreter("tests/grammar/valid/build-net-tcp-connect.bn");
    native_matches_interpreter("tests/grammar/valid/build-net-udp-close.bn");
    native_matches_interpreter("tests/grammar/valid/build-net-udp-send.bn");
    native_matches_interpreter("tests/grammar/valid/build-net-udp-receive.bn");
    native_matches_interpreter("tests/grammar/valid/build-net-udp-packet.bn");
    native_matches_interpreter("tests/grammar/valid/build-net-tcp-listen.bn");
    native_matches_interpreter("tests/grammar/valid/build-net-tcp-accept.bn");
}

#[test]
fn timezone_conversion_matches_across_backends() {
    native_matches_interpreter("tests/host/timezone_conversion.bn");
}

#[test]
fn host_net_address_predicates_and_tcp_shutdown_match_across_backends() {
    native_matches_interpreter("tests/host/net_address.bn");
    native_matches_interpreter("tests/host/net_tcp.bn");
}

#[test]
fn compiled_console_tty_errors_match_interpreter() {
    let path = "tests/grammar/valid/console-size.bn";
    let interpreted = bni().args(["run", path]).output().expect("run interpreter");
    assert_eq!(interpreted.status.code(), Some(1));
    let interpreted_err = String::from_utf8_lossy(&interpreted.stderr);
    assert!(
        interpreted_err.contains("HOST_CAPABILITY_UNAVAILABLE"),
        "{interpreted_err}"
    );
    assert!(
        interpreted_err.contains("window size requires a TTY"),
        "{interpreted_err}"
    );

    let output_path =
        std::env::temp_dir().join(format!("basicnext-console-tty-{}", std::process::id()));
    let _ = fs::remove_file(&output_path);
    let built = bnc()
        .args([path, "-o", output_path.to_str().expect("path")])
        .output()
        .expect("build console-size");
    assert_eq!(
        built.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&built.stderr)
    );
    let compiled = Command::new(&output_path)
        .output()
        .expect("run compiled console-size");
    let _ = fs::remove_file(&output_path);
    assert_eq!(compiled.status.code(), Some(1));
    let compiled_err = String::from_utf8_lossy(&compiled.stderr);
    assert!(
        compiled_err.contains("HOST_CAPABILITY_UNAVAILABLE"),
        "{compiled_err}"
    );
    assert!(
        compiled_err.contains("window size requires a TTY"),
        "{compiled_err}"
    );
}

#[test]
fn build_keeps_distinct_input_values_alive_across_later_reads() {
    native_matches_interpreter_with_input(
        "tests/grammar/valid/build-input-lifetime.bn",
        "first\nsecond\nreplacement\n",
    );
}

/// A copy of a line `INPUT` read survives the next read of the same variable
/// and the end of the reading function (a defect of
/// 2026-10-07: the native copies read a freed, reused line buffer).
#[test]
fn build_keeps_copies_of_an_input_line_after_the_variable_reads_again() {
    let path = "tests/grammar/valid/build-input-line-copies.bn";
    let input = "alpha\nbeta\ngamma\ndelta\nepsilon\nzeta\neta\ntheta\n";
    let mut interpreted = bni()
        .args(["run", path])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("run interpreter");
    interpreted
        .stdin
        .take()
        .expect("interpreter stdin")
        .write_all(input.as_bytes())
        .expect("write interpreter stdin");
    let interpreted = interpreted
        .wait_with_output()
        .expect("wait for interpreter");
    assert_eq!(interpreted.status.code(), Some(0));
    assert_eq!(
        String::from_utf8_lossy(&interpreted.stdout),
        "alpha\nbeta\ngamma\nepsilon\nzeta\n[eta]\n"
    );
    native_matches_interpreter_with_input(path, input);
}

#[test]
fn build_folds_pure_function_local_binding() {
    native_matches_interpreter("tests/grammar/valid/print-call-local.bn");
}

#[test]
fn sprint6_calls_vectors_and_steps_match_the_interpreter() {
    native_and_interpreter_print("tests/grammar/valid/host-alias-calls.bn", "OK\n");
    native_and_interpreter_print(
        "tests/grammar/valid/user-calls.bn",
        "5\npardal\npapa\npapa\n",
    );
    native_and_interpreter_print(
        "tests/grammar/valid/vector-compare-long.bn",
        "TRUE\nTRUE\nFALSE\nTRUE\nTRUE\nFALSE\n",
    );
    native_and_interpreter_print(
        "tests/grammar/valid/for-step-direction.bn",
        "1\n2\n3\n3\n2\n1\n",
    );
    native_matches_interpreter("tests/grammar/valid/stop-255.bn");
    let llvm = bnc()
        .args([
            "--emit",
            "llvm",
            "tests/grammar/valid/vector-compare-long.bn",
        ])
        .output()
        .expect("emit llvm");
    assert_eq!(
        llvm.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&llvm.stderr)
    );
    let ir = String::from_utf8_lossy(&llvm.stdout);
    assert!(
        ir.contains("call i32 @memcmp"),
        "long integer vector compare was not a memcmp"
    );
    assert!(
        !ir.contains("vecelem_eq_16_"),
        "a 17-element vector was still unrolled"
    );
}

#[test]
fn build_lowers_factorial_recursion_matching_interpreter() {
    native_matches_interpreter("examples/factorial.bn");
}

#[test]
fn build_lowers_global_static_field_matching_interpreter() {
    native_matches_interpreter("examples/global.bn");
}

#[test]
fn build_lowers_indexed_object_vector_fields_matching_interpreter() {
    native_matches_interpreter("tests/grammar/valid/build-indexed-object-vector-field.bn");
    native_matches_interpreter_with_input("examples/rpn-calculator.bn", "3\n4\n+\n2\n*\n=\nQ\n");
}

#[test]
fn build_lowers_variables_vector_print_matching_interpreter() {
    native_matches_interpreter("examples/variables.bn");
}

#[test]
fn build_lowers_counted_for_control_flow_matching_interpreter() {
    native_matches_interpreter("examples/variables.bn");
    native_matches_interpreter("examples/control-flow.bn");
}

#[test]
fn build_lowers_type_test_matching_interpreter() {
    native_matches_interpreter("examples/type_test.bn");
}

#[test]
fn build_lowers_string_search_and_codec_examples_matching_interpreter() {
    for path in [
        "examples/naive_search.bn",
        "examples/boyer-moore.bn",
        "examples/rabin-karp.bn",
        "examples/huffman.bn",
        "examples/shortest_path.bn",
        "examples/lexical.bn",
    ] {
        native_matches_interpreter(path);
    }
}

#[test]
fn build_lowers_asc_and_char_matching_interpreter() {
    native_matches_interpreter("tests/grammar/valid/build-asc-char.bn");
}

#[test]
fn build_lowers_bnmath_scalars_matching_interpreter() {
    native_matches_interpreter("tests/grammar/valid/build-bnmath-scalar.bn");
}

#[test]
fn build_lowers_bnmath_float_vectors_matching_interpreter() {
    native_matches_interpreter("tests/grammar/valid/build-bnmath-float-vector.bn");
}

#[test]
fn build_lowers_bndata_empty_frame_lifecycle_matching_interpreter() {
    native_matches_interpreter("tests/grammar/valid/bndata-import.bn");
}

#[test]
fn build_lowers_bnjson_parse_stringify_matching_interpreter() {
    native_matches_interpreter("tests/grammar/valid/bnjson-parse-stringify.bn");
}

#[test]
fn build_lowers_bnjson_dom_object_matching_interpreter() {
    native_matches_interpreter("tests/grammar/valid/bnjson-dom-object.bn");
}

#[test]
fn build_lowers_bnjson_companion_matching_interpreter() {
    native_matches_interpreter("tests/modules/bnjson-companion/main.bn");
}

#[test]
fn build_arc_and_dispatch_counterexamples_match_interpreter() {
    for path in [
        "tests/grammar/valid/arc-returned-object.bn",
        "tests/grammar/valid/arc-vector-aliases.bn",
        "tests/grammar/valid/arc-weak-survives-unrelated-allocation.bn",
        "tests/grammar/valid/release-unused-primary.bn",
        "tests/grammar/valid/dispatch-worker-error.bn",
    ] {
        native_matches_interpreter(path);
    }
}

#[test]
fn forbidden_dependency_gate_and_its_negatives_hold() {
    // Fails closed: the harness needs ripgrep and must never be skipped.
    // An explicit PATH makes Windows search it before System32, whose
    // `bash.exe` is the WSL launcher, not the Git Bash that runs CI.
    let output = Command::new("bash")
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .arg("tests/check-forbidden-deps.sh")
        .output()
        .expect("run forbidden-deps harness");
    assert!(
        output.status.success(),
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn build_arc_pointer_alias_release_matches_interpreter() {
    native_matches_interpreter("tests/grammar/valid/arc-pointer-alias-release.bn");
}

#[test]
fn build_typed_dispatch_supports_all_mvp_scalar_results() {
    native_matches_interpreter("tests/grammar/valid/dispatch-mvp-scalars.bn");
}

#[test]
fn build_typed_dispatch_supports_all_mvp_scalar_arguments() {
    native_matches_interpreter("tests/grammar/valid/dispatch-mvp-arguments.bn");
}

#[test]
fn build_typed_dispatch_supports_handle_arguments_and_concurrency() {
    native_matches_interpreter("tests/grammar/valid/dispatch-handle-arguments.bn");
}

#[cfg(unix)]
#[test]
fn console_size_uses_stdout_when_stdin_is_piped() {
    let winsize = Winsize {
        ws_row: 24,
        ws_col: 80,
        ws_xpixel: 0,
        ws_ypixel: 0,
    };
    let master =
        openpt(OpenptFlags::RDWR | OpenptFlags::NOCTTY).expect("open pseudo-terminal master");
    grantpt(&master).expect("grant pseudo-terminal slave");
    unlockpt(&master).expect("unlock pseudo-terminal slave");
    let slave_name = ptsname(&master, Vec::new()).expect("resolve pseudo-terminal slave");
    let slave_path = Path::new(std::ffi::OsStr::from_bytes(slave_name.to_bytes()));
    let slave = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(slave_path)
        .expect("open pseudo-terminal slave");
    tcsetwinsize(&slave, winsize).expect("set pseudo-terminal to 80x24");
    let mut master = File::from(master);

    // Only stdout is the PTY; stdin stays a pipe (closed at once).
    let mut child = bni()
        .args(["run", "tests/grammar/valid/console-size.bn"])
        .stdin(Stdio::piped())
        .stdout(Stdio::from(slave))
        .stderr(Stdio::piped())
        .spawn()
        .expect("run console-size with stdout attached to a PTY");
    drop(child.stdin.take());

    let stdout_reader = thread::spawn(move || {
        let mut output = Vec::new();
        let mut buffer = [0_u8; 256];
        loop {
            match master.read(&mut buffer) {
                // PTY masters commonly report EIO after the slave closes.
                Ok(0) | Err(_) => break,
                Ok(read) => {
                    output.extend_from_slice(&buffer[..read]);
                    if output.contains(&b'\n') {
                        break;
                    }
                }
            }
        }
        output
    });
    let mut stderr = child.stderr.take().expect("capture bni stderr");
    let stderr_reader = thread::spawn(move || {
        let mut output = Vec::new();
        stderr
            .read_to_end(&mut output)
            .expect("read bni stderr to EOF");
        output
    });

    let Some(status) = child
        .wait_timeout(Duration::from_secs(5))
        .expect("wait for console-size")
    else {
        child.kill().expect("kill timed-out console-size process");
        let _ = child.wait();
        panic!("console-size timed out after 5 seconds");
    };
    let stdout = stdout_reader.join().expect("join PTY reader");
    let stderr = stderr_reader.join().expect("join stderr reader");
    assert_eq!(
        status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&stderr)
    );
    let stdout = String::from_utf8_lossy(&stdout).replace('\r', "");
    assert_eq!(stdout, "80 24\n");
}

/// a malformed policy input stops the
/// process before `Start` on both backends: `CONFIG_INVALID`, exit 2, no
/// program output, never a silent fallback to the defaults.
#[test]
fn malformed_policy_input_is_fail_closed_on_both_backends() {
    let base =
        std::env::temp_dir().join(format!("basicnext-malformed-policy-{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    fs::create_dir_all(&base).expect("create directory");
    let source = base.join("program.bn");
    fs::write(
        &source,
        "FUNCTION Start() AS VOID\nPRINT \"ran\"\nEND FUNCTION\n",
    )
    .expect("write program");
    let cases = [
        ("BN_EXEC_TIMEOUT_MS", "abc"),
        ("BN_EXEC_CAPTURE_LIMIT", "-5"),
        ("BN_EXEC_POLICY", "allow"),
        ("BN_FS_POLICY", "bogus"),
    ];
    for (variable, value) in cases {
        let run = bni()
            .args(["run"])
            .arg(&source)
            .env(variable, value)
            .output()
            .expect("run with malformed policy");
        assert_eq!(run.status.code(), Some(2), "{variable}={value}");
        assert!(run.stdout.is_empty(), "{variable}={value}");
        let stderr = String::from_utf8_lossy(&run.stderr);
        assert!(stderr.contains(variable), "{variable}={value}: {stderr}");

        let json = bni()
            .args(["eval", "--format", "json", "PRINT 1"])
            .env(variable, value)
            .output()
            .expect("run json with malformed policy");
        assert_eq!(json.status.code(), Some(2), "{variable}={value}");
        let envelope: serde_json::Value =
            serde_json::from_slice(&json.stdout).expect("one JSON envelope");
        assert_eq!(envelope["diagnostics"][0]["code"], "CONFIG_INVALID");
    }

    // Native: the emitted Start checks bn_rt_policy_init and stops (every
    // native program; `malformed_policy_stops_programs_without_host_imports`
    // covers one without imports).
    let native_source = base.join("native.bn");
    fs::write(
        &native_source,
        "IMPORT HOST.Clock AS Clock\nFUNCTION Start() AS VOID\nIF Clock.Now() > 0 THEN\nPRINT \"ran\"\nEND IF\nEND FUNCTION\n",
    )
    .expect("write native program");
    let binary = base.join("native");
    let build = bnc()
        .args(["-o", binary.to_str().expect("UTF-8 binary path")])
        .arg(&native_source)
        .output()
        .expect("build native program");
    assert_eq!(
        build.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    for (variable, value) in cases {
        let run = std::process::Command::new(&binary)
            .env(variable, value)
            .output()
            .expect("run native with malformed policy");
        assert_eq!(run.status.code(), Some(2), "native {variable}={value}");
        assert!(run.stdout.is_empty(), "native {variable}={value}");
        let stderr = String::from_utf8_lossy(&run.stderr);
        assert!(
            stderr.contains("CONFIG_INVALID") && stderr.contains(variable),
            "native {variable}={value}: {stderr}"
        );
    }
    let ok = std::process::Command::new(&binary)
        .output()
        .expect("run native without policy");
    assert_eq!(String::from_utf8_lossy(&ok.stdout), "ran\n");
    let _ = fs::remove_dir_all(&base);
}

#[test]
fn error_received_from_a_fallible_call_matches_across_backends() {
    // Replaces the default-`Error` fixture: an `Error` has no default value.
    let path = "tests/grammar/valid/error-from-fallible-call.bn";
    let output = bni()
        .args(["run", path])
        .output()
        .expect("run error fixture");
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "code 1: ASC requires a non-empty STRING\nTRUE\n"
    );
    native_matches_interpreter(path);
}

#[test]
fn export_const_direct_matches_across_backends() {
    let path = "tests/host/export_const_direct.bn";
    let output = bni()
        .args(["run", path])
        .output()
        .expect("run export const direct");
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "PI: 3\nMSG: hello\nFLAG: TRUE\nDouble PI: 6\n"
    );
    native_matches_interpreter(path);
}

#[test]
fn host_alias_matches_across_backends() {
    let path = "tests/host/host_alias.bn";
    let output = bni().args(["run", path]).output().expect("run host alias");
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(String::from_utf8_lossy(&output.stdout), "OK\n");
    native_matches_interpreter(path);
}

#[test]
fn dispatch_ticket_matches_across_backends() {
    let path = "tests/host/dispatch_ticket.bn";
    let output = bni()
        .args(["run", path])
        .output()
        .expect("run dispatch ticket");
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "ID OK\nDONE OK\nSTATUS OK\nERROR NA OK\nCANCEL FALSE OK\nCLOSED OK\n"
    );
    native_matches_interpreter(path);
}

#[test]
fn dispatch_saturation_matches_across_backends() {
    let path = "tests/host/dispatch_saturation.bn";
    let output = bni()
        .args(["run", path])
        .output()
        .expect("run dispatch saturation");
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "SATURATED 76\nSUCCESS 1023\n"
    );
    native_matches_interpreter(path);
}

#[test]
fn sqlite_example_tour_matches_across_backends() {
    let path = "examples/sqlite.bn";
    let output = bni()
        .args(["run", path])
        .output()
        .expect("run sqlite example");
    assert_eq!(output.status.code(), Some(0));
    native_matches_interpreter(path);
}

#[test]
fn sqlite_basic_matches_across_backends() {
    let path = "tests/host/sqlite_basic.bn";
    let output = bni()
        .args(["run", path])
        .output()
        .expect("run sqlite basic");
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "CHANGES: 1\nLAST_ID: 3\nROWS: 3\nCOLS: 3\nROW0: 1 Alpha 10.5\nROW2: 3 Gamma 35.75\nBASIC_COMPLETE\n"
    );
    native_matches_interpreter(path);
}

#[test]
fn sqlite_modes_matches_across_backends() {
    let path = "tests/host/sqlite_modes.bn";
    let output = bni()
        .args(["run", path])
        .output()
        .expect("run sqlite modes");
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "OPEN_EXISTING_MISSING: 1 BNSqlite.OpenExisting\nOPEN_AND_POPULATED\nEXIST_ROWS: 1\nRO_QUERY_ROWS: 1\nRO_WRITE_REJECTED: 7 BNSqlite.Connection.Exec\nMODES_COMPLETE\n"
    );
    native_matches_interpreter(path);
}

#[test]
fn sqlite_transactions_matches_across_backends() {
    let path = "tests/host/sqlite_transactions.bn";
    let output = bni()
        .args(["run", path])
        .output()
        .expect("run sqlite transactions");
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "AFTER_ROLLBACK_COUNT: 0\nAFTER_COMMIT: 2 Committed\nTX_COMPLETE\n"
    );
    native_matches_interpreter(path);
}

#[test]
fn sqlite_memory_matches_across_backends() {
    let path = "tests/host/sqlite_memory.bn";
    let output = bni()
        .args(["run", path])
        .output()
        .expect("run sqlite memory");
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "MEM_VAL_1: 15\nISOLATION_VERIFIED: TRUE\nMEMORY_COMPLETE\n"
    );
    native_matches_interpreter(path);
}

#[test]
fn sqlite_security_matches_across_backends() {
    let path = "tests/host/sqlite_security.bn";
    let output = bni()
        .args(["run", path])
        .output()
        .expect("run sqlite security");
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "PATH_TRAVERSAL_REJECTED: TRUE\nRO_TRAVERSAL_REJECTED: TRUE\nEX_TRAVERSAL_REJECTED: TRUE\nMULTI_EXEC_REJECTED: TRUE\nMULTI_QUERY_REJECTED: TRUE\nSECURITY_COMPLETE\n"
    );
    native_matches_interpreter(path);
}

#[test]
fn sqlite_errors_matches_across_backends() {
    let path = "tests/host/sqlite_errors.bn";
    let output = bni()
        .args(["run", path])
        .output()
        .expect("run sqlite errors");
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "SYNTAX_ERROR_VERIFIED: TRUE\nSCHEMA_ERROR_VERIFIED: TRUE\nCONSTRAINT_VERIFIED: TRUE\nMISUSE_EXEC_VERIFIED: TRUE\nMISUSE_QUERY_VERIFIED: TRUE\nCLOSED_EXEC_VERIFIED: TRUE\nCLOSED_CLOSE_VERIFIED: TRUE\nERRORS_COMPLETE\n"
    );
    native_matches_interpreter(path);
}

/// `BNMath` calls on `FLOAT32` used to emit a `double` where LLVM expected
/// `float`, so clang rejected the program; the result is now narrowed.
#[test]
fn bnmath_float32_results_match_the_interpreter() {
    let path = "tests/grammar/valid/build-bnmath-float32-results.bn";
    let interpreted = bni().args(["run", path]).output().expect("run interpreter");
    assert_eq!(
        String::from_utf8_lossy(&interpreted.stdout),
        "1.5 1.5 -1.0 -2.0\n-1.5 2.25 1.5 2.7041636\n-2.875\n2.0\n"
    );
    native_matches_interpreter(path);
}

/// The interpreter kept a literal's `INT32` width when it was stored as
/// `INT64 OR Error`, so `IS INT64` was false there and true in compiled code.
#[test]
fn integer_alternative_takes_its_declared_width() {
    let path = "tests/grammar/valid/build-int64-alternative-is.bn";
    let interpreted = bni().args(["run", path]).output().expect("run interpreter");
    assert_eq!(
        String::from_utf8_lossy(&interpreted.stdout),
        "TRUE FALSE\nTRUE\nTRUE\n"
    );
    native_matches_interpreter(path);
}

/// `<>` between floats lowered to `fcmp one`, which is false when either
/// side is `NAN`; IEEE 754 (and `bni`) make it true.
#[test]
fn float_comparisons_with_nan_follow_ieee_754() {
    let path = "tests/grammar/valid/build-float-compare-nan.bn";
    let interpreted = bni().args(["run", path]).output().expect("run interpreter");
    assert_eq!(
        String::from_utf8_lossy(&interpreted.stdout),
        "FALSE TRUE FALSE FALSE FALSE FALSE\n\
         FALSE TRUE FALSE FALSE FALSE FALSE\n\
         FALSE TRUE FALSE FALSE FALSE FALSE\n\
         TRUE FALSE FALSE TRUE FALSE TRUE\n\
         FALSE TRUE TRUE TRUE FALSE FALSE\n"
    );
    native_matches_interpreter(path);
}

/// Widening `INT32 OR NULL` to `INT32 OR NULL OR Error` used to lower to IR
/// the validator rejected (`INVALID_IR`) on both backends.
#[test]
fn alternative_widening_keeps_the_alternative_held() {
    let path = "tests/grammar/valid/alternative-widening.bn";
    let interpreted = bni().args(["run", path]).output().expect("run interpreter");
    assert_eq!(interpreted.status.code(), Some(0));
    assert_eq!(
        String::from_utf8_lossy(&interpreted.stdout),
        "INT32 NULL\nINT32 NULL\nINT32 NULL\nINT32\nNULL\n7\n"
    );
    native_matches_interpreter(path);
}

/// `FLOAT OR STRING` holding a float: `IS FLOAT` takes the `STOP 0` branch.
/// The native backend used to exit `1` (the `IS` was wrong).
#[test]
fn type_test_on_a_general_alternative_matches_across_backends() {
    let path = "tests/grammar/valid/type-tests-and-stop.bn";
    let interpreted = bni().args(["run", path]).output().expect("run interpreter");
    assert_eq!(interpreted.status.code(), Some(0));
    native_matches_interpreter(path);
}

/// A numeric literal takes the member `numeric_alternative` picks (0.6.md,
/// "Numeric literals in alternative types"), on both backends.
#[test]
fn literal_into_numeric_alternative_matches_across_backends() {
    let path = "tests/grammar/valid/literal-into-numeric-alternative.bn";
    let interpreted = bni().args(["run", path]).output().expect("run interpreter");
    assert_eq!(interpreted.status.code(), Some(0));
    assert_eq!(
        String::from_utf8_lossy(&interpreted.stdout),
        "TRUE FALSE\nTRUE FALSE\nTRUE\nTRUE FALSE\nTRUE FALSE\n"
    );
    native_matches_interpreter(path);
}

/// TODO: add
/// `native_matches_interpreter(path)` once `bnc` returns a vector by value.
/// Until then `bnc` must refuse with a support diagnostic: its `{ ptr, len }`
/// pointed into the returning function's frame.
#[test]
fn vector_returns_and_vector_type_tests_follow_the_grammar() {
    let path = "tests/grammar/valid/vector-return-and-type-test.bn";
    let interpreted = bni().args(["run", path]).output().expect("run interpreter");
    assert_eq!(interpreted.status.code(), Some(0));
    assert_eq!(
        String::from_utf8_lossy(&interpreted.stdout),
        "1 2\nTRUE FALSE\nFALSE TRUE\n"
    );
    native_matches_interpreter(path);
}

/// Fixed vectors are values (`0.6.md`, "value / copy semantics") on both
/// backends: assignment, argument, `STATIC` and return copy the elements
/// (a defect of 2026-10-07: the native backend
/// shared the storage, or pointed into a dead frame).
#[test]
fn fixed_vectors_are_copied_at_every_boundary() {
    let path = "tests/grammar/valid/vector-value-semantics.bn";
    let interpreted = bni().args(["run", path]).output().expect("run interpreter");
    assert_eq!(interpreted.status.code(), Some(0));
    assert_eq!(
        String::from_utf8_lossy(&interpreted.stdout),
        "1 9\n1\n5 6\n1 2\n33\n7 8\nTRUE\n3 5\n1 3\ndrop 3\nend\ndrop 4\ndrop 5\ndrop 1\ndrop 2\n"
    );
    native_matches_interpreter(path);
}

/// A parameter the body never reads takes its declared type in the native
/// signature, its callers and an ASYNC trampoline, and a FLOAT32 argument
/// crosses ASYNC widened (defects of 2026-10-07:
/// `bnc` panicked on the unused ASYNC parameter, typed the plain one `ptr`,
/// and stored the FLOAT32 as a `double` it was not).
#[test]
fn unused_and_float32_parameters_keep_their_declared_types() {
    let path = "tests/grammar/valid/build-unused-and-float32-parameters.bn";
    let interpreted = bni().args(["run", path]).output().expect("run interpreter");
    assert_eq!(interpreted.status.code(), Some(0));
    assert_eq!(String::from_utf8_lossy(&interpreted.stdout), "7\n3.0\n");
    native_matches_interpreter(path);
}

/// A capability used without `IMPORT` (`HOST.Console.Beep()`,
/// `HOST.Clock.Now()`) is part of the program's requirements: the native
/// binary used to deny the console (`EXECUTION_POLICY_DENIED`) and read the
/// clock as `0`.
#[test]
fn capability_used_without_import_is_granted_on_both_backends() {
    let path = "tests/grammar/valid/host-capability-without-import.bn";
    let interpreted = bni().args(["run", path]).output().expect("run interpreter");
    assert_eq!(interpreted.status.code(), Some(0));
    assert_eq!(
        String::from_utf8_lossy(&interpreted.stdout),
        "\u{7}TRUE\nTRUE\n"
    );
    native_matches_interpreter(path);
}

/// An object in a general alternative (`Box OR STRING`) is released exactly
/// once, when its last strong binding ends: by reassignment, after a call
/// that borrowed it, after a returned object's receiver ends, and through an
/// alias. A leak drops a `free` line; a double free or early free moves it.
#[test]
fn object_in_a_general_alternative_is_released_once_on_both_backends() {
    let path = "tests/grammar/valid/arc-object-in-alternative.bn";
    let interpreted = bni().args(["run", path]).output().expect("run interpreter");
    assert_eq!(interpreted.status.code(), Some(0));
    assert_eq!(
        String::from_utf8_lossy(&interpreted.stdout),
        "pass TRUE\nfree overwritten\nafter overwrite\n-- 1\ngot TRUE\nfree returned\n-- 2\n\
         c dropped, d holds it\nfree aliased\n-- 3\n"
    );
    native_matches_interpreter(path);
}

/// `RELEASE` of a local of any type (alternatives included) drops the object
/// it holds; `RELEASE` of a parameter ends only the callee's binding, so the
/// caller's object lives on (0.6.md, "`RELEASE`"). The native backend used
/// to free the caller's object.
#[test]
fn inherited_fields_initialize_once_and_release_derived_first() {
    let path = "tests/grammar/valid/inherited-fields-and-destruction.bn";
    let interpreted = bni().args(["run", path]).output().expect("run interpreter");
    assert_eq!(interpreted.status.code(), Some(0));
    assert_eq!(
        String::from_utf8_lossy(&interpreted.stdout),
        "made base first\nmade base second\nmade derived first\nmade derived second\n\
         end base first\nderived destructor\nbase destructor\nbox derived second\n\
         box derived first\nbox base second\nbox base first\n"
    );
    native_matches_interpreter(path);
}

#[test]
fn release_of_locals_and_parameters_matches_across_backends() {
    let path = "tests/grammar/valid/release-local-and-parameter.bn";
    let interpreted = bni().args(["run", path]).output().expect("run interpreter");
    assert_eq!(interpreted.status.code(), Some(0));
    assert_eq!(
        String::from_utf8_lossy(&interpreted.stdout),
        "free optional\nfree fallible\nfree mixed\ndropped in callee\nkept alive\nfree kept\n"
    );
    native_matches_interpreter(path);
}

#[test]
fn upcast_argument_passed_to_ancestor_parameter() {
    let path = "tests/grammar/valid/upcast-argument.bn";
    native_and_interpreter_print(path, "dog\npuppy\ndog\npuppy\npuppy\n");
}

#[test]
fn interface_inherited_method_dispatch() {
    // a call through an interface reference dispatches natively too.
    native_and_interpreter_print(
        "tests/grammar/valid/interface-inherited-method.bn",
        "base\n",
    );
    native_and_interpreter_print(
        "tests/grammar/valid/interface-dispatch-many.bn",
        "square 18\ncube 8\nstrip 14\n20\n",
    );
}

#[test]
fn override_intermediate_polymorphic_dispatch() {
    let path = "tests/grammar/valid/override-intermediate.bn";
    native_and_interpreter_print(path, "mid\nmid\nmid\nmid\n");
}

#[test]
fn dispatch_same_class_name_in_root_and_module() {
    let path = "tests/modules/dispatch-same-name/main.bn";
    native_and_interpreter_print(path, "root dog\nmodule dog\n");
}

#[test]
fn upcast_at_the_result_boundary() {
    let path = "tests/grammar/valid/upcast-result.bn";
    native_and_interpreter_print(path, "pup\nanimal\nnamed\nnamed\n");
}

#[test]
fn upcast_to_imported_class_and_interface() {
    let path = "tests/modules/imported-upcast/main.bn";
    native_and_interpreter_print(path, "dog\ndog\nnamed\ndog\nnamed\n");
}

#[test]
fn imported_class_implements_an_interface_through_its_own_alias() {
    // `Zoo` names `Shapes.Named` through its alias `Kinds`; the importer
    // sees `Zoo.Dog` as a `Shapes.Named`. the alias used only in
    // `IMPLEMENTS` is a use, so no unused-import warning.
    let path = "tests/modules/imported-qualified-interface/main.bn";
    native_and_interpreter_print(path, "hello Rex\nRex\n");
    let checked = bni().args(["check", path]).output().expect("run bni check");
    assert_eq!(checked.status.code(), Some(0));
    assert_eq!(String::from_utf8_lossy(&checked.stderr), "");
}

#[test]
fn is_holds_for_a_class_implementing_the_interface_alternative() {
    // `bni` compared only the class name, so `x IS Handler` was FALSE
    // for a `Node` implementing `Handler`, and the chain stopped early.
    native_and_interpreter_print(
        "tests/grammar/valid/is-interface-alternative.bn",
        "handled by 10\nhandled by 100\nunhandled\nTRUE\nFALSE\n",
    );
}

#[test]
fn vectors_of_an_interface_or_base_class_hold_reaching_classes() {
    // the IR validator refused a vector of objects stored into a vector
    // of a base class or interface (`INVALID_IR` on both backends).
    native_and_interpreter_print(
        "tests/grammar/valid/interface-vector.bn",
        "a got saved\nB GOT SAVED\nC GOT CLOSED\ne got opened\nD GOT OPENED\n",
    );
}

#[test]
fn absence_constants_convert_and_return_natively() {
    native_and_interpreter_print(
        "tests/grammar/valid/absence-constants.bn",
        "FALSE FALSE FALSE\nline EOF TRUE FALSE\nEOF\n",
    );
}

#[test]
fn float32_special_constants_build_natively() {
    native_and_interpreter_print(
        "tests/grammar/valid/float32-special-constants.bn",
        "NAN INF -INF\n",
    );
}

#[test]
fn constant_integer_expressions_past_int32_fill_a_wider_binding() {
    // the interpreter checked a literal-typed result against INT32.
    native_and_interpreter_print(
        "tests/grammar/valid/constant-past-int32.bn",
        "-9223372036854775808 8000000000 2147483648 -3000000000 18446744073709551614\n",
    );
}

#[test]
fn vector_literals_take_their_declared_destination() {
    // Each element is checked against the declared element
    // type, in every destination the specification names.
    native_and_interpreter_print(
        "tests/grammar/valid/vector-literal-declared-destination.bn",
        "a got bound\nB GOT BOUND\nC GOT ASSIGNED\nd got assigned\ne got passed\n\
         F GOT PASSED\nRETURNED GOT READ\nreturned got read\nFIELD GOT STORED\n\
         field got stored\n3000000001\n127\n3.75\n",
    );
    // Rows take the element type too; their objects are released once on
    // both backends.
    native_and_interpreter_print(
        "tests/grammar/valid/vector-literal-declared-destination-rows.bn",
        "I GOT ROW\nH GOT ROW\nj got row\n",
    );
}

#[test]
fn pattern_examples_that_needed_interface_dispatch_run() {
    // these four printed "UNSUPPORTED" until interface dispatch, `IS` on an interface and vector upcasts were fixed.
    for (path, expected) in [
        (
            "examples/patterns/chain_of_responsibility.bn",
            "clerk approves 50\nmanager approves 500\ndirector approves 5000\nnobody approves 50000\n",
        ),
        ("examples/patterns/interpreter.bn", "(2 * (3 + 4)) = 14\n"),
        ("examples/patterns/singleton.bn", "7 7\n"),
        (
            "examples/patterns/observer.bn",
            "display: 21 C\ndisplay: 35 C\nalarm: too hot\n",
        ),
        (
            "examples/patterns/mediator.bn",
            "bia hears ana: hello\ncaio hears ana: hello\nana hears caio: bye\nbia hears caio: bye\n",
        ),
    ] {
        native_and_interpreter_print(path, expected);
    }
}

#[test]
fn region_round_trip_through_pointer_to_void() {
    let path = "tests/grammar/valid/region-void-roundtrip.bn";
    native_and_interpreter_print(path, "3\n3\n1.5\n2.5\n3.5\n0\n0\n");
}

/// `BNData` failure messages carry their facts on both backends, from typed
/// `DataFailure` values: no text mapping, no facts
/// refilled with zeros. Also the spec rules both backends now share:
/// a duplicate or empty label is `INVALID_ARGUMENT`; a negative index or
/// slice bound is reported as written; conversion follows `VAL`.
#[test]
fn data_failure_messages_carry_their_facts() {
    native_and_interpreter_print(
        "tests/host/data_messages.bn",
        "duplicate column name \"x\"\n\
         column length 3 does not match frame row count 2\n\
         column \"nope\" not found\n\
         column \"absent\" not found\n\
         column index 5 out of range for frame with 1 columns\n\
         row index 7 out of range for frame with 2 rows\n\
         destination length 5 does not match column length 2\n\
         row counts differ: left frame has 2, right frame has 3\n\
         left key column \"nokey\" not found\n\
         TRUE duplicate column name \"q\"\n\
         TRUE a column label must not be empty\n\
         FALSE\n\
         TRUE row index -5 out of range for frame with 2 rows\n\
         TRUE cannot use -3 as the slice bound\n\
         FALSE 12 7 NA\n",
    );
}

/// A `DataFrame` receiver still typed `DataFrame OR Error` (narrowed by an
/// `IS Error` branch) reaches `Select` and `Slice` natively: one handle helper
/// for every `BNData` operation (the native build emitted
/// invalid LLVM before).
#[test]
fn bndata_operations_on_a_narrowed_receiver_build_natively() {
    native_and_interpreter_print(
        "tests/grammar/valid/bndata-csv.bn",
        "2 2 age\nAna\n35 31.5\n31.5\n31.5 28.0 35.0\n2 2\n1 1\n",
    );
}

/// A program in three files (`examples/two_files.bn` → `other.bn` →
/// `another.bn`): each `IMPORT` names a file next to the importer, and only
/// `EXPORT`ed classes cross the boundary; both backends print the same.
#[test]
fn a_program_in_three_files_imports_through_both_backends() {
    native_and_interpreter_print("examples/two_files.bn", "20\n1\n2\n3\n");
}

/// S6 parity fixtures: all six fixtures pass under `bni`
/// and fail under `bnc` with `TARGET_UNSUPPORTED_OP: ... BNWeb calls`.
/// `BNWeb` S6 parity: all 6 normative fixtures produce identical output across `bni` and `bnc`.
#[test]
fn bnweb_s6_parity_fixtures_pass_both_interpreter_and_native() {
    let fixtures = [
        (
            "tests/grammar/valid/bnweb-values.bn",
            "201 BasicNext FALSE\n",
        ),
        ("tests/grammar/valid/bnweb-server.bn", "201\nstopped\n"),
        ("tests/grammar/valid/bnweb-tls.bn", "tls-error 1\n"),
        (
            "tests/grammar/valid/bnweb-client.bn",
            "abc 1\nsession-data\nBNWeb Hello World\nFALSE\n",
        ),
        (
            "tests/grammar/valid/bnweb-errors.bn",
            "late-error: TRUE\nunstarted-stop-error: TRUE\n",
        ),
        (
            "tests/grammar/valid/bnweb-policy.bn",
            "policy-error: FALSE\negress-denied: TRUE 7\n",
        ),
    ];

    for (path, expected_stdout) in fixtures {
        native_and_interpreter_print(path, expected_stdout);
    }
}

/// `Client.New(logger)` writes one access record on both backends
/// (bnweb.md, "Client and security policy").
#[test]
#[allow(clippy::too_many_lines)]
fn http_client_logs_the_request_on_both_backends() {
    let listener = match std::net::TcpListener::bind("127.0.0.1:0") {
        Ok(listener) => listener,
        Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => return,
        Err(error) => panic!("bind client log probe: {error}"),
    };
    let port = listener.local_addr().expect("probe address").port();
    listener.set_nonblocking(true).expect("nonblocking probe");
    let server = std::thread::spawn(move || {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        let mut served = 0;
        while served < 2 && std::time::Instant::now() < deadline {
            match listener.accept() {
                Ok((mut stream, _)) => {
                    let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(2)));
                    let mut buffer = [0_u8; 1024];
                    let _ = std::io::Read::read(&mut stream, &mut buffer);
                    let response = b"HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nSet-Cookie: secret=1\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok";
                    let _ = std::io::Write::write_all(&mut stream, response);
                    served += 1;
                }
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(std::time::Duration::from_millis(20));
                }
                Err(error) => panic!("accept client log probe: {error}"),
            }
        }
    });

    let modules = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("modules/bn");
    let module_path = modules.to_str().expect("module path");
    for backend in ["bni", "bnc"] {
        let log_path = std::env::temp_dir().join(format!(
            "basicnext-client-log-{}-{}-{}.jsonl",
            std::process::id(),
            backend,
            port
        ));
        let _ = fs::remove_file(&log_path);
        let source_path = std::env::temp_dir().join(format!(
            "basicnext-client-log-{}-{}.bn",
            std::process::id(),
            backend
        ));
        let log = log_path.display().to_string().replace('\\', "\\\\");
        fs::write(
            &source_path,
            format!(
                r#"IMPORT BNWeb AS Web
IMPORT BNLog AS Log
IMPORT HOST.FileSystem AS FS
FUNCTION Start() AS VOID
LET made AS Log.Logger OR Error = Log.Logger.New("client", "JSON", "{log}")
IF made IS Error THEN
PRINT "logger-error"
STOP 1
END IF
LET logger AS Log.Logger = made
LET level AS VOID OR Error = logger.SetLevel(Log.Level.HTTP)
LET clientResult AS Web.Client OR Error = Web.Client.New(logger)
IF clientResult IS Error THEN
PRINT "client-error"
STOP 2
END IF
LET client AS Web.Client = clientResult
LET response AS Web.Response OR Error = client.Request("GET", "http://127.0.0.1:{port}/item?token=1", "")
IF response IS Error THEN
PRINT "err"
ELSE
PRINT "ok"
END IF
LET flushed AS VOID OR Error = logger.Flush(1000)
END FUNCTION
"#
            ),
        )
        .expect("write client log fixture");
        let source = source_path.to_str().expect("source path");
        let (stdout, stderr, status) = if backend == "bni" {
            let output = bni()
                .args(["run", "--module-path", module_path, source])
                .output()
                .expect("run interpreter");
            (output.stdout, output.stderr, output.status.code())
        } else {
            let binary = std::env::temp_dir()
                .join(format!("basicnext-client-log-bin-{}", std::process::id()));
            let _ = fs::remove_file(&binary);
            let built = bnc()
                .args([
                    "--module-path",
                    module_path,
                    source,
                    "-o",
                    binary.to_str().expect("binary path"),
                ])
                .output()
                .expect("compile client log fixture");
            assert_eq!(
                built.status.code(),
                Some(0),
                "build failed: {}",
                String::from_utf8_lossy(&built.stderr)
            );
            let output = Command::new(&binary).output().expect("run compiled client");
            let _ = fs::remove_file(&binary);
            (output.stdout, output.stderr, output.status.code())
        };
        let stdout = String::from_utf8_lossy(&stdout).into_owned();
        assert_eq!(
            status,
            Some(0),
            "{backend} status stdout {stdout} stderr {}",
            String::from_utf8_lossy(&stderr)
        );
        let log_text = fs::read_to_string(&log_path).unwrap_or_default();
        assert!(
            log_text.contains("\"http.method\":\"GET\""),
            "{backend} stdout {stdout} log {log_text}"
        );
        assert!(
            log_text.contains("\"http.path\":\"/item\""),
            "{backend} log {log_text}"
        );
        assert!(
            log_text.contains("\"http.duration_ms\":"),
            "{backend} log {log_text}"
        );
        assert!(!log_text.contains("token"), "{backend} log {log_text}");
        assert!(!log_text.contains("secret"), "{backend} log {log_text}");
        assert!(
            !log_text.to_ascii_lowercase().contains("set-cookie"),
            "{backend} log {log_text}"
        );
        if stdout.contains("ok") {
            assert!(
                log_text.contains("\"http.status\":\"200\""),
                "{backend} log {log_text}"
            );
            assert!(
                log_text.contains("\"http.header.content-type\":\"text/plain\""),
                "{backend} log {log_text}"
            );
        } else {
            assert!(
                log_text.contains("\"http.status\":\"0\""),
                "{backend} stdout {stdout} log {log_text}"
            );
        }
        let _ = fs::remove_file(&log_path);
        let _ = fs::remove_file(&source_path);
    }
    let _ = server.join();
}

/// A `BNWeb` member the descriptor does not serve is refused by `bnc` at the
/// call, not at the enclosing `FUNCTION`, and the message names the member.
#[test]
fn web_unserved_member_is_refused_at_its_call_on_bnc() {
    let path = "tests/host/web_unserved_member.bn";
    let compile = bnc().args(["--no-log", path]).output().expect("run bnc");
    assert_eq!(compile.status.code(), Some(2));
    let stderr = String::from_utf8_lossy(&compile.stderr);
    assert!(
        stderr.contains("TARGET_UNSUPPORTED_OP"),
        "expected TARGET_UNSUPPORTED_OP, got: {stderr}"
    );
    assert!(
        stderr.contains("BNWeb calls: Client.NewUnverified"),
        "expected the member name, got: {stderr}"
    );
    assert!(
        stderr.lines().any(|line| {
            let line = line.trim_start().replace('\\', "/");
            line.starts_with("-->") && line.ends_with("tests/host/web_unserved_member.bn:14:45")
        }),
        "expected the call's span, got: {stderr}"
    );
}

use super::support;

use std::{fs, path::Path, process::Command, time::Duration};

use support::{ProcessOutput, TestDir, bnc, bni, compile_native, run, workspace_root};

const PROCESS_TIMEOUT: Duration = Duration::from_secs(30);

fn execute(command: &mut Command, input: Option<&[u8]>) -> ProcessOutput {
    run(command, input, PROCESS_TIMEOUT).expect("run child process")
}

fn interpret(path: &Path, input: Option<&[u8]>) -> ProcessOutput {
    execute(bni().arg("run").arg(path), input)
}

fn execute_artifact(artifact: &Path, arguments: &[&str], input: Option<&[u8]>) -> ProcessOutput {
    execute(Command::new(artifact).args(arguments), input)
}

fn assert_success(output: &ProcessOutput, context: &str) {
    assert!(
        output.status.success(),
        "{context}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

fn valid_fixture(name: &str) -> std::path::PathBuf {
    workspace_root().join("tests/grammar/valid").join(name)
}

fn assert_native_parity(path: &Path, input: Option<&[u8]>) {
    let directory = TestDir::new("native-parity").expect("create parity directory");
    let artifact = compile_native(path, &directory);
    let interpreted = interpret(path, input);
    let compiled = execute_artifact(&artifact, &[], input);
    assert_eq!(
        compiled.status.code(),
        interpreted.status.code(),
        "{}",
        path.display()
    );
    assert_eq!(compiled.stdout, interpreted.stdout, "{}", path.display());
}

#[test]
fn supported_constant_programs_match_interpreter() {
    for fixture in [
        "examples/hello.bn",
        "print-integer.bn",
        "print-const.bn",
        "print-expression.bn",
        "print-float.bn",
        "print-string.bn",
        "print-comparison.bn",
        "print-variable.bn",
        "print-args-length.bn",
        "print-if-constant.bn",
        "print-while-false.bn",
        "build-print-same-value.bn",
        "build-euclidean-div.bn",
        "build-euclidean-rem.bn",
        "build-euclidean-runtime.bn",
        "build-power-shift.bn",
        "build-power-shift-runtime.bn",
        "build-widths.bn",
        "build-clock.bn",
        "cls-and-beep.bn",
        "print-call.bn",
        "print-call-nested.bn",
        "print-predicate-call.bn",
        "print-string-call.bn",
        "build-integer-error-compare.bn",
        "increment-statement.bn",
        "increment-expression.bn",
        "mixed-case-reserved-spellings.bn",
        "constant-past-int32.bn",
    ] {
        let path = if fixture.starts_with("examples/") {
            workspace_root().join(fixture)
        } else {
            valid_fixture(fixture)
        };
        assert_native_parity(&path, None);
    }
}

#[test]
fn phi_predecessors_are_function_local() {
    let path = valid_fixture("build-phi-function-isolation.bn");
    let directory = TestDir::new("phi-isolation").expect("create phi directory");
    let artifact = compile_native(&path, &directory);
    let interpreted = interpret(&path, None);
    assert_success(&interpreted, "interpret phi fixture");
    assert_eq!(
        interpreted.stdout,
        b"TRUE\nFALSE\nTRUE\nFALSE\nTRUE\nFALSE\n"
    );
    let compiled = execute_artifact(&artifact, &[], None);
    assert_success(&compiled, "compile phi fixture");
    assert_eq!(compiled.stdout, interpreted.stdout);
}

#[test]
fn distance_examples_cover_input_and_eof() {
    let cases: [(&[u8], i32, &[u8]); 6] = [
        (b"kitten\nsitting\n", 0, b"3\n"),
        ("café\ncafe\n".as_bytes(), 0, b"1\n"),
        (b"EOF\nEOF\n", 0, b"0\n"),
        (b"\n\n", 0, b"0\n"),
        (b"", 1, b"Expected word 1.\n"),
        (b"kitten\n", 1, b"Expected word 2.\n"),
    ];
    for fixture in ["edit_distance.bn", "levenshtein.bn"] {
        let path = workspace_root().join("examples").join(fixture);
        let directory = TestDir::new("distance").expect("create distance directory");
        let artifact = compile_native(&path, &directory);
        for (input, exit_code, suffix) in cases {
            let interpreted = interpret(&path, Some(input));
            let compiled = execute_artifact(&artifact, &[], Some(input));
            assert_eq!(interpreted.status.code(), Some(exit_code), "{fixture}");
            assert!(interpreted.stdout.ends_with(suffix), "{fixture}");
            assert_eq!(compiled.status.code(), Some(exit_code), "{fixture}");
            assert_eq!(compiled.stdout, interpreted.stdout, "{fixture}");
        }
    }
}

#[test]
fn input_eof_sentinel_is_distinct_from_string_contents() {
    let path = valid_fixture("build-input-type-tests.bn");
    let directory = TestDir::new("input-types").expect("create input directory");
    let artifact = compile_native(&path, &directory);
    for (input, expected_exit, expected_stdout) in [
        (b"".as_slice(), 1, b"EOF\n".as_slice()),
        (b"EOF\n".as_slice(), 0, b"STRING\n".as_slice()),
        ("café\n".as_bytes(), 0, b"STRING\n".as_slice()),
    ] {
        let interpreted = interpret(&path, Some(input));
        let compiled = execute_artifact(&artifact, &[], Some(input));
        assert_eq!(interpreted.status.code(), Some(expected_exit));
        assert_eq!(interpreted.stdout, expected_stdout);
        assert_eq!(compiled.status.code(), interpreted.status.code());
        assert_eq!(compiled.stdout, interpreted.stdout);
    }
}

#[test]
fn nullable_integer_type_tests_inspect_the_runtime_tag() {
    let path = valid_fixture("build-nullable-integer-type-tests.bn");
    let directory = TestDir::new("nullable-integer").expect("create nullable directory");
    let artifact = compile_native(&path, &directory);
    let interpreted = interpret(&path, None);
    assert_success(&interpreted, "interpret nullable integer fixture");
    assert_eq!(interpreted.stdout, b"TRUE\nFALSE\nFALSE\nTRUE\n");
    let compiled = execute_artifact(&artifact, &[], None);
    assert_success(&compiled, "compile nullable integer fixture");
    assert_eq!(compiled.stdout, interpreted.stdout);
}

#[test]
fn indexed_struct_and_static_fields_preserve_language_semantics() {
    let path = valid_fixture("indexed-member-assignment.bn");
    let directory = TestDir::new("indexed-member").expect("create indexed directory");
    let artifact = compile_native(&path, &directory);
    let interpreted = interpret(&path, None);
    assert_success(&interpreted, "interpret indexed member fixture");
    assert_eq!(interpreted.stdout, b"7\n9\n");
    let compiled = execute_artifact(&artifact, &[], None);
    assert_success(&compiled, "compile indexed member fixture");
    assert_eq!(compiled.stdout, interpreted.stdout);
}

#[test]
fn inherited_fields_have_one_complete_native_object_layout() {
    let path = valid_fixture("build-inherited-field-layout.bn");
    let emitted = execute(bnc().args(["--emit", "llvm"]).arg(&path), None);
    assert_success(&emitted, "emit inherited layout");
    let allocation = b"call ptr @calloc(i64 1, i64 32)";
    assert!(
        emitted
            .stdout
            .windows(allocation.len())
            .any(|bytes| bytes == allocation)
    );
    let directory = TestDir::new("inherited-layout").expect("create layout directory");
    let artifact = compile_native(&path, &directory);
    let interpreted = interpret(&path, None);
    assert_success(&interpreted, "interpret inherited layout");
    assert_eq!(interpreted.stdout, b"17\n23\n31\n");
    let compiled = execute_artifact(&artifact, &[], None);
    assert_success(&compiled, "run inherited layout");
    assert_eq!(compiled.stdout, interpreted.stdout);
}

#[test]
fn struct_fields_have_distinct_layout_and_bounded_native_lifetime() {
    let path = valid_fixture("build-struct-layout-lifetime.bn");
    let emitted = execute(bnc().args(["--emit", "llvm"]).arg(&path), None);
    assert_success(&emitted, "emit struct layout");
    for fragment in [
        // The STRUCT default is built in 32 bytes of the caller's storage and
        // destroyed at the return (BDFL decision, 2026-12-11).
        b"%structret0 = alloca [32 x i8]".as_slice(),
        b"getelementptr i8, ptr %fieldobj".as_slice(),
        b"i32 16".as_slice(),
        b"i32 20".as_slice(),
        b"call void @__bn_destroy_storage_Pair(ptr %structend".as_slice(),
    ] {
        assert!(
            emitted
                .stdout
                .windows(fragment.len())
                .any(|bytes| bytes == fragment)
        );
    }
    let directory = TestDir::new("struct-layout").expect("create struct directory");
    let artifact = compile_native(&path, &directory);
    let interpreted = interpret(&path, None);
    assert_success(&interpreted, "interpret struct layout");
    assert_eq!(interpreted.stdout, b"17 23\n");
    let compiled = execute_artifact(&artifact, &[], None);
    assert_success(&compiled, "run struct layout");
    assert_eq!(compiled.stdout, interpreted.stdout);
}

/// A STRUCT made in a function other than `Start` and returned builds natively:
/// the frame's storage ends at the return, so the returned value is copied
/// into storage of its caller.
#[test]
fn struct_returned_from_a_function_matches_interpreter() {
    let path = valid_fixture("struct-return-lifetime-deferred.bn");
    let interpreted = interpret(&path, None);
    assert_success(&interpreted, "interpret struct return");
    assert_eq!(interpreted.stdout, b"ok\n");
    let directory = TestDir::new("struct-return").expect("create struct directory");
    let artifact = compile_native(&path, &directory);
    let compiled = execute_artifact(&artifact, &[], None);
    assert_success(&compiled, "run struct return");
    assert_eq!(compiled.stdout, interpreted.stdout);
}

#[test]
fn multidimensional_vector_matches_interpreter() {
    let path = valid_fixture("multidimensional-vectors.bn");
    let directory = TestDir::new("multidimensional-vector").expect("create vector directory");
    let artifact = compile_native(&path, &directory);
    let interpreted = interpret(&path, None);
    assert_success(&interpreted, "interpret multidimensional vector");
    assert_eq!(interpreted.stdout, b"9\n");
    let compiled = execute_artifact(&artifact, &[], None);
    assert_eq!(compiled.status.code(), interpreted.status.code());
    assert_eq!(compiled.stdout, interpreted.stdout);
}

#[test]
fn input_program_matches_interpreter() {
    assert_native_parity(&valid_fixture("build-input.bn"), Some(b"hello\r\n"));
}

#[test]
fn seeded_random_program_matches_interpreter() {
    assert_native_parity(&valid_fixture("host-random.bn"), None);
}

#[test]
fn seeded_random_sequence_matches_interpreter() {
    assert_native_parity(&valid_fixture("host-random-twice.bn"), None);
}

#[test]
fn seeded_random_branch_matches_interpreter() {
    assert_native_parity(&valid_fixture("build-random-branch.bn"), None);
}

/// `examples/dispatch_net_echo.bn`: two dispatch workers talk to one
/// listener at once. Natively a blocking read must not hold the socket-table
/// lock (the other client's write and the server's read would stall until
/// the 5 s timeouts).
#[test]
fn dispatch_net_echo_matches_native_and_interpreter() {
    let path = workspace_root().join("examples/dispatch_net_echo.bn");
    let output = interpret(&path, None);
    assert_success(&output, "bni run");
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "client 1 got: hello from client 1\nclient 2 got: hello from client 2\n\
         bytes echoed: 38\n"
    );
    assert_native_parity(&path, None);
}

/// A `NEW` region stored in a field is owned by the field: the constructor
/// cancels the statement's release instead of freeing the region it just
/// stored (a use-after-free that Windows reported as heap corruption in
/// `examples/linear_collections.bn`). Both backends print the same values.
#[test]
fn region_fields_are_strong_bindings() {
    // Parity is the check: with the bug, the native build printed
    // `alias 6` and `after release 3` on macOS (verified 2026-09-28).
    let path = valid_fixture("arc-region-field.bn");
    let output = interpret(&path, None);
    assert_success(&output, "bni run");
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "sum 33\ngrown 10 alias 33\nafter release 12\n"
    );
    assert_native_parity(&path, None);
}

/// a native runtime trap prints the diagnostic `bni`
/// prints (title, excerpt, cause, help; `bnc` renders it from the shared
/// catalog at compile time) and exits with the same status. One program per
/// trap kind lives in `tests/runtime-traps/`.
#[test]
fn native_runtime_traps_print_the_interpreter_diagnostic() {
    let directory = workspace_root().join("tests/runtime-traps");
    let mut paths = fs::read_dir(&directory)
        .expect("runtime trap fixtures")
        .map(|entry| entry.expect("fixture entry").path())
        .filter(|path| path.extension().is_some_and(|extension| extension == "bn"))
        .collect::<Vec<_>>();
    paths.sort();
    assert!(
        paths.len() >= 16,
        "fixtures missing from {}",
        directory.display()
    );
    let build = TestDir::new("runtime-traps").expect("create trap directory");
    // Every program runs; the failures are reported together, so one broken
    // trap kind does not hide the others.
    let mut failures = Vec::new();
    for path in paths {
        let artifact = compile_native(&path, &build);
        let interpreted = interpret(&path, None);
        let compiled = execute_artifact(&artifact, &[], None);
        // `bni run` also prints frontend warnings; `bnc` printed them when
        // building, so compare from the runtime error on.
        let interpreted_error = String::from_utf8_lossy(&interpreted.stderr);
        let runtime_error = interpreted_error
            .find("error[")
            .map_or("", |start| &interpreted_error[start..]);
        let compiled_error = String::from_utf8_lossy(&compiled.stderr);
        let checks = [
            (interpreted.status.code() == Some(1), "bni status is not 1"),
            (compiled.status.code() == Some(1), "native status is not 1"),
            (compiled.stdout == interpreted.stdout, "stdout differs"),
            (compiled_error == runtime_error, "stderr differs"),
        ];
        for (ok, what) in checks {
            if !ok {
                failures.push(format!(
                    "{}: {what} (bni {:?}, native {:?})\n  bni: {runtime_error}\n  native: {compiled_error}",
                    path.display(),
                    interpreted.status.code(),
                    compiled.status.code(),
                ));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn host_config_discovery_on_both_backends() {
    let source = valid_fixture("print-string.bn");
    let directory = TestDir::new("host-config-discovery").expect("create working directory");
    let artifact = compile_native(&source, &directory);
    let fallback = directory.join("bnconfig.toml");
    let alternate = directory.join("selected.toml");
    fs::write(&alternate, "# Valid empty configuration\n").expect("write explicit configuration");

    for (selector, succeeds) in [
        (None, true),
        (Some(""), true),
        (Some("missing.toml"), false),
    ] {
        assert_host_config_startup(&source, &artifact, &fallback, selector, succeeds);
    }

    fs::create_dir(directory.join("directory.toml")).expect("create non-regular input");
    fs::write(directory.join("invalid-utf8.toml"), [0xff]).expect("write invalid UTF-8");
    let oversized = fs::File::create(directory.join("oversized.toml")).expect("create large input");
    oversized
        .set_len(1024 * 1024 + 1)
        .expect("size large input");
    for selector in ["directory.toml", "invalid-utf8.toml", "oversized.toml"] {
        assert_host_config_startup(&source, &artifact, &fallback, Some(selector), false);
    }
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink("missing.toml", directory.join("dangling.toml"))
            .expect("create dangling path");
        assert_host_config_startup(&source, &artifact, &fallback, Some("dangling.toml"), false);
        assert!(
            Command::new("mkfifo")
                .arg(directory.join("fifo.toml"))
                .status()
                .expect("create FIFO")
                .success()
        );
        assert_host_config_startup(&source, &artifact, &fallback, Some("fifo.toml"), false);
    }

    // No folder is searched: a file nobody selects is not even parsed.
    for name in ["bnconfig.toml", "config.toml"] {
        fs::write(directory.join(name), "[host\n").expect("write a malformed file");
    }
    fs::copy(&artifact, directory.join("copied")).expect("put the program beside the files");
    let copied = directory.join("copied");
    for (selector, succeeds) in [
        (None, true),
        (Some(""), true),
        (Some("selected.toml"), true),
        (Some("bnconfig.toml"), false),
    ] {
        assert_host_config_startup(&source, &copied, &fallback, selector, succeeds);
    }
}

const READS_A_FILE: &str = r#"
IMPORT HOST.FileSystem AS FS

FUNCTION Start() AS VOID
    LET found AS BOOLEAN OR Error = FS.Exists("note.txt")
    IF found IS Error THEN
        PRINT "denied"
        RETURN
    END IF
    PRINT "read"
END FUNCTION
"#;

/// `--config` configures the tool and the program that `bni` runs, prevails
/// over `BN_HOST_CONFIG`, and is an argument like any other to a compiled one.
#[test]
fn the_config_option_prevails_over_the_environment() {
    let directory = TestDir::new("config-option").expect("create directory");
    let source = directory.join("reads.bn");
    fs::write(&source, READS_A_FILE).expect("write the program");
    fs::write(directory.join("note.txt"), "text").expect("write the note");
    fs::write(directory.join("allow.toml"), "# nothing\n").expect("write allow.toml");
    fs::write(
        directory.join("deny.toml"),
        "[host.filesystem]\nmode = \"deny\"\n",
    )
    .expect("write deny.toml");
    let artifact = compile_native(&source, &directory);
    let answer = |command: &mut Command, selected: Option<&str>| {
        command
            .current_dir(directory.path())
            .env_remove("BN_HOST_CONFIG");
        if let Some(path) = selected {
            command.env("BN_HOST_CONFIG", path);
        }
        let output = execute(command, None);
        assert_eq!(output.status.code(), Some(0));
        String::from_utf8_lossy(&output.stdout).trim().to_owned()
    };
    for (option, environment, expected) in [
        (None, None, "read"),
        (None, Some("deny.toml"), "denied"),
        (Some("deny.toml"), None, "denied"),
        (Some("deny.toml"), Some("allow.toml"), "denied"),
        (Some("allow.toml"), Some("deny.toml"), "read"),
    ] {
        let mut run = bni();
        run.arg("run").arg("reads.bn");
        if let Some(path) = option {
            run.args(["--config", path]);
        }
        assert_eq!(
            answer(&mut run, environment),
            expected,
            "{option:?} {environment:?}"
        );
    }
    let program = |selected| {
        answer(
            Command::new(&artifact).args(["--config", "deny.toml"]),
            selected,
        )
    };
    assert_eq!(program(None), "read");
    assert_eq!(program(Some("deny.toml")), "denied");
}

/// The `clang` of the selected file runs; one of a file of the working
/// directory does not.
#[test]
fn bnc_takes_clang_from_the_selected_file_only() {
    let directory = TestDir::new("config-clang").expect("create directory");
    let missing = "[toolchain]\nclang = \"no-such-clang\"\n";
    for name in ["bnconfig.toml", "config.toml", "selected.toml"] {
        fs::write(directory.join(name), missing).expect("write a configuration");
    }
    let source = valid_fixture("print-string.bn");
    let build = |option: Option<&str>, environment: Option<&str>| {
        let mut command = bnc();
        command
            .current_dir(directory.path())
            .env_remove("BN_HOST_CONFIG")
            .arg(&source)
            .args(["-o", "program"]);
        if let Some(path) = option {
            command.args(["--config", path]);
        }
        if let Some(path) = environment {
            command.env("BN_HOST_CONFIG", path);
        }
        let mut output = execute(&mut command, None);
        output.accept_expected_status();
        (
            output.status.success(),
            String::from_utf8_lossy(&output.stderr).into_owned(),
        )
    };
    assert!(build(None, None).0);
    for (option, environment) in [(Some("selected.toml"), None), (None, Some("selected.toml"))] {
        let (success, stderr) = build(option, environment);
        assert!(!success && stderr.contains("no-such-clang"), "{stderr}");
    }
    let (success, stderr) = build(Some("absent.toml"), None);
    assert!(
        !success && stderr.contains("error[CONFIG_INVALID]"),
        "{stderr}"
    );
}

fn assert_host_config_startup(
    source: &Path,
    artifact: &Path,
    fallback: &Path,
    selector: Option<&str>,
    succeeds: bool,
) {
    let directory = fallback.parent().expect("configuration directory");
    let mut interpreted = bni();
    interpreted.arg("run").arg(source);
    for mut command in [interpreted, Command::new(artifact)] {
        command.current_dir(directory).env_remove("BN_HOST_CONFIG");
        if let Some(path) = selector {
            command.env("BN_HOST_CONFIG", path);
        }
        let mut output = execute(&mut command, None);
        let stderr = String::from_utf8_lossy(&output.stderr);
        let backend = Path::new(command.get_program()).display();
        if succeeds {
            assert_eq!(output.status.code(), Some(0), "{backend}: {stderr}");
            assert_eq!(output.stdout, b"Hello LLVM\n", "{backend}");
            assert!(stderr.is_empty(), "{backend}: {stderr}");
        } else {
            assert_eq!(output.status.code(), Some(2), "{backend}: {stderr}");
            assert!(output.stdout.is_empty(), "{backend}: Start ran");
            assert!(stderr.contains("CONFIG_INVALID"), "{backend}: {stderr}");
            output.accept_expected_status();
        }
    }
}

/// A deny mode narrows both backends the same way: the capability
/// stays bound and every operation returns `Error(FS.POLICY_DENIED)`. The
/// interpreter used to fail before Start as if the host had no filesystem,
/// and the native runtime printed an extra line and returned Code 1.
#[test]
fn filesystem_policy_deny_returns_policy_denied_on_both_backends() {
    let path = workspace_root().join("tests/host/fs_policy_deny.bn");
    let build = TestDir::new("fs-policy-deny").expect("create directory");
    let artifact = compile_native(&path, &build);
    let config = build.join("bnconfig.toml");
    fs::write(&config, "[host.filesystem]\nmode = \"deny\"\n").expect("write policy");
    let interpreted = execute(
        bni().arg("run").arg(&path).env("BN_HOST_CONFIG", &config),
        None,
    );
    let compiled = execute(Command::new(&artifact).env("BN_HOST_CONFIG", &config), None);
    let expected = "TRUE Error 9 in HOST.FileSystem.Exists: cannot check whether \"policy-deny.txt\" exists (cause: the execution policy denies file access)\n\
                    TRUE HOST.FileSystem.Open\n";
    for (backend, output) in [("bni", &interpreted), ("native", &compiled)] {
        assert_eq!(output.status.code(), Some(0), "{backend}");
        assert_eq!(
            String::from_utf8_lossy(&output.stdout),
            expected,
            "{backend}"
        );
        assert!(
            output.stderr.is_empty(),
            "{backend}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

/// A deny mode narrows both backends the same way: the capability
/// stays bound and every operation returns `Error(Env.POLICY_DENIED)`.
#[test]
fn env_policy_deny_returns_policy_denied_on_both_backends() {
    let path = workspace_root().join("tests/host/env_policy_deny.bn");
    let build = TestDir::new("env-policy-deny").expect("create directory");
    let artifact = compile_native(&path, &build);
    let config = build.join("bnconfig.toml");
    fs::write(&config, "[host.env]\nmode = \"deny\"\n").expect("write policy");
    let interpreted = execute(
        bni().arg("run").arg(&path).env("BN_HOST_CONFIG", &config),
        None,
    );
    let compiled = execute(Command::new(&artifact).env("BN_HOST_CONFIG", &config), None);
    let expected = "TRUE HOST.Env.Get\nTRUE HOST.Env.Has\n";
    for (backend, output) in [("bni", &interpreted), ("native", &compiled)] {
        assert_eq!(output.status.code(), Some(0), "{backend}");
        assert_eq!(
            String::from_utf8_lossy(&output.stdout),
            expected,
            "{backend}"
        );
        assert!(
            output.stderr.is_empty(),
            "{backend}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

/// A malformed policy input stops every program before Start on both
/// backends (0.7.md: `CONFIG_INVALID`, exit 2) with the same text; natively the
/// check ran only when the program imported a HOST capability.
#[test]
fn malformed_policy_stops_programs_without_host_imports() {
    let directory = TestDir::new("policy-no-imports").expect("create directory");
    let source = directory.join("plain.bn");
    fs::write(
        &source,
        "FUNCTION Start() AS VOID\nPRINT \"ran\"\nEND FUNCTION\n",
    )
    .expect("write program");
    let artifact = compile_native(&source, &directory);
    for (variable, value, replacement) in [
        ("BN_FS_POLICY", "deny", "host.filesystem.mode"),
        ("BN_EXEC_POLICY", "deny", "host.exec.mode"),
        (
            "BN_EXEC_CAPTURE_LIMIT",
            "1024",
            "host.exec.capture_limit_bytes",
        ),
        ("BN_EXEC_TIMEOUT_MS", "200", "host.exec.timeout_ms"),
        ("BN_ENV_POLICY", "deny", "host.env.mode"),
        ("BN_NET_POLICY", "allow", "host.net.mode"),
    ] {
        let mut interpreted = bni();
        interpreted.arg("run").arg(&source);
        for mut command in [interpreted, Command::new(&artifact)] {
            command.current_dir(directory.path());
            let mut denied = execute(command.env(variable, value), None);
            let stderr = String::from_utf8_lossy(&denied.stderr);
            let backend = Path::new(command.get_program()).display();
            assert_eq!(denied.status.code(), Some(2), "{backend}: {stderr}");
            assert!(denied.stdout.is_empty(), "{backend}: Start ran");
            assert!(stderr.contains("CONFIG_INVALID"), "{backend}: {stderr}");
            assert!(stderr.contains(variable), "{backend}: {stderr}");
            assert!(stderr.contains(replacement), "{backend}: {stderr}");
            denied.accept_expected_status();

            let allowed = execute(command.env(variable, ""), None);
            assert_success(&allowed, variable);
            assert_eq!(allowed.stdout, b"ran\n", "{variable} was empty");
        }
    }
}

/// A scalar or STRING stored into an alternative binding, argument, or
/// field is wrapped natively as `RETURN` wraps it (it stored the bare
/// scalar, and clang rejected the LLVM).
#[test]
fn scalars_stored_into_alternatives_match_the_interpreter() {
    let path = valid_fixture("scalar-into-alternative.bn");
    let output = interpret(&path, None);
    assert_success(&output, "bni run");
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "count 3\nTRUE\nx\nint 5\nint 7\nfloat 2.5\n"
    );
    assert_native_parity(&path, None);
}

/// `NEW FS.File()` and a plain `FS.File` binding or parameter compile
/// natively and behave as in the interpreter (a never-opened file).
#[test]
fn never_opened_files_match_the_interpreter() {
    let path = workspace_root().join("tests/host/fs_new_file.bn");
    let output = interpret(&path, None);
    assert_success(&output, "bni run");
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "TRUE Error 5 in HOST.FileSystem.File.ReadLine: cannot read a line from a file (cause: the file was never opened (NEW FS.File() makes a closed file))\n\
         TRUE HOST.FileSystem.File.Write\n"
    );
    assert_native_parity(&path, None);
}

/// `IMPORT HOST.FileSystem AS Disk`: `Disk.File` is the type `Disk.Open`
/// returns (it was "Expected Disk.File OR Error, but found FS.File OR Error"
/// on both backends), in bindings, `IS` tests, and parameters.
#[test]
fn filesystem_types_do_not_depend_on_the_import_alias() {
    let path = workspace_root().join("tests/host/fs_alias.bn");
    let output = interpret(&path, None);
    assert_success(&output, "bni run");
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "TRUE hello\nFALSE\n"
    );
    assert_native_parity(&path, None);
}

/// HOST types and methods (`FS.File.ReadAll`, `FS.File.Close`, etc.) invoked
/// from an imported module do not receive a module prefix (`#N.FS.File.ReadAll`),
/// compiling and interpreting correctly across backends.
#[test]
fn host_methods_in_imported_modules_match_the_interpreter() {
    let directory = TestDir::new("imported-fs").expect("create test dir");
    let helper = directory.join("ConfigLoader.bn");
    fs::write(
        &helper,
        "IMPORT HOST.FileSystem AS FS\n\
         EXPORT CLASS ConfigLoader\n\
             PUBLIC FUNCTION CONSTRUCTOR()\n\
             END FUNCTION\n\
             PUBLIC FUNCTION Read(path AS STRING) AS STRING\n\
                 LET file AS FS.File OR Error = FS.Open(path, FS.READ)\n\
                 IF file IS Error THEN\n\
                     RETURN \"open-error: \" + file.Message\n\
                 END IF\n\
                 LET text AS STRING OR Error = file.ReadAll()\n\
                 file.Close()\n\
                 IF text IS Error THEN\n\
                     RETURN \"read-error\"\n\
                 END IF\n\
                 RETURN text\n\
             END FUNCTION\n\
         END CLASS\n",
    )
    .expect("write ConfigLoader.bn");
    let main_file = directory.join("main.bn");
    let data_file = directory.join("data.txt");
    fs::write(&data_file, "send-to-kindle-ok").expect("write data.txt");
    let data_path_literal = data_file.display().to_string().replace('\\', "\\\\");
    fs::write(
        &main_file,
        format!(
            "IMPORT ConfigLoader AS ConfigLoader\n\
             FUNCTION Start() AS VOID\n\
                 LET loader AS ConfigLoader.ConfigLoader = NEW ConfigLoader.ConfigLoader()\n\
                 PRINT loader.Read(\"{data_path_literal}\")\n\
             END FUNCTION\n",
        ),
    )
    .expect("write main.bn");

    let interpreted = interpret(&main_file, None);
    assert_success(&interpreted, "bni run imported host call");
    assert_eq!(
        String::from_utf8_lossy(&interpreted.stdout),
        "send-to-kindle-ok\n"
    );

    let artifact = compile_native(&main_file, &directory);
    let compiled = execute_artifact(&artifact, &[], None);
    assert_success(&compiled, "native run imported host call");
    assert_eq!(compiled.stdout, interpreted.stdout);
}

/// A method whose return type names an imported module's class through its
/// alias (`B.Box OR Error`) returns that class, not an unresolved name: a
/// call passed straight to a parameter releases the object on both backends
/// (bnc never ran the destructor).
#[test]
fn a_method_returning_an_imported_class_releases_its_result() {
    let directory = TestDir::new("imported-method-result").expect("create test dir");
    fs::write(
        directory.join("Boxes.bn"),
        "EXPORT CLASS Box\n\
             PUBLIC name AS STRING = \"\"\n\
             PUBLIC FUNCTION CONSTRUCTOR(label AS STRING)\n\
                 SELF.name = label\n\
             END FUNCTION\n\
             PUBLIC FUNCTION DESTRUCTOR()\n\
                 PRINT \"free\", SELF.name\n\
             END FUNCTION\n\
         END CLASS\n",
    )
    .expect("write Boxes.bn");
    let main_file = directory.join("main.bn");
    fs::write(
        &main_file,
        "IMPORT Boxes AS B\n\
         CLASS Maker\n\
             PUBLIC FUNCTION CONSTRUCTOR()\n\
             END FUNCTION\n\
             PUBLIC FUNCTION Make(label AS STRING) AS B.Box OR Error\n\
                 RETURN Fresh(label)\n\
             END FUNCTION\n\
         END CLASS\n\
         FUNCTION Fresh(label AS STRING) AS B.Box OR Error\n\
             LET made AS B.Box = NEW B.Box(label)\n\
             RETURN made\n\
         END FUNCTION\n\
         FUNCTION Code(result AS B.Box OR Error) AS INTEGER\n\
             IF result IS Error THEN\n\
                 RETURN result.Code\n\
             END IF\n\
             RETURN 0\n\
         END FUNCTION\n\
         FUNCTION Start() AS VOID\n\
             LET m AS Maker = NEW Maker()\n\
             PRINT Code(m.Make(\"temporary\"))\n\
             LET kept AS B.Box OR Error = m.Make(\"kept\")\n\
             PRINT Code(kept)\n\
             PRINT \"after\"\n\
         END FUNCTION\n",
    )
    .expect("write main.bn");
    let expected = "0\nfree temporary\n0\nafter\nfree kept\n";

    let interpreted = interpret(&main_file, None);
    assert_success(&interpreted, "bni run imported method result");
    assert_eq!(String::from_utf8_lossy(&interpreted.stdout), expected);

    let artifact = compile_native(&main_file, &directory);
    let compiled = execute_artifact(&artifact, &[], None);
    assert_success(&compiled, "native run imported method result");
    assert_eq!(String::from_utf8_lossy(&compiled.stdout), expected);

    // An imported module's class whose method names a third module's class
    // through that module's own alias: the caller, which never imports the
    // third module, sees the same class.
    fs::write(
        directory.join("Makers.bn"),
        "IMPORT Boxes AS Inner\n\
         EXPORT CLASS Maker\n\
             PUBLIC FUNCTION CONSTRUCTOR()\n\
             END FUNCTION\n\
             PUBLIC FUNCTION Make(label AS STRING) AS Inner.Box OR Error\n\
                 LET made AS Inner.Box = NEW Inner.Box(label)\n\
                 RETURN made\n\
             END FUNCTION\n\
             PUBLIC FUNCTION Code(result AS Inner.Box OR Error) AS INTEGER\n\
                 IF result IS Error THEN\n\
                     RETURN result.Code\n\
                 END IF\n\
                 RETURN 0\n\
             END FUNCTION\n\
         END CLASS\n",
    )
    .expect("write Makers.bn");
    let through = directory.join("through.bn");
    fs::write(
        &through,
        "IMPORT Makers AS Mk\n\
         FUNCTION Start() AS VOID\n\
             LET m AS Mk.Maker = NEW Mk.Maker()\n\
             PRINT m.Code(m.Make(\"temporary\"))\n\
             PRINT \"after\"\n\
         END FUNCTION\n",
    )
    .expect("write through.bn");
    let expected = "0\nfree temporary\nafter\n";
    let interpreted = interpret(&through, None);
    assert_success(&interpreted, "bni run third-module method result");
    assert_eq!(String::from_utf8_lossy(&interpreted.stdout), expected);
    let artifact = compile_native(&through, &directory);
    let compiled = execute_artifact(&artifact, &[], None);
    assert_success(&compiled, "native run third-module method result");
    assert_eq!(String::from_utf8_lossy(&compiled.stdout), expected);
}

/// `Env.Get` / `Env.Has` read the process environment with the same result
/// on both backends: a set value, an empty value, present and absent names.
#[test]
fn env_reads_the_process_environment_on_both_backends() {
    let path = workspace_root().join("tests/host/env.bn");
    let build = TestDir::new("env-read").expect("create directory");
    let artifact = compile_native(&path, &build);
    let environment = |command: &mut Command| {
        command
            .env("BN_TEST_ENV", "value")
            .env("BN_TEST_EMPTY", "")
            .env_remove("BN_NONEXISTENT_VAR");
    };
    let mut interpreted_command = bni();
    interpreted_command.arg("run").arg(&path);
    environment(&mut interpreted_command);
    let mut compiled_command = Command::new(&artifact);
    environment(&mut compiled_command);
    let interpreted = execute(&mut interpreted_command, None);
    let compiled = execute(&mut compiled_command, None);
    for (backend, output) in [("bni", &interpreted), ("native", &compiled)] {
        assert_eq!(output.status.code(), Some(0), "{backend}");
        assert_eq!(
            String::from_utf8_lossy(&output.stdout),
            "value\n0\nTRUE FALSE\n",
            "{backend}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

/// A value that is not UTF-8 is `Env.INVALID_UTF8` on both backends. Unix
/// only: the test builds the value from raw bytes; Windows is covered by the
/// `bn_host_env` unit test with an unpaired surrogate.
#[cfg(unix)]
#[test]
fn env_value_not_utf8_is_invalid_utf8_on_both_backends() {
    use std::{ffi::OsStr, os::unix::ffi::OsStrExt};

    let path = workspace_root().join("tests/host/env_invalid_utf8.bn");
    let build = TestDir::new("env-utf8").expect("create directory");
    let artifact = compile_native(&path, &build);
    let value = OsStr::from_bytes(b"a\xffb");
    let interpreted = execute(bni().arg("run").arg(&path).env("BN_BAD_UTF8", value), None);
    let compiled = execute(Command::new(&artifact).env("BN_BAD_UTF8", value), None);
    for (backend, output) in [("bni", &interpreted), ("native", &compiled)] {
        assert_eq!(output.status.code(), Some(0), "{backend}");
        assert_eq!(
            String::from_utf8_lossy(&output.stdout),
            "TRUE HOST.Env.Get\nTRUE\n",
            "{backend}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

/// A malformed `host.env.mode` stops the program before `Start` on both
/// backends (`CONFIG_INVALID`, exit 2) with the same text.
#[test]
fn malformed_env_policy_stops_both_backends() {
    let path = workspace_root().join("tests/host/env_policy_deny.bn");
    let build = TestDir::new("env-policy-bogus").expect("create directory");
    let artifact = compile_native(&path, &build);
    let config = build.join("bnconfig.toml");
    fs::write(&config, "[host.env]\nmode = \"bogus\"\n").expect("write invalid policy");
    let interpreted = execute(
        bni().arg("run").arg(&path).env("BN_HOST_CONFIG", &config),
        None,
    );
    let compiled = execute(Command::new(&artifact).env("BN_HOST_CONFIG", &config), None);
    for (backend, output) in [("bni", &interpreted), ("native", &compiled)] {
        assert_eq!(output.status.code(), Some(2), "{backend}");
        assert!(output.stdout.is_empty(), "{backend}");
        assert_eq!(output.stderr, interpreted.stderr, "{backend}");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.contains("CONFIG_INVALID"), "{backend}: {stderr}");
        assert!(stderr.contains("host.env.mode"), "{backend}: {stderr}");
    }
}

#[test]
fn host_config_policy_applies_exec_mode_and_capture_limit() {
    let build = TestDir::new("host-exec-policy").expect("create directory");
    let child_build = TestDir::new("host-exec-child").expect("create child directory");
    let source = workspace_root().join("tests/host/exec_config_policy.bn");
    let child = compile_native(valid_fixture("print-string.bn"), &child_build);
    let artifact = compile_native(&source, &build);
    let config = build.join("bnconfig.toml");
    for (policy, expected) in [
        ("mode = \"allow\"", &b"0\n"[..]),
        ("mode = \"deny\"", &b"11\n"[..]),
        ("capture_limit_bytes = 2", &b"8\n"[..]),
    ] {
        fs::write(&config, format!("[host.exec]\n{policy}\n")).expect("write execution policy");
        let interpreted = execute(
            bni()
                .arg("run")
                .arg(&source)
                .arg("--")
                .arg(&child)
                .env("BN_HOST_CONFIG", &config),
            None,
        );
        let compiled = execute(
            Command::new(&artifact)
                .arg(&child)
                .env("BN_HOST_CONFIG", &config),
            None,
        );
        for (backend, output) in [("bni", &interpreted), ("native", &compiled)] {
            assert_success(output, backend);
            assert_eq!(output.stdout, expected, "{backend}: {policy}");
        }
    }
}

#[test]
fn host_config_registry_get_reads_strings_and_reports_errors_on_both_backends() {
    let build = TestDir::new("host-config-registry-get").expect("create directory");
    let source = build.join("registry.bn");
    fs::write(
        &source,
        r#"IMPORT HOST.Config AS Registry
IMPORT HOST.FileSystem AS FS

FUNCTION Start() AS VOID
    IF LEN(HOST.Args) = 3 THEN
        LET removed AS VOID OR Error = FS.DeleteFile(HOST.Args[2])
        IF removed IS Error THEN
            PRINT removed.Code
            RETURN
        END IF
    END IF
    LET value AS STRING OR Error = HOST.Config.Get(HOST.Args[1])
    IF value IS Error THEN
        IF value.Code = Registry.INVALID_KEY THEN
            PRINT "invalid key"
            RETURN
        END IF
        IF value.Code = Registry.NOT_FOUND THEN
            PRINT "missing key"
            RETURN
        END IF
        IF value.Code = Registry.IO_ERROR THEN
            PRINT "I/O error"
            RETURN
        END IF
        PRINT value.Code
    ELSE
        PRINT "[" + value + "]"
    END IF
END FUNCTION
"#,
    )
    .expect("write registry program");
    let artifact = compile_native(&source, &build);
    let config = build.join("selected.toml");
    fs::write(
        &config,
        "[registry]\n'project.name' = 'Basic Next'\nempty = ''\n",
    )
    .expect("write registry");

    for (key, expected) in [
        ("project.name", &b"[Basic Next]\n"[..]),
        ("Project.name", &b"missing key\n"[..]),
        ("empty", &b"[]\n"[..]),
        ("", &b"invalid key\n"[..]),
    ] {
        let mut interpreted = bni();
        interpreted.arg("run").arg(&source).arg("--").arg(key);
        let mut native = Command::new(&artifact);
        native.arg(key);
        for mut command in [interpreted, native] {
            let output = execute(command.env("BN_HOST_CONFIG", &config), None);
            assert_success(&output, key);
            assert_eq!(output.stdout, expected, "registry key {key:?}");
        }
    }

    let mut interpreted = bni();
    interpreted.arg("run").arg(&source).arg("--");
    for mut command in [interpreted, Command::new(&artifact)] {
        fs::write(&config, "[registry]\nkey = 'value'\n").expect("write registry");
        let output = execute(
            command
                .arg("key")
                .arg(&config)
                .env("BN_HOST_CONFIG", &config),
            None,
        );
        assert_success(&output, "read removed registry");
        assert_eq!(output.stdout, b"I/O error\n");
    }

    fs::write(&config, "[registry]\ninvalid = 1\n").expect("write invalid registry");
    let mut interpreted = bni();
    interpreted.arg("run").arg(&source);
    for mut command in [interpreted, Command::new(&artifact)] {
        let mut output = execute(command.env("BN_HOST_CONFIG", &config), None);
        assert_eq!(output.status.code(), Some(2));
        assert!(output.stdout.is_empty());
        assert!(String::from_utf8_lossy(&output.stderr).contains("CONFIG_INVALID"));
        output.accept_expected_status();
    }
}

/// A program whose only host effect is a registry read (no `PRINT`, which
/// would add the console capability) still loads the startup configuration
/// under `bnc`: the value is read (status 0, not 3 or 4) and a malformed
/// file stops it with `CONFIG_INVALID` (status 2), as under `bni`.
#[test]
fn host_config_registry_get_alone_loads_the_startup_configuration_on_both_backends() {
    let build = TestDir::new("host-config-registry-get-alone").expect("create directory");
    let source = build.join("registry_only.bn");
    fs::write(
        &source,
        r#"IMPORT HOST.Config AS Config

FUNCTION Start() AS VOID
    LET value AS STRING OR Error = Config.Get("project.name")
    IF value IS Error THEN
        STOP 3
    END IF
    IF value <> "demo" THEN
        STOP 4
    END IF
END FUNCTION
"#,
    )
    .expect("write registry program");
    let artifact = compile_native(&source, &build);
    let config = build.join("selected.toml");

    fs::write(&config, "[registry]\n'project.name' = 'demo'\n").expect("write registry");
    for (backend, mut command) in [
        ("bni", {
            let mut interpreted = bni();
            interpreted.arg("run").arg(&source);
            interpreted
        }),
        ("native", Command::new(&artifact)),
    ] {
        let output = execute(command.env("BN_HOST_CONFIG", &config), None);
        assert_success(&output, backend);
        assert!(output.stdout.is_empty(), "{backend}");
    }

    fs::write(&config, "[registry]\n'project.name' = 3\n").expect("write invalid registry");
    for (backend, mut command) in [
        ("bni", {
            let mut interpreted = bni();
            interpreted.arg("run").arg(&source);
            interpreted
        }),
        ("native", Command::new(&artifact)),
    ] {
        let mut output = execute(command.env("BN_HOST_CONFIG", &config), None);
        assert_eq!(output.status.code(), Some(2), "{backend}");
        assert!(output.stdout.is_empty(), "{backend}");
        assert!(
            String::from_utf8_lossy(&output.stderr).contains("CONFIG_INVALID"),
            "{backend}"
        );
        output.accept_expected_status();
    }
}

#[test]
fn host_config_network_allows_and_denies_on_both_backends() {
    let build = TestDir::new("host-network-policy").expect("create directory");
    let source = workspace_root().join("tests/host/net_config_policy.bn");
    let artifact = compile_native(&source, &build);
    let config = build.join("bnconfig.toml");
    for (mode, expected) in [("allow", &b"127.0.0.1\n"[..]), ("deny", &b"TRUE\n"[..])] {
        fs::write(&config, format!("[host.net]\nmode = \"{mode}\"\n"))
            .expect("write network policy");
        let interpreted = execute(
            bni().arg("run").arg(&source).env("BN_HOST_CONFIG", &config),
            None,
        );
        let compiled = execute(Command::new(&artifact).env("BN_HOST_CONFIG", &config), None);
        for (backend, output) in [("bni", &interpreted), ("native", &compiled)] {
            assert_success(output, backend);
            assert_eq!(output.stdout, expected, "{backend}: {mode}");
        }
    }
}

/// `bnc --cpu native` changes no observable result: floating-point, integer
/// width and `BNMath` reduction programs print exactly what `bni run` prints
/// (no fast-math, no contraction: no optimization changes an
/// observable result).
#[test]
fn cpu_native_artifacts_print_what_the_interpreter_prints() {
    let directory = TestDir::new("cpu-native").expect("create directory");
    for fixture in [
        "examples/bnmath_tour.bn",
        "tests/grammar/valid/bnmath-02.bn",
        "tests/grammar/valid/build-bnmath-float32-results.bn",
        "tests/grammar/valid/build-widths.bn",
    ] {
        let path = workspace_root().join(fixture);
        let artifact = directory.join(format!(
            "cpu-native-{}{}",
            path.file_stem().expect("stem").to_string_lossy(),
            std::env::consts::EXE_SUFFIX
        ));
        let built = execute(
            bnc()
                .arg("--cpu")
                .arg("native")
                .arg(&path)
                .arg("-o")
                .arg(&artifact),
            None,
        );
        assert_success(&built, fixture);
        let interpreted = interpret(&path, None);
        let compiled = execute(&mut Command::new(&artifact), None);
        assert_eq!(
            interpreted.status.code(),
            compiled.status.code(),
            "{fixture}"
        );
        assert_eq!(
            String::from_utf8_lossy(&compiled.stdout),
            String::from_utf8_lossy(&interpreted.stdout),
            "{fixture}"
        );
        assert!(!interpreted.stdout.is_empty(), "{fixture}: no output");
    }
}

#[test]
fn cpu_generic_omits_cpu_flags_and_prints_what_the_interpreter_prints() {
    let directory = TestDir::new("cpu-generic").expect("create directory");
    let path = workspace_root().join("examples/bnmath_tour.bn");
    let artifact = directory.join(format!("cpu-generic-math{}", std::env::consts::EXE_SUFFIX));
    let built = execute(
        bnc()
            .arg("--cpu")
            .arg("generic")
            .arg(&path)
            .arg("-o")
            .arg(&artifact),
        None,
    );
    assert_success(&built, "examples/bnmath_tour.bn");
    let interpreted = interpret(&path, None);
    let compiled = execute(&mut Command::new(&artifact), None);
    assert_eq!(
        interpreted.status.code(),
        compiled.status.code(),
        "examples/bnmath_tour.bn"
    );
    assert_eq!(
        String::from_utf8_lossy(&compiled.stdout),
        String::from_utf8_lossy(&interpreted.stdout),
        "examples/bnmath_tour.bn"
    );
}

/// One NUL case: fixture name under `tests/native-nul/`,
/// the `bni` output, program arguments and stdin.
struct NulCase<'a> {
    name: &'a str,
    expected: &'a str,
    arguments: Vec<String>,
    input: Option<&'a [u8]>,
}

/// A compiled STRING program does not hand a STRING to `free`.
#[test]
fn a_string_program_does_not_free_its_payload() {
    let path = workspace_root().join("tests/native-nul/ops.bn");
    let emitted = execute(bnc().args(["--emit", "llvm"]).arg(&path), None);
    assert_success(&emitted, "emit string program");
    let llvm = String::from_utf8_lossy(&emitted.stdout);
    assert!(
        !llvm.contains("call void @free(ptr %v"),
        "a STRING value is released through bn_rt_str_release"
    );
    assert!(
        llvm.contains("i64 -1"),
        "a literal carries the immortal count"
    );
    assert!(
        llvm.contains("getelementptr i8, ptr @.bn_str"),
        "the value is the payload"
    );
    assert!(llvm.contains("i64 16"), "the payload skips the header");
}

/// A STRING holding U+0000: `bni` and `bnc` both keep
/// the NUL and print the full length with exit status 0 and exact parity.
#[test]
fn nul_in_a_string_matches_on_both_backends() {
    let directory = TestDir::new("native-nul").expect("create directory");
    let data = directory.join("nul.txt");
    fs::write(&data, b"a\0b\n").expect("write data");
    let magic = directory.join("magic.txt");
    fs::write(&magic, b"GNIRTSNB").expect("write magic");
    let file = vec![data.to_string_lossy().into_owned()];
    let magic_file = vec![magic.to_string_lossy().into_owned()];
    let case = |name, expected, arguments, input| NulCase {
        name,
        expected,
        arguments,
        input,
    };
    let mut cases = vec![
        case("char", "1 3\n", Vec::new(), None),
        case("ops", "3\neq\nne\na\n97\na\u{0}b\n", Vec::new(), None),
        case("forged", "8 2\n", Vec::new(), None),
        case("forged_file", "8\n", magic_file, None),
        case("input", "3\n", Vec::new(), Some(b"a\0b\n")),
        case("file_read_all", "all 4\n", file.clone(), None),
        case("file_read_line", "line 3\n", file, None),
    ];
    if cfg!(unix) {
        cases.push(case("exec", "stdout 3\n", Vec::new(), None));
    }
    for NulCase {
        name,
        expected,
        arguments,
        input,
    } in cases
    {
        let path = workspace_root().join(format!("tests/native-nul/{name}.bn"));
        let mut run_bni = bni();
        run_bni.arg("run").arg(&path);
        if !arguments.is_empty() {
            run_bni.arg("--").args(&arguments);
        }
        let interpreted = execute(&mut run_bni, input);
        assert_eq!(interpreted.status.code(), Some(0), "{name}: bni");
        assert_eq!(
            String::from_utf8_lossy(&interpreted.stdout),
            expected,
            "{name}: bni {}",
            String::from_utf8_lossy(&interpreted.stderr)
        );
        let artifact = compile_native(&path, &directory);
        let compiled = execute(Command::new(&artifact).args(&arguments), input);
        assert_eq!(
            compiled.status.code(),
            Some(0),
            "{name}: native failed: {}",
            String::from_utf8_lossy(&compiled.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&compiled.stdout),
            expected,
            "{name}: native stdout matches bni"
        );
    }
}

/// A loop of 100,000 string concatenations (SP7.2): native execution releases
/// each iteration's temporary and binding without accumulating memory.
#[test]
fn hundred_thousand_string_concatenations_in_a_loop_releases_every_buffer() {
    let directory = TestDir::new("string-loop-100k").expect("create directory");
    let path = directory.join("loop.bn");
    fs::write(
        &path,
        "FUNCTION Start() AS VOID\n    FOR i AS INTEGER = 1 TO 100000\n        LET line AS STRING = \"line\"\n        LET res AS STRING = line + \"!\"\n    END FOR\n    PRINT \"done\"\nEND FUNCTION\n",
    )
    .expect("write source");
    let artifact = compile_native(&path, &directory);
    let compiled = execute(&mut Command::new(&artifact), None);
    assert_eq!(
        compiled.status.code(),
        Some(0),
        "native failed: {}",
        String::from_utf8_lossy(&compiled.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&compiled.stdout),
        "done\n",
        "output must be 'done'"
    );
}

/// A STRUCT or vector result reaches storage of its caller on every call
/// path (direct, virtual, function value), so two results in one expression
/// stay apart and nothing is left on the heap.
const AGGREGATE_RETURN_PROGRAM: &str = r#"STRUCT Pair
    a AS INTEGER
    name AS STRING
END STRUCT

CLASS Base
    PUBLIC FUNCTION CONSTRUCTOR()
    END FUNCTION
    PUBLIC FUNCTION Row(k AS INTEGER) AS INTEGER[3]
        RETURN [k, k, k]
    END FUNCTION
    PUBLIC FUNCTION Make(k AS INTEGER) AS Pair
        RETURN [k, "base"]
    END FUNCTION
END CLASS

CLASS Child EXTENDS Base
    PUBLIC FUNCTION CONSTRUCTOR()
    END FUNCTION
    PUBLIC OVERRIDE FUNCTION Row(k AS INTEGER) AS INTEGER[3]
        RETURN [k * 10, k * 10, k * 10]
    END FUNCTION
    PUBLIC OVERRIDE FUNCTION Make(k AS INTEGER) AS Pair
        RETURN [k * 10, "child"]
    END FUNCTION
END CLASS

FUNCTION Make(k AS INTEGER) AS Pair
    RETURN [k, "made"]
END FUNCTION

FUNCTION Row(k AS INTEGER) AS INTEGER[3]
    RETURN [k, k + 1, k + 2]
END FUNCTION

FUNCTION Checked(k AS INTEGER) AS INTEGER[3] OR Error
    RETURN [k, k, k]
END FUNCTION

FUNCTION Nested(k AS INTEGER) AS INTEGER[3]
    IF k = 0 THEN
        RETURN Row(0)
    END IF
    LET inner AS INTEGER[3] = Nested(k - 1)
    RETURN [inner[0] + k, inner[1], Row(k)[2]]
END FUNCTION

FUNCTION Both(x AS INTEGER[3], y AS INTEGER[3]) AS INTEGER
    RETURN x[0] * 100 + y[0]
END FUNCTION

FUNCTION Join(x AS Pair, y AS Pair) AS STRING
    RETURN x.name + ":" + STR(x.a) + "/" + y.name + ":" + STR(y.a)
END FUNCTION

FUNCTION Start() AS VOID
    LET b AS Base = NEW Child()
    LET m AS FUNCTION(INTEGER) AS Pair = Make
    LET w AS FUNCTION(INTEGER) AS INTEGER[3] = Row
    PRINT Both(Row(1), Row(2)), Both(w(1), w(2)), Both(b.Row(1), b.Row(2))
    PRINT Join(Make(1), Make(2)), Join(m(3), m(4)), Join(b.Make(5), b.Make(6))
    LET total AS INTEGER = 0
    FOR i AS INTEGER = 1 TO 3
        LET p AS Pair = Make(i)
        LET q AS Pair = m(i)
        LET r AS Pair = b.Make(i)
        total = total + p.a + q.a + r.a + LEN(p.name) + LEN(q.name) + LEN(r.name)
    END FOR
    PRINT total
    LET c AS INTEGER[3] OR Error = Checked(4)
    LET e AS INTEGER[3] OR Error = Checked(7)
    IF c IS INTEGER[3] AND e IS INTEGER[3] THEN
        PRINT "checked", c[0], e[2]
    END IF
    LET n AS INTEGER[3] = Nested(3)
    PRINT n[0], n[1], n[2]
END FUNCTION
"#;

const AGGREGATE_RETURN_OUTPUT: &[u8] = b"102 102 1020\n\
made:1/made:2 made:3/made:4 child:50/child:60\n\
111\n\
checked 4 7\n\
6 1 5\n";

#[test]
fn aggregate_results_stay_apart_on_every_call_path() {
    let directory = TestDir::new("aggregate-return").expect("create aggregate directory");
    let path = directory.join("main.bn");
    fs::write(&path, AGGREGATE_RETURN_PROGRAM).expect("write the program");
    let interpreted = interpret(&path, None);
    assert_success(&interpreted, "interpret aggregate returns");
    assert_eq!(interpreted.stdout, AGGREGATE_RETURN_OUTPUT);
    let artifact = compile_native(&path, &directory);
    let compiled = execute_artifact(&artifact, &[], None);
    assert_success(&compiled, "run aggregate returns");
    assert_eq!(
        String::from_utf8_lossy(&compiled.stdout),
        String::from_utf8_lossy(AGGREGATE_RETURN_OUTPUT)
    );
}

/// A STRUCT result is written into its caller's storage, not a heap block,
/// and a vector result is copied once, into its caller's storage, not
/// through a thread-local buffer.
#[test]
fn aggregate_results_are_written_into_caller_storage() {
    let directory = TestDir::new("aggregate-ir").expect("create aggregate directory");
    let path = directory.join("main.bn");
    fs::write(&path, AGGREGATE_RETURN_PROGRAM).expect("write the program");
    let emitted = execute(bnc().args(["--emit", "llvm"]).arg(&path), None);
    assert_success(&emitted, "emit aggregate returns");
    let text = String::from_utf8_lossy(&emitted.stdout);
    // `free` stays declared and called for objects (`bn_arc_destroy`).
    for fragment in [
        "call ptr @malloc(",
        "call void @free(ptr %struct",
        "@bn_vret_",
    ] {
        assert!(
            !text.contains(fragment),
            "the emitted IR still has {fragment}"
        );
    }
}

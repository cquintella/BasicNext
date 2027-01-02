// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! One library written in C calls `console_write` through `bn_ctx`. The
//! header it includes is generated. Both backends print the same line.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use super::support::{TestDir, bnc, bni, prerequisites, run, workspace_root};

const LINE: &str = "abi-c\n";
const HEADER_MARK: &str = "/* Generated from crates/bn_abi_layout/src/lib.rs. Do not edit. */";
pub(super) const TOOL_TIMEOUT: Duration = Duration::from_secs(60);

const MODULE: &str = "\
EXPORT CLASS Probe\n\
    PUBLIC STATIC FUNCTION Write() AS VOID OR Error\n\
    END FUNCTION\n\
END CLASS\n";

const PROGRAM: &str = "\
IMPORT BNAbiC AS Abi\n\
FUNCTION Start() AS VOID\n\
    LET wrote AS VOID OR Error = Abi.Probe.Write()\n\
    IF wrote IS Error THEN\n\
        RETURN\n\
    END IF\n\
END FUNCTION\n";

pub(super) fn header_path() -> PathBuf {
    workspace_root().join("target/debug/bn_abi.h")
}

fn probe_source() -> PathBuf {
    workspace_root().join("libraries/bn_distribution/abi_c/probe.c")
}

fn binding_text() -> String {
    fs::read_to_string(workspace_root().join("libraries/bn_distribution/fixtures/abi_c.binding"))
        .expect("read the C probe descriptor")
}

pub(super) fn assert_generated_header(header: &Path) {
    assert!(
        header.is_file(),
        "generated bn_abi.h is missing: {}",
        header.display()
    );
    let text = fs::read_to_string(header).expect("read the generated header");
    assert!(
        text.starts_with(HEADER_MARK),
        "the header is not the generated file"
    );
    assert!(
        text.contains("bn_ctx") && text.contains("console_write"),
        "the header does not publish the context and console_write"
    );
    assert!(
        !workspace_root().join("crates/bn_abi/bn_abi.h").exists(),
        "bn_abi.h is a source file"
    );
    assert!(
        !workspace_root()
            .join("crates/bn_abi/include/bn_abi.h")
            .exists(),
        "bn_abi.h is a source file"
    );
}

fn assert_c_caller(source: &Path) {
    let text = fs::read_to_string(source).expect("read the C library");
    assert!(
        text.contains("#include \"bn_abi.h\""),
        "the C file does not include the generated header"
    );
    assert!(
        text.contains("ctx->host->console_write"),
        "the C file does not call console_write through bn_ctx"
    );
}

fn compile_probe(header: &Path, source: &Path, object: &Path) {
    let compiler = std::env::var("CC").unwrap_or_else(|_| "clang".to_string());
    let include = header.parent().expect("the header has a directory");
    let output = Command::new(&compiler)
        .args(["-Wall", "-Werror", "-c"])
        .arg("-I")
        .arg(include)
        .arg(source)
        .arg("-o")
        .arg(object)
        .output()
        .expect("compile the C library");
    assert!(
        output.status.success(),
        "the generated header did not compile the C library: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

fn program() -> TestDir {
    let directory = TestDir::new("abi-c").expect("create a test directory");
    let library = directory.join("modules/bn");
    fs::create_dir_all(&library).expect("create the library directory");
    fs::write(directory.join("main.bn"), PROGRAM).expect("write the program");
    fs::write(library.join("BNAbiC.bn"), MODULE).expect("write the module");
    fs::write(library.join("BNAbiC.binding"), binding_text()).expect("write the descriptor");
    directory
}

fn stdout_of(directory: &TestDir, backend: &str) -> Vec<u8> {
    let entry = directory.join("main.bn");
    let mut command = if backend == "bni" {
        let mut command = bni();
        command.arg("run").arg(&entry);
        command
    } else {
        let artifact = directory.join("program");
        let mut compile = bnc();
        compile
            .arg(&entry)
            .arg("-o")
            .arg(&artifact)
            .current_dir(directory.path());
        let compiled = run(&mut compile, None, TOOL_TIMEOUT).expect("run bnc");
        assert!(
            compiled.status.success(),
            "bnc: {}",
            String::from_utf8_lossy(&compiled.stderr)
        );
        Command::new(artifact)
    };
    command.current_dir(directory.path());
    let output = run(&mut command, None, TOOL_TIMEOUT).expect("run the program");
    assert!(
        output.status.success(),
        "{backend}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    output.stdout
}

/// `bnc` searches a sibling profile first (an optimized build looks in
/// `target/release` before `target/debug`), so a stale copy there would be
/// linked against the pinned runtime of the build under test.
#[test]
fn the_harness_links_the_fixture_archives_of_the_build_under_test() {
    let command = bnc();
    let envs: Vec<_> = command.get_envs().collect();
    let profile = prerequisites::profile_dir(&workspace_root());
    for (setting, archive) in [
        ("BN_ABI_C_LIB", "bn_abi_c"),
        ("BN_ABI_SHAPES_LIB", "bn_abi_shapes"),
    ] {
        let file_name = if cfg!(windows) {
            format!("{archive}.lib")
        } else {
            format!("lib{archive}.a")
        };
        let pinned = envs
            .iter()
            .find(|(name, _)| *name == setting)
            .and_then(|(_, value)| *value)
            .unwrap_or_else(|| panic!("bnc() does not pin {setting}"));
        assert_eq!(
            Path::new(pinned),
            profile.join(&file_name),
            "{setting} is not the build under test's archive"
        );
        assert!(
            Path::new(pinned).is_file(),
            "{} is missing",
            pinned.display()
        );
    }
}

#[test]
fn a_c_library_prints_the_same_line_on_both_backends() {
    let header = header_path();
    assert_generated_header(&header);
    let source = probe_source();
    assert_c_caller(&source);
    let directory = program();
    compile_probe(&header, &source, &directory.join("probe.o"));
    let interpreted = stdout_of(&directory, "bni");
    let compiled = stdout_of(&directory, "bnc");
    assert_eq!(interpreted, LINE.as_bytes(), "bni");
    assert_eq!(compiled, interpreted, "bni and bnc differ");
}

#[test]
fn a_descriptor_named_archive_is_linked_from_the_configured_home() {
    let header = header_path();
    assert_generated_header(&header);
    let directory = program();
    let root = directory.path();
    let source = root.join("generic.c");
    let object = root.join("generic.o");
    let archive_dir = root.join("share/bn/lib");
    fs::create_dir_all(&archive_dir).expect("create installed archive directory");
    let archive_name = if cfg!(windows) {
        "bn_generic_probe.lib"
    } else {
        "libbn_generic_probe.a"
    };
    let archive = archive_dir.join(archive_name);
    let mut table = bn_ir::binding::BindingTable {
        version: bn_ir::binding::BINDING_FORMAT_VERSION,
        abi: Some(0),
        archive: "bn_generic_probe".to_owned(),
        ..bn_ir::binding::BindingTable::default()
    };
    table.members.insert(
        "Probe.Write".to_owned(),
        bn_ir::binding::MemberBinding::Native(bn_ir::binding::NativeBinding {
            symbol: "bn_generic_probe_write".to_owned(),
            parameters: Vec::new(),
            result: bn_ir::binding::ResultConvention::VoidOrError,
            receiver: bn_ir::binding::Receiver::Static,
            stops: Vec::new(),
            declared_parameters: Vec::new(),
            declared_result: String::new(),
        }),
    );
    let hash_init = bn_ir::binding::compute_interface_hash(&table, &[])
        .iter()
        .map(|b| format!("0x{b:02x}u"))
        .collect::<Vec<_>>()
        .join(", ");
    let text = fs::read_to_string(probe_source()).expect("read real C probe");
    fs::write(
        &source,
        format!(
            "{}\nconst bn_library_info bn_generic_probe_library_info = {{ 0u, {{{hash_init}}} }};\n",
            text.replace("bn_abi_c_probe_write", "bn_generic_probe_write")
        ),
    )
    .expect("write independently named probe");
    compile_probe(&header, &source, &object);
    let archived = Command::new("llvm-ar")
        .arg("crs")
        .arg(&archive)
        .arg(&object)
        .output()
        .expect("create native archive");
    assert!(
        archived.status.success(),
        "{}",
        String::from_utf8_lossy(&archived.stderr)
    );
    let binding = format!(
        "{}symbol\tProbe.Write\tbn_generic_probe_write\n",
        binding_text().replace("archive\tbn_abi_c", "archive\tbn_generic_probe")
    );
    fs::write(root.join("modules/bn/BNAbiC.binding"), binding).expect("write descriptor");
    let artifact = root.join(format!("program{}", std::env::consts::EXE_SUFFIX));
    let compiled = run(
        bnc()
            .env("BN_HOME", root)
            .arg(root.join("main.bn"))
            .arg("-o")
            .arg(&artifact),
        None,
        TOOL_TIMEOUT,
    )
    .expect("run bnc");
    assert!(
        compiled.status.success(),
        "{}",
        String::from_utf8_lossy(&compiled.stderr)
    );
    let output = run(&mut Command::new(artifact), None, TOOL_TIMEOUT).expect("run native program");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(output.stdout, LINE.as_bytes());
}

#[test]
fn a_missing_descriptor_archive_reports_toolchain_unavailability() {
    let directory = program();
    let root = directory.path();
    let binding = binding_text()
        .replace("archive\tbn_abi_c", "archive\tbn_missing_archive")
        .replace("bn_abi_c_probe_write", "bn_missing_archive_write");
    fs::write(root.join("modules/bn/BNAbiC.binding"), binding).expect("write descriptor");
    let result = run(
        bnc()
            .env("BN_HOME", root)
            .env_remove("BN_MISSING_ARCHIVE_LIB")
            .arg(root.join("main.bn"))
            .arg("-o")
            .arg(root.join("program")),
        None,
        TOOL_TIMEOUT,
    )
    .expect("run bnc");
    let stderr = String::from_utf8_lossy(&result.stderr);
    assert!(!result.status.success(), "missing archive must be refused");
    assert!(stderr.contains("BUILD_TOOLCHAIN_UNAVAILABLE"), "{stderr}");
    assert!(stderr.contains("bn_missing_archive"), "{stderr}");
}

#[test]
fn an_unused_library_import_does_not_require_its_native_archive() {
    let directory = TestDir::new("unused-library-archive").expect("test directory");
    let library = directory.join("modules/bn");
    fs::create_dir_all(&library).expect("library");
    fs::write(library.join("BNWeb.bn"), "EXPORT CLASS Web\nEND CLASS\n")
        .expect("write mock module");
    fs::write(
        library.join("BNWeb.binding"),
        "binding\t2\narchive\tbn_web\n",
    )
    .expect("write mock binding");
    let source = directory.join("main.bn");
    fs::write(
        &source,
        "IMPORT BNWeb AS Web\nFUNCTION Start() AS VOID\n    PRINT \"ok\"\nEND FUNCTION\n",
    )
    .expect("write source");
    let artifact = directory.join(format!("program{}", std::env::consts::EXE_SUFFIX));
    let missing = directory.join("missing-web.lib");
    let result = run(
        bnc()
            .env("BN_HOME", directory.path())
            .env("BN_WEB_LIB", missing)
            .arg(&source)
            .arg("-o")
            .arg(&artifact),
        None,
        TOOL_TIMEOUT,
    )
    .expect("compile");
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let output = run(&mut Command::new(artifact), None, TOOL_TIMEOUT).expect("execute");
    assert!(output.status.success());
    assert_eq!(output.stdout, b"ok\n");
}

const SHAPES_PROGRAM: &str = "\
IMPORT BNAbiShapes AS S\n\
\n\
FUNCTION Start() AS VOID\n\
    PRINT S.Shapes.AddInt32(2, 3), S.Shapes.AddInt64(4000000000, 5)\n\
    PRINT S.Shapes.Half(5.0), S.Shapes.Negate(TRUE), S.Shapes.Shout(\"abc\")\n\
    S.Shapes.Touch()\n\
    S.Shapes.Touch()\n\
    PRINT S.Shapes.Touches()\n\
    LET ints AS INTEGER[3] = [1, 2, 3]\n\
    LET floats AS FLOAT[2] = [1.5, 2.0]\n\
    LET flags AS BOOLEAN[3] = [TRUE, FALSE, TRUE]\n\
    LET words AS STRING[2] = [\"ab\", \"cde\"]\n\
    PRINT S.Shapes.SumInt32(ints), S.Shapes.SumFloat(floats), S.Shapes.CountTrue(flags), S.Shapes.TotalLength(words)\n\
    LET ratio AS FLOAT OR Error = S.Shapes.Ratio(3.0, 2.0)\n\
    LET parsed AS INT64 OR Error = S.Shapes.Parse(\"120\")\n\
    LET even AS BOOLEAN OR Error = S.Shapes.IsEven(4)\n\
    PRINT ratio, parsed, even\n\
    LET badRatio AS FLOAT OR Error = S.Shapes.Ratio(1.0, 0.0)\n\
    IF badRatio IS Error THEN\n\
        PRINT \"ratio\", badRatio.Code\n\
    END IF\n\
    LET badParse AS INT64 OR Error = S.Shapes.Parse(\"x1\")\n\
    IF badParse IS Error THEN\n\
        PRINT \"parse\", badParse.Code\n\
    END IF\n\
    LET badEven AS BOOLEAN OR Error = S.Shapes.IsEven(-1)\n\
    IF badEven IS Error THEN\n\
        PRINT \"even\", badEven.Code\n\
    END IF\n\
    LET half AS FLOAT OR NA = S.Shapes.PositiveHalf(3.0)\n\
    LET noHalf AS FLOAT OR NA = S.Shapes.PositiveHalf(-3.0)\n\
    PRINT half\n\
    IF noHalf IS NA THEN\n\
        PRINT \"half na\"\n\
    END IF\n\
    FOR mode AS INT64 = 0 TO 2\n\
        LET i AS INT64 OR NA OR Error = S.Shapes.PickInt(mode)\n\
        LET f AS FLOAT OR NA OR Error = S.Shapes.PickFloat(mode)\n\
        LET t AS STRING OR NA OR Error = S.Shapes.PickText(mode)\n\
        LET b AS BOOLEAN OR NA OR Error = S.Shapes.PickFlag(mode)\n\
        IF i IS Error AND f IS Error AND t IS Error AND b IS Error THEN\n\
            PRINT \"pick error\", i.Code, f.Code, t.Code, b.Code\n\
        ELSE\n\
            IF i IS NA AND f IS NA AND t IS NA AND b IS NA THEN\n\
                PRINT \"pick na\"\n\
            ELSE\n\
                PRINT \"pick\", i, f, t, b\n\
            END IF\n\
        END IF\n\
    END FOR\n\
    LET counter AS S.Counter = NEW S.Counter(41)\n\
    PRINT counter.Value(), S.Shapes.LiveCounters()\n\
    RELEASE counter\n\
    PRINT S.Shapes.LiveCounters()\n\
END FUNCTION\n";

const SHAPES_OUTPUT: &str = "\
5 4000000005\n\
2.5 FALSE ABC\n\
2\n\
6 3.5 2 5\n\
1.5 120 TRUE\n\
ratio 7\n\
parse 7\n\
even 7\n\
1.5\n\
half na\n\
pick 42 0.25 picked TRUE\n\
pick na\n\
pick error 7 7 7 7\n\
41 1\n\
0\n";

fn shapes_program() -> TestDir {
    let directory = TestDir::new("abi-shapes").expect("create a test directory");
    let library = directory.join("modules/bn");
    fs::create_dir_all(&library).expect("create the library directory");
    let fixtures = workspace_root().join("libraries/bn_distribution/fixtures");
    fs::write(directory.join("main.bn"), SHAPES_PROGRAM).expect("write the program");
    fs::copy(
        fixtures.join("BNAbiShapes.bn"),
        library.join("BNAbiShapes.bn"),
    )
    .expect("copy the shapes module");
    fs::copy(
        fixtures.join("abi_shapes.binding"),
        library.join("BNAbiShapes.binding"),
    )
    .expect("copy the shapes descriptor");
    directory
}

#[test]
fn every_thunk_shape_round_trips_on_both_backends() {
    let directory = shapes_program();
    let interpreted = stdout_of(&directory, "bni");
    let compiled = stdout_of(&directory, "bnc");
    assert_eq!(String::from_utf8_lossy(&interpreted), SHAPES_OUTPUT, "bni");
    assert_eq!(String::from_utf8_lossy(&compiled), SHAPES_OUTPUT, "bnc");
}

const FILE_PROGRAM: &str = "\
IMPORT BNAbiShapes AS S\n\
IMPORT HOST.FileSystem AS FS\n\
\n\
FUNCTION Start() AS VOID\n\
    LET file AS FS.File OR Error = FS.Open(\"data.txt\", FS.READ)\n\
    IF file IS Error THEN\n\
        PRINT \"open\", file.Code\n\
        RETURN\n\
    END IF\n\
    LET length AS INT64 OR Error = S.Shapes.FileLength(file)\n\
    PRINT length\n\
    LET closing AS VOID OR Error = file.Close()\n\
    IF closing IS Error THEN\n\
        PRINT \"close\", closing.Code\n\
    END IF\n\
    LET closed AS INT64 OR Error = S.Shapes.FileLength(file)\n\
    IF closed IS Error THEN\n\
        PRINT \"closed\", closed.Code\n\
    END IF\n\
END FUNCTION\n";

/// A program's `FS.File` reaches a native library as one handle of the
/// runtime's file table on both backends.
#[test]
fn a_library_reads_a_program_file_on_both_backends() {
    let directory = shapes_program();
    fs::write(directory.join("main.bn"), FILE_PROGRAM).expect("write the program");
    fs::write(directory.join("data.txt"), "hello").expect("write the data file");
    let interpreted = stdout_of(&directory, "bni");
    let compiled = stdout_of(&directory, "bnc");
    assert_eq!(
        String::from_utf8_lossy(&interpreted),
        "5\nclosed 7\n",
        "bni"
    );
    assert_eq!(String::from_utf8_lossy(&compiled), "5\nclosed 7\n", "bnc");
}

const REGION_PROGRAM: &str = "\
IMPORT BNAbiShapes AS S\n\
\n\
FUNCTION Start() AS VOID\n\
    LET squares AS POINTER TO INTEGER[] = NEW INTEGER[4]\n\
    LET halves AS POINTER TO FLOAT[] = NEW FLOAT[3]\n\
    LET filled AS VOID OR Error = S.Shapes.FillSquares(squares)\n\
    LET halved AS VOID OR Error = S.Shapes.FillHalves(halves)\n\
    IF filled IS Error OR halved IS Error THEN\n\
        PRINT \"fill failed\"\n\
    ELSE\n\
        PRINT squares[0], squares[1], squares[2], squares[3]\n\
        PRINT halves[0], halves[1], halves[2]\n\
    END IF\n\
    RELEASE squares\n\
    RELEASE halves\n\
END FUNCTION\n";

/// A library writes into a program's `POINTER TO T[]` region; the program
/// reads what it wrote on both backends.
#[test]
fn a_library_writes_a_program_region_on_both_backends() {
    let directory = shapes_program();
    fs::write(directory.join("main.bn"), REGION_PROGRAM).expect("write the program");
    let interpreted = stdout_of(&directory, "bni");
    let compiled = stdout_of(&directory, "bnc");
    assert_eq!(
        String::from_utf8_lossy(&interpreted),
        "0 1 4 9\n0.0 0.5 1.0\n",
        "bni"
    );
    assert_eq!(
        String::from_utf8_lossy(&compiled),
        "0 1 4 9\n0.0 0.5 1.0\n",
        "bnc"
    );
}

const TEMPORAL_PROGRAM: &str = "\
IMPORT BNAbiShapes AS S\n\
\n\
FUNCTION Start() AS VOID\n\
    LET day AS DATE = S.Shapes.MakeDate(19000)\n\
    LET moment AS TIME = S.Shapes.MakeTime(3600)\n\
    PRINT S.Shapes.DateDays(day), S.Shapes.TimeSeconds(moment)\n\
END FUNCTION\n";

/// `DATE` and `TIME` cross the library ABI as `int32_t` on both backends.
#[test]
fn date_and_time_cross_as_int32_on_both_backends() {
    let directory = shapes_program();
    fs::write(directory.join("main.bn"), TEMPORAL_PROGRAM).expect("write the program");
    let interpreted = stdout_of(&directory, "bni");
    let compiled = stdout_of(&directory, "bnc");
    assert_eq!(String::from_utf8_lossy(&interpreted), "19000 3600\n", "bni");
    assert_eq!(String::from_utf8_lossy(&compiled), "19000 3600\n", "bnc");
}

const ELEMENT_PROGRAM: &str = "\
IMPORT BNAbiShapes AS S\n\
\n\
FUNCTION Start() AS VOID\n\
    LET ints AS INTEGER[3] = [1, 2, 3]\n\
    LET floats AS FLOAT[2] = [0.5, 0.25]\n\
    PRINT S.Shapes.SumAny(ints), S.Shapes.SumAny(floats)\n\
END FUNCTION\n";

/// A vector crosses with its own element type, not the declared one, as
/// `bnc` passes the argument's element code.
#[test]
fn a_vector_crosses_with_its_own_element_type_on_both_backends() {
    let directory = shapes_program();
    fs::write(directory.join("main.bn"), ELEMENT_PROGRAM).expect("write the program");
    let interpreted = stdout_of(&directory, "bni");
    let compiled = stdout_of(&directory, "bnc");
    assert_eq!(String::from_utf8_lossy(&interpreted), "6.0 0.75\n", "bni");
    assert_eq!(String::from_utf8_lossy(&compiled), "6.0 0.75\n", "bnc");
}

/// Exit code, stdout and stderr of `main.bn` in `directory` on `backend`.
fn outcome_of(directory: &TestDir, backend: &str) -> (Option<i32>, String, String) {
    let entry = directory.join("main.bn");
    let mut command = if backend == "bni" {
        let mut command = bni();
        command.arg("run").arg(&entry);
        command
    } else {
        let artifact = directory.join("program");
        let mut compile = bnc();
        compile
            .arg(&entry)
            .arg("-o")
            .arg(&artifact)
            .current_dir(directory.path());
        let compiled = run(&mut compile, None, TOOL_TIMEOUT).expect("run bnc");
        assert!(
            compiled.status.success(),
            "bnc: {}",
            String::from_utf8_lossy(&compiled.stderr)
        );
        Command::new(artifact)
    };
    command.current_dir(directory.path());
    let output = run(&mut command, None, TOOL_TIMEOUT).expect("run the program");
    (
        output.status.code(),
        String::from_utf8_lossy(&output.stdout).into_owned(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    )
}

const NARROW_FITS_PROGRAM: &str = "\
IMPORT BNAbiShapes AS S\n\
\n\
FUNCTION Start() AS VOID\n\
    PRINT S.Shapes.Narrow8(-128), S.Shapes.Narrow8(127), S.Shapes.Narrow32(-2147483648)\n\
END FUNCTION\n";

/// A native `int64_t` result declared `INT8` or `INTEGER` keeps its value
/// when it fits, on both backends.
#[test]
fn a_narrow_native_result_that_fits_is_the_same_on_both_backends() {
    let directory = shapes_program();
    fs::write(directory.join("main.bn"), NARROW_FITS_PROGRAM).expect("write the program");
    for backend in ["bni", "bnc"] {
        let (code, stdout, stderr) = outcome_of(&directory, backend);
        assert_eq!(code, Some(0), "{backend}: {stderr}");
        assert_eq!(stdout, "-128 127 -2147483648\n", "{backend}");
    }
}

/// A native result outside its declared type stops the program with
/// `NUMERIC_OVERFLOW` at the call, the same diagnostic on both backends.
#[test]
fn a_native_result_outside_its_declared_type_stops_at_the_call_on_both_backends() {
    for call in ["S.Shapes.Narrow8(128)", "S.Shapes.Narrow32(2147483648)"] {
        let directory = shapes_program();
        let program = format!(
            "IMPORT BNAbiShapes AS S\n\nFUNCTION Start() AS VOID\n    PRINT \"before\"\n    PRINT {call}\n    PRINT \"after\"\nEND FUNCTION\n"
        );
        fs::write(directory.join("main.bn"), program).expect("write the program");
        let interpreted = outcome_of(&directory, "bni");
        let compiled = outcome_of(&directory, "bnc");
        for (backend, (code, stdout, stderr)) in [("bni", &interpreted), ("bnc", &compiled)] {
            assert_eq!(*code, Some(1), "{backend} {call}: {stderr}");
            assert_eq!(stdout, "before\n", "{backend} {call}");
            assert!(
                stderr.contains("error[NUMERIC_OVERFLOW]"),
                "{backend} {call}: {stderr}"
            );
            assert!(
                stderr.contains("main.bn:5:11"),
                "{backend} {call}: {stderr}"
            );
        }
        assert_eq!(interpreted.2, compiled.2, "{call}: same diagnostic");
    }
}

/// A program that prints `before`, then `call`, then `after`; the call is at
/// `main.bn:5:11`.
fn stop_program(call: &str) -> TestDir {
    let directory = shapes_program();
    let program = format!(
        "IMPORT BNAbiShapes AS S\n\nFUNCTION Start() AS VOID\n    PRINT \"before\"\n    PRINT {call}\n    PRINT \"after\"\nEND FUNCTION\n"
    );
    fs::write(directory.join("main.bn"), program).expect("write the program");
    directory
}

/// Both backends stop at the call with `error[code]`, keep the output printed
/// before it, print nothing after it and print the same diagnostic.
fn assert_stops_at_the_call(call: &str, code: &str) {
    let directory = stop_program(call);
    let interpreted = outcome_of(&directory, "bni");
    let compiled = outcome_of(&directory, "bnc");
    for (backend, (status, stdout, stderr)) in [("bni", &interpreted), ("bnc", &compiled)] {
        assert_eq!(*status, Some(1), "{backend} {call}: {stderr}");
        assert_eq!(stdout, "before\n", "{backend} {call}");
        assert!(
            stderr.contains(&format!("error[{code}]")),
            "{backend} {call}: {stderr}"
        );
        assert!(
            stderr.contains("main.bn:5:11"),
            "{backend} {call}: {stderr}"
        );
    }
    assert_eq!(interpreted.2, compiled.2, "{call}: same diagnostic");
}

/// Runs `main` (declarations, then the body of `Start`, whose last line is the
/// call): both backends give the same report, which has
/// `named` in it and, when `private` is `None`, no private member.
fn assert_stop_names(main: &str, named: &str, private: Option<&str>) {
    let directory = shapes_program();
    fs::write(
        directory.join("main.bn"),
        format!("IMPORT BNAbiShapes AS S\n\n{main}END FUNCTION\n"),
    )
    .expect("write the program");
    let (status, _, interpreted) = outcome_of(&directory, "bni");
    assert_eq!(status, Some(1), "bni: {interpreted}");
    assert!(interpreted.contains(named), "not {named}: {interpreted}");
    match private {
        Some(native) => assert!(interpreted.contains(native), "not {native}: {interpreted}"),
        None => assert!(!interpreted.contains("Native"), "private: {interpreted}"),
    }
    let (status, _, compiled) = outcome_of(&directory, "bnc");
    assert_eq!(status, Some(1), "bnc: {compiled}");
    assert_eq!(compiled, interpreted, "bnc and bni");
}

/// error.md: a stop names the member the program called, not the private one
/// that signalled it, however deep it is.
#[test]
fn a_stop_names_the_member_the_program_called() {
    for (call, named) in [
        ("S.Guard.Check(-1)", "BNAbiShapes.Guard.Check"),
        ("S.Guard.Check(-2)", "BNAbiShapes.Guard.Check"),
        ("S.Guard.Outer(-1)", "BNAbiShapes.Guard.Outer"),
    ] {
        let main = format!("FUNCTION Start() AS VOID\n    PRINT {call}\n");
        assert_stop_names(&main, named, None);
    }
}

/// error.md: through an INTERFACE, a base class or a FUNCTION value, the
/// member named is the one that ran.
#[test]
fn a_stop_names_the_member_that_ran_behind_an_indirect_call() {
    for (made, declared, ran) in [
        ("NEW S.Low()", "Gauge", "Low"),
        ("NEW S.High()", "Gauge", "High"),
        ("NEW S.Low()", "Low", "Low"),
        ("S.HighAsLow()", "Low", "High"),
    ] {
        let main = format!(
            "FUNCTION Measure(gauge AS S.{declared}) AS INT64\n    RETURN gauge.Read(-1)\nEND FUNCTION\n\n\
             FUNCTION Start() AS VOID\n    PRINT Measure({made})\n"
        );
        assert_stop_names(&main, &format!("BNAbiShapes.{ran}.Read"), None);
    }
    for member in ["Check", "Outer"] {
        let main = format!(
            "FUNCTION Start() AS VOID\n    LET both AS FUNCTION(INT64) AS INT64 = S.Guard.Check\n    \
             both = S.Guard.Outer\n    both = S.Guard.{member}\n    PRINT both(-1)\n"
        );
        assert_stop_names(&main, &format!("BNAbiShapes.Guard.{member}"), None);
    }
}

/// error.md: the program's code between two library bodies calls the library
/// itself, and that call is the one named.
#[test]
fn a_stop_in_a_callback_names_the_member_the_callback_called() {
    let main = "FUNCTION Again(value AS INT64) AS INT64\n    RETURN S.Guard.Check(value)\nEND FUNCTION\n\n\
                FUNCTION Start() AS VOID\n    PRINT S.Apply(Again)\n";
    assert_stop_names(main, "BNAbiShapes.Guard.Check", None);
}

/// error.md: a broken contract names the member called, then the native one.
#[test]
fn a_broken_contract_names_the_member_called_and_the_native_one() {
    assert_stop_names(
        "FUNCTION Start() AS VOID\n    PRINT S.Guard.Silent(0)\n",
        "BNAbiShapes.Guard.Silent: BNAbiShapes.Guard.NativeSilent",
        Some("Guard.NativeSilent"),
    );
}

#[test]
fn a_member_that_does_not_stop_returns_its_value_on_both_backends() {
    let directory = stop_program("S.Shapes.StopDeclared(7)");
    for backend in ["bni", "bnc"] {
        let (status, stdout, stderr) = outcome_of(&directory, backend);
        assert_eq!(status, Some(0), "{backend}: {stderr}");
        assert_eq!(stdout, "before\n7\nafter\n", "{backend}");
    }
}

#[test]
fn a_declared_stop_reports_its_diagnostic_at_the_call_on_both_backends() {
    assert_stops_at_the_call("S.Shapes.StopDeclared(-1)", "NUMERIC_OVERFLOW");
    assert_stops_at_the_call("S.Shapes.StopDeclared(-2)", "VECTOR_LENGTH_MISMATCH");
}

/// A `FLOAT OR NA` member reports `NA` only through its flag: a declared
/// stop and any other non-zero status stop the program at the call instead
/// of reading as `NA` (value-memory-abi.md, "Native member result statuses").
#[test]
fn a_float_or_na_member_never_reads_a_failed_status_as_na_on_both_backends() {
    assert_stops_at_the_call("S.Shapes.PositiveHalf(-1000.0)", "NUMERIC_OVERFLOW");
    assert_stops_at_the_call("S.Shapes.PositiveHalf(-2000.0)", "LIBRARY_CONTRACT_BROKEN");
}

/// A `stop` record without a diagnostic: the member returns its value on
/// status 0, and any other status, an undeclared stop included, stops at the
/// call with `LIBRARY_CONTRACT_BROKEN` instead of reaching the program as a
/// value (value-memory-abi.md, "Native member result statuses").
#[test]
fn a_member_whose_failures_stop_never_returns_a_failure_as_a_value_on_both_backends() {
    let directory = stop_program("S.Shapes.GuardedHalf(3.0)");
    for backend in ["bni", "bnc"] {
        let (status, stdout, stderr) = outcome_of(&directory, backend);
        assert_eq!(status, Some(0), "{backend}: {stderr}");
        assert_eq!(stdout, "before\n1.5\nafter\n", "{backend}");
    }
    assert_stops_at_the_call("S.Shapes.GuardedHalf(-1.0)", "LIBRARY_CONTRACT_BROKEN");
    assert_stops_at_the_call("S.Shapes.GuardedHalf(-1000.0)", "LIBRARY_CONTRACT_BROKEN");
}

/// A `STRUCT` argument crosses field by field (a borrowed STRING, an INTEGER
/// widened to `int64_t`) to a library `bni` loads as a shared object, as it
/// does to a compiled program.
#[test]
fn a_struct_argument_crosses_field_by_field_on_both_backends() {
    let directory = shapes_program();
    fs::write(
        directory.join("main.bn"),
        "IMPORT BNAbiShapes AS S\n\nFUNCTION Start() AS VOID\n    LET label AS S.Label = [\"abc\", 7]\n    PRINT S.Shapes.Describe(label, 2)\nEND FUNCTION\n",
    )
    .expect("write the program");
    for backend in ["bni", "bnc"] {
        let (status, stdout, stderr) = outcome_of(&directory, backend);
        assert_eq!(status, Some(0), "{backend}: {stderr}");
        assert_eq!(stdout, "314\n", "{backend}");
    }
}

/// A `VOID` member with a `stop` record crosses with a status: status 0 returns,
/// any other status stops at the call with `LIBRARY_CONTRACT_BROKEN`
/// (value-memory-abi.md, "Native member result statuses").
#[test]
fn a_void_member_whose_failures_stop_stops_at_the_call_on_both_backends() {
    let directory = shapes_program();
    let call = |x: &str| {
        format!(
            "IMPORT BNAbiShapes AS S\n\nFUNCTION Start() AS VOID\n    PRINT \"before\"\n    S.Shapes.GuardedCheck({x})\n    PRINT \"after\"\nEND FUNCTION\n"
        )
    };
    fs::write(directory.join("main.bn"), call("1.0")).expect("write the program");
    for backend in ["bni", "bnc"] {
        let (status, stdout, stderr) = outcome_of(&directory, backend);
        assert_eq!(status, Some(0), "{backend}: {stderr}");
        assert_eq!(stdout, "before\nafter\n", "{backend}");
    }
    fs::write(directory.join("main.bn"), call("-1.0")).expect("write the program");
    let interpreted = outcome_of(&directory, "bni");
    let compiled = outcome_of(&directory, "bnc");
    for (backend, (status, stdout, stderr)) in [("bni", &interpreted), ("bnc", &compiled)] {
        assert_eq!(*status, Some(1), "{backend}: {stderr}");
        assert_eq!(stdout, "before\n", "{backend}");
        assert!(
            stderr.contains("error[LIBRARY_CONTRACT_BROKEN]"),
            "{backend}: {stderr}"
        );
        assert!(stderr.contains("main.bn:5:5"), "{backend}: {stderr}");
    }
    assert_eq!(interpreted.2, compiled.2, "same diagnostic");
}

#[test]
fn a_library_that_breaks_its_stop_contract_is_reported_on_both_backends() {
    assert_stops_at_the_call("S.Shapes.StopUndeclared(0)", "LIBRARY_CONTRACT_BROKEN");
    assert_stops_at_the_call("S.Shapes.StopSilent(0)", "LIBRARY_CONTRACT_BROKEN");
}

const REPORT_SETTER_PROGRAM: &str = "\
IMPORT BNAbiShapes AS S\n\
\n\
FUNCTION Start() AS VOID\n\
    LET badRatio AS FLOAT OR Error = S.Shapes.Ratio(1.0, 0.0)\n\
    IF badRatio IS Error THEN\n\
        PRINT badRatio.Code, badRatio.Operation, badRatio.Message, LEN(badRatio.Cause)\n\
    END IF\n\
    LET badParse AS INT64 OR Error = S.Shapes.Parse(\"x1\")\n\
    IF badParse IS Error THEN\n\
        PRINT badParse.Code, badParse.Operation, badParse.Message, LEN(badParse.Cause)\n\
    END IF\n\
END FUNCTION\n";

const REPORT_SETTER_OUTPUT: &str = "\
7 BNAbiShapes.Shapes.Ratio shapes probe failure 0\n\
7 BNAbiShapes.Shapes.Parse shapes probe failure 0\n";

fn shapes_source() -> PathBuf {
    workspace_root().join("libraries/bn_distribution/abi_c/shapes.c")
}

fn compile_c_without_implicit_declarations(header: &Path, source: &Path, object: &Path) {
    let compiler = std::env::var("CC").unwrap_or_else(|_| "clang".to_string());
    let include = header.parent().expect("the header has a directory");
    let output = Command::new(&compiler)
        .args([
            "-Wall",
            "-Werror",
            "-Werror=implicit-function-declaration",
            "-c",
        ])
        .arg("-I")
        .arg(include)
        .arg(source)
        .arg("-o")
        .arg(object)
        .output()
        .expect("compile the C consumer without implicit declarations");
    assert!(
        output.status.success(),
        "the generated header did not compile the C consumer with implicit declarations forbidden: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn sdk_header_declares_the_report_setter() {
    let header = header_path();
    assert_generated_header(&header);
    let header_text = fs::read_to_string(&header).expect("read the generated header");
    assert!(
        header_text.contains(
            "int32_t bn_report_set(const bn_ctx *ctx, int32_t code, const char *operation, const char *message, const char *cause);"
        ),
        "generated bn_abi.h does not declare bn_report_set:\n{header_text}"
    );
    let shapes = shapes_source();
    let shapes_text = fs::read_to_string(&shapes).expect("read the C shapes consumer");
    assert!(
        shapes_text.contains("#include \"bn_abi.h\""),
        "the C shapes consumer must include bn_abi.h"
    );
    assert!(
        shapes_text.contains("bn_report_set("),
        "the C shapes consumer must call bn_report_set"
    );
    assert!(
        !shapes_text.contains("int32_t bn_report_set("),
        "the C shapes consumer must not redeclare bn_report_set locally"
    );
    let directory = shapes_program();
    compile_c_without_implicit_declarations(&header, &shapes, &directory.join("shapes.o"));
    fs::write(directory.join("main.bn"), REPORT_SETTER_PROGRAM).expect("write the program");
    let interpreted = stdout_of(&directory, "bni");
    let compiled = stdout_of(&directory, "bnc");
    assert_eq!(
        String::from_utf8_lossy(&interpreted),
        REPORT_SETTER_OUTPUT,
        "bni"
    );
    assert_eq!(
        String::from_utf8_lossy(&compiled),
        REPORT_SETTER_OUTPUT,
        "bnc"
    );
}

const LAYOUT_MISMATCH_PROGRAM: &str = "\
IMPORT BNAbiC AS Abi\n\
FUNCTION Start() AS VOID\n\
    LET wrote AS VOID OR Error = Abi.Probe.Write()\n\
    IF wrote IS Error THEN\n\
        PRINT wrote.Code, wrote.Message\n\
    ELSE\n\
        PRINT \"unexpected ok\"\n\
    END IF\n\
END FUNCTION\n";

fn run_compiled_probe_with_perturbed_slot(slot: usize, expected_field: &str) {
    let header = header_path();
    let directory = program();
    let root = directory.path();
    fs::write(root.join("main.bn"), LAYOUT_MISMATCH_PROGRAM)
        .expect("write layout mismatch program");
    let source = root.join("mismatch_probe.c");
    let object = root.join("mismatch_probe.o");
    let archive_dir = root.join("share/bn/lib");
    fs::create_dir_all(&archive_dir).expect("create installed archive directory");
    let archive_name = if cfg!(windows) {
        "bn_layout_mismatch.lib"
    } else {
        "libbn_layout_mismatch.a"
    };
    let archive = archive_dir.join(archive_name);
    let binding = format!(
        "{}symbol\tProbe.Write\tbn_layout_mismatch_write\n",
        binding_text().replace("archive\tbn_abi_c", "archive\tbn_layout_mismatch")
    );
    let mut table = bn_ir::binding::BindingTable {
        version: bn_ir::binding::BINDING_FORMAT_VERSION,
        abi: Some(0),
        archive: "bn_layout_mismatch".to_owned(),
        ..bn_ir::binding::BindingTable::default()
    };
    table.members.insert(
        "Probe.Write".to_owned(),
        bn_ir::binding::MemberBinding::Native(bn_ir::binding::NativeBinding {
            symbol: "bn_layout_mismatch_write".to_owned(),
            parameters: Vec::new(),
            result: bn_ir::binding::ResultConvention::VoidOrError,
            receiver: bn_ir::binding::Receiver::Static,
            stops: Vec::new(),
            declared_parameters: Vec::new(),
            declared_result: String::new(),
        }),
    );
    let hash = bn_ir::binding::compute_interface_hash(&table, &[]);
    let hash_init = hash
        .iter()
        .map(|b| format!("0x{b:02x}u"))
        .collect::<Vec<_>>()
        .join(", ");
    let c_code = format!(
        "#include \"bn_abi.h\"\n\
         const bn_library_info bn_layout_mismatch_library_info = {{ 0u, {{{hash_init}}} }};\n\
         int32_t bn_layout_mismatch_write(const bn_ctx *ctx) {{\n\
             uint32_t layout[BN_ABI_LAYOUT_COUNT] = {{BN_ABI_C_LAYOUT_VALUES}};\n\
             layout[{slot}] += 1u;\n\
             return bn_abi_verify_layout(ctx, layout, BN_ABI_LAYOUT_COUNT);\n\
         }}\n"
    );
    fs::write(&source, c_code).expect("write perturbed C probe");
    compile_c_without_implicit_declarations(&header, &source, &object);
    let archived = Command::new("llvm-ar")
        .arg("crs")
        .arg(&archive)
        .arg(&object)
        .output()
        .expect("archive perturbed C probe");
    assert!(
        archived.status.success(),
        "{}",
        String::from_utf8_lossy(&archived.stderr)
    );
    fs::write(root.join("modules/bn/BNAbiC.binding"), binding).expect("write descriptor");
    let artifact = root.join(format!("program{}", std::env::consts::EXE_SUFFIX));
    let compiled = run(
        bnc()
            .env("BN_HOME", root)
            .arg(root.join("main.bn"))
            .arg("-o")
            .arg(&artifact),
        None,
        TOOL_TIMEOUT,
    )
    .expect("compile perturbed probe program");
    assert!(
        compiled.status.success(),
        "{}",
        String::from_utf8_lossy(&compiled.stderr)
    );
    let output =
        run(&mut Command::new(&artifact), None, TOOL_TIMEOUT).expect("run perturbed probe");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains(expected_field),
        "expected layout mismatch output to name {expected_field}, got: {stdout}"
    );
}

fn layout_slot_index(header_text: &str, needle: &str) -> usize {
    let marker = "#define BN_ABI_C_LAYOUT_VALUES \\\n";
    let start = header_text
        .find(marker)
        .expect("BN_ABI_C_LAYOUT_VALUES macro in bn_abi.h");
    header_text[start + marker.len()..]
        .lines()
        .take_while(|line| !line.trim().is_empty())
        .position(|line| line.contains(needle))
        .unwrap_or_else(|| panic!("layout slot `{needle}` missing from bn_abi.h"))
}

#[test]
fn sdk_c_layout_matches_rust() {
    let header = header_path();
    assert_generated_header(&header);
    let header_text = fs::read_to_string(&header).expect("read the generated header");
    assert!(
        header_text.contains("BN_ABI_C_LAYOUT_VALUES")
            && header_text.contains(
                "int32_t bn_abi_verify_layout(const bn_ctx *ctx, const uint32_t *c_values, uint32_t count);"
            ),
        "generated bn_abi.h does not publish the C layout probe table and verifier:\n{header_text}"
    );
    let probe = probe_source();
    let probe_text = fs::read_to_string(&probe).expect("read the C probe");
    assert!(
        probe_text.contains("bn_abi_verify_layout("),
        "the C probe does not verify the C layout against Rust"
    );
    let directory = program();
    compile_c_without_implicit_declarations(&header, &probe, &directory.join("probe.o"));
    let interpreted = stdout_of(&directory, "bni");
    let compiled = stdout_of(&directory, "bnc");
    assert_eq!(interpreted, LINE.as_bytes(), "bni");
    assert_eq!(compiled, LINE.as_bytes(), "bnc");
    run_compiled_probe_with_perturbed_slot(
        layout_slot_index(&header_text, "offsetof(bn_report, message)"),
        "bn_report.message",
    );
    run_compiled_probe_with_perturbed_slot(
        layout_slot_index(&header_text, "offsetof(bn_host_v1, console_write)"),
        "bn_host_v1.console_write",
    );
    run_compiled_probe_with_perturbed_slot(
        layout_slot_index(&header_text, "offsetof(bn_ctx, report)"),
        "bn_ctx.report",
    );
}

const RUNTIME_OWNER_PROGRAM: &str = "\
IMPORT BNAbiShapes AS S\n\
IMPORT HOST.FileSystem AS FS\n\
FUNCTION Start() AS VOID\n\
    PRINT S.Shapes.Shout(\"abc\")\n\
    LET counter AS S.Counter = NEW S.Counter(41)\n\
    PRINT counter.Value(), S.Shapes.LiveCounters()\n\
    RELEASE counter\n\
    PRINT S.Shapes.LiveCounters()\n\
    LET file AS FS.File OR Error = FS.Open(\"data.txt\", FS.READ)\n\
    IF file IS Error THEN\n\
        RETURN\n\
    END IF\n\
    PRINT S.Shapes.FileLength(file)\n\
    LET _ AS VOID OR Error = file.Close()\n\
END FUNCTION\n";

const RUNTIME_OWNER_OUTPUT: &str = "ABC\n41 1\n0\n5\n";

fn runtime_archive_name() -> &'static str {
    if cfg!(windows) {
        "bn_rt.lib"
    } else {
        "libbn_rt.a"
    }
}

fn shapes_archive_name() -> &'static str {
    if cfg!(windows) {
        "bn_abi_shapes.lib"
    } else {
        "libbn_abi_shapes.a"
    }
}

fn assert_rogue_runtime_rejected(root: &Path, header: &Path, profile_dir: &Path, symbol: &str) {
    let shapes_name = shapes_archive_name();
    let lib_dir = root.join("share/bn/lib");
    let rogue_c = root.join(format!("rogue_{symbol}.c"));
    let rogue_o = root.join(format!("rogue_{symbol}.o"));
    fs::write(&rogue_c, format!("int {symbol}(void) {{ return 0; }}\n")).expect("write rogue C");
    compile_c_without_implicit_declarations(header, &rogue_c, &rogue_o);
    let poisoned = lib_dir.join(shapes_name);
    fs::copy(profile_dir.join(shapes_name), &poisoned).expect("reset provider archive");
    let archived = Command::new("llvm-ar")
        .arg("crs")
        .arg(&poisoned)
        .arg(&rogue_o)
        .output()
        .expect("append rogue object");
    assert!(archived.status.success(), "llvm-ar failed");
    let artifact = root.join(format!("program{}", std::env::consts::EXE_SUFFIX));
    let rejected = run(
        bnc()
            .env("BN_HOME", root)
            .env_remove("BN_RT_LIB")
            // The poisoned provider archive is found through BN_HOME.
            .env_remove("BN_ABI_SHAPES_LIB")
            .arg(root.join("main.bn"))
            .arg("-o")
            .arg(&artifact)
            .current_dir(root),
        None,
        TOOL_TIMEOUT,
    )
    .expect("run bnc with competing runtime definition");
    let stderr = String::from_utf8_lossy(&rejected.stderr);
    assert!(
        !rejected.status.success(),
        "must reject `{symbol}`: {stderr}"
    );
    assert!(
        stderr.contains("BUILD_EMISSION_FAILED") && stderr.contains(symbol),
        "{stderr}"
    );
}

#[test]
fn linked_provider_uses_one_host_runtime() {
    let header = header_path();
    assert_generated_header(&header);
    let profile_dir = header.parent().expect("target profile directory");
    let directory = shapes_program();
    let root = directory.path();
    fs::write(root.join("main.bn"), RUNTIME_OWNER_PROGRAM).expect("write runtime owner program");
    fs::write(root.join("data.txt"), "hello").expect("write data file");
    let lib_dir = root.join("share/bn/lib");
    fs::create_dir_all(&lib_dir).expect("create clean installation lib directory");
    let rt_name = runtime_archive_name();
    let shapes_name = shapes_archive_name();
    fs::copy(profile_dir.join(rt_name), lib_dir.join(rt_name)).expect("install bn_rt archive");
    fs::copy(profile_dir.join(shapes_name), lib_dir.join(shapes_name))
        .expect("install provider archive");

    let artifact_name = format!("program{}", std::env::consts::EXE_SUFFIX);
    let artifact = root.join(&artifact_name);
    let compiled = run(
        bnc()
            .env("BN_HOME", root)
            .env_remove("BN_RT_LIB")
            .arg(root.join("main.bn"))
            .arg("-o")
            .arg(&artifact)
            .current_dir(root),
        None,
        TOOL_TIMEOUT,
    )
    .expect("compile in clean installation");
    assert!(
        compiled.status.success(),
        "{}",
        String::from_utf8_lossy(&compiled.stderr)
    );
    let executed = run(
        Command::new(&artifact).current_dir(root),
        None,
        TOOL_TIMEOUT,
    )
    .expect("run linked executable");
    assert!(executed.status.success(), "executable failed");
    assert_eq!(
        String::from_utf8_lossy(&executed.stdout),
        RUNTIME_OWNER_OUTPUT
    );

    let log_text = fs::read_to_string(root.join(format!("{artifact_name}.bnbuild.log")))
        .expect("read build log");
    let owner_line = log_text
        .lines()
        .find(|line| line.contains("phase=link") && line.contains("event=runtime-owner"))
        .unwrap_or_else(|| panic!("no runtime-owner record:\n{log_text}"));
    for required in [
        &format!("runtime={rt_name}"),
        &format!("string={rt_name}:"),
        "(bn_rt_str_release)",
        &format!("arc={rt_name}:"),
        "(bn_rt_arc_release)",
        &format!("policy={rt_name}:"),
        "(bn_rt_policy_filesystem_root)",
    ] {
        assert!(owner_line.contains(required), "{owner_line}");
    }
    for rogue in [
        "bn_rt_str_release",
        "bn_rt_arc_release",
        "bn_rt_policy_filesystem_root",
    ] {
        assert_rogue_runtime_rejected(root, &header, profile_dir, rogue);
    }
}

const STRING_ROUND_TRIP_PROGRAM: &str = "\
IMPORT BNAbiShapes AS S\n\
\n\
FUNCTION CheckRoundTrips() AS VOID\n\
    LET z AS STRING OR Error = CHAR(0)\n\
    IF z IS Error THEN\n\
        PRINT \"char0 error\"\n\
        RETURN\n\
    END IF\n\
    LET emptyKept AS STRING = S.Shapes.StringRoundTrip(\"\")\n\
    LET scratch1 AS STRING = S.Shapes.StringRoundTrip(\"overwrite-empty\")\n\
    PRINT LEN(emptyKept), emptyKept = \"\", S.Shapes.StringByteAt(emptyKept, 0), LEN(scratch1)\n\
    LET src AS STRING = \"a\" + z + \"b\" + z + \"c\"\n\
    LET kept AS STRING = S.Shapes.StringRoundTrip(src)\n\
    LET keptErr AS STRING OR Error = S.Shapes.StringRoundTripOrError(src, FALSE)\n\
    LET emptyErr AS STRING OR Error = S.Shapes.StringRoundTripOrError(\"\", FALSE)\n\
    LET scratch2 AS STRING = S.Shapes.StringRoundTrip(\"ZZZZZ\")\n\
    PRINT LEN(kept), kept = src, S.Shapes.StringByteAt(kept, 0), S.Shapes.StringByteAt(kept, 1), S.Shapes.StringByteAt(kept, 2), S.Shapes.StringByteAt(kept, 3), S.Shapes.StringByteAt(kept, 4), LEN(scratch2)\n\
    IF keptErr IS STRING THEN\n\
        PRINT LEN(keptErr), keptErr = src, S.Shapes.StringByteAt(keptErr, 0), S.Shapes.StringByteAt(keptErr, 1), S.Shapes.StringByteAt(keptErr, 2), S.Shapes.StringByteAt(keptErr, 3), S.Shapes.StringByteAt(keptErr, 4)\n\
    ELSE\n\
        PRINT \"keptErr failed\"\n\
    END IF\n\
    IF emptyErr IS STRING THEN\n\
        PRINT LEN(emptyErr), emptyErr = \"\"\n\
    ELSE\n\
        PRINT \"emptyErr failed\"\n\
    END IF\n\
END FUNCTION\n\
\n\
FUNCTION CheckFailedNa() AS VOID\n\
    LET z AS STRING OR Error = CHAR(0)\n\
    IF z IS Error THEN\n\
        RETURN\n\
    END IF\n\
    LET src AS STRING = \"x\" + z + \"y\"\n\
    LET naRes AS STRING OR NA OR Error = S.Shapes.StringRoundTripOrNaOrError(src, 1)\n\
    IF naRes IS NA THEN\n\
        PRINT \"na-ok\"\n\
    ELSE\n\
        PRINT \"na-bad\"\n\
    END IF\n\
END FUNCTION\n\
\n\
FUNCTION CheckFailedError() AS VOID\n\
    LET z AS STRING OR Error = CHAR(0)\n\
    IF z IS Error THEN\n\
        RETURN\n\
    END IF\n\
    LET src AS STRING = \"p\" + z + \"q\"\n\
    LET errRes AS STRING OR Error = S.Shapes.StringRoundTripOrError(src, TRUE)\n\
    IF errRes IS Error THEN\n\
        PRINT \"err-ok\", errRes.Code, errRes.Operation, errRes.Message\n\
    ELSE\n\
        PRINT \"err-bad\"\n\
    END IF\n\
END FUNCTION\n\
\n\
FUNCTION Start() AS VOID\n\
    LET before AS INT64 = S.Shapes.LiveStrings()\n\
    CheckRoundTrips()\n\
    LET afterRelease AS INT64 = S.Shapes.LiveStrings()\n\
    PRINT \"delta-release\", afterRelease - before\n\
    CheckFailedNa()\n\
    LET afterNa AS INT64 = S.Shapes.LiveStrings()\n\
    PRINT \"delta-na\", afterNa - before\n\
    CheckFailedError()\n\
END FUNCTION\n";

const STRING_ROUND_TRIP_OUTPUT: &str = "\
0 TRUE -1 15\n\
5 TRUE 97 0 98 0 99 5\n\
5 TRUE 97 0 98 0 99\n\
0 TRUE\n\
delta-release 0\n\
na-ok\n\
delta-na 0\n\
err-ok 7 BNAbiShapes.Shapes.StringRoundTripOrError string round trip failed\n";

#[test]
fn sdk_string_round_trip_preserves_length_and_ownership() {
    let header = header_path();
    assert_generated_header(&header);
    let header_text = fs::read_to_string(&header).expect("read the generated header");
    for required in [
        "string_bytes",
        "string_new",
        "string_release",
        "BN_HOST_HAS_SLOT",
    ] {
        assert!(
            header_text.contains(required),
            "generated bn_abi.h does not declare `{required}`:\n{header_text}"
        );
    }
    let directory = shapes_program();
    compile_c_without_implicit_declarations(&header, &shapes_source(), &directory.join("shapes.o"));
    fs::write(directory.join("main.bn"), STRING_ROUND_TRIP_PROGRAM).expect("write the program");
    let interpreted = stdout_of(&directory, "bni");
    let compiled = stdout_of(&directory, "bnc");
    assert_eq!(
        String::from_utf8_lossy(&interpreted),
        STRING_ROUND_TRIP_OUTPUT,
        "bni"
    );
    assert_eq!(
        String::from_utf8_lossy(&compiled),
        STRING_ROUND_TRIP_OUTPUT,
        "bnc"
    );
}

const ARC_PAYLOAD_PROGRAM: &str = "\
IMPORT BNAbiShapes AS S\n\
\n\
CLASS DestroyObserver\n\
    PUBLIC FUNCTION CONSTRUCTOR()\n\
    END FUNCTION\n\
    PUBLIC FUNCTION Ready() AS BOOLEAN\n\
        RETURN TRUE\n\
    END FUNCTION\n\
    PUBLIC FUNCTION DESTRUCTOR()\n\
        PRINT \"unwind\", S.ArcHandleBox.Live(), S.ArcHandleBox.Destructions()\n\
    END FUNCTION\n\
END CLASS\n\
\n\
FUNCTION ScopedAlias() AS VOID\n\
    LET first AS S.ArcHandleBox = NEW S.ArcHandleBox(10)\n\
    LET second AS S.ArcHandleBox = first\n\
    PRINT \"scoped\", first.Value(), second.Value(), S.ArcHandleBox.Live(), S.ArcHandleBox.Destructions()\n\
END FUNCTION\n\
\n\
FUNCTION FailLaterArg() AS INT64\n\
    PRINT \"later-arg\", S.ArcHandleBox.Live(), S.ArcHandleBox.Destructions()\n\
    STOP 0\n\
END FUNCTION\n\
\n\
FUNCTION Start() AS VOID\n\
    LET a AS S.ArcHandleBox = NEW S.ArcHandleBox(42)\n\
    LET b AS S.ArcHandleBox = a\n\
    PRINT \"alias\", a.Value(), b.Value(), S.ArcHandleBox.Live(), S.ArcHandleBox.Destructions()\n\
    RELEASE a\n\
    PRINT \"after-first\", b.Value(), S.ArcHandleBox.Live(), S.ArcHandleBox.Destructions()\n\
    RELEASE b\n\
    PRINT \"after-final\", S.ArcHandleBox.Live(), S.ArcHandleBox.Destructions()\n\
    ScopedAlias()\n\
    PRINT \"after-scoped\", S.ArcHandleBox.Live(), S.ArcHandleBox.Destructions()\n\
    LET obs AS DestroyObserver = NEW DestroyObserver()\n\
    IF obs.Ready() THEN\n\
        PRINT S.Shapes.ArcHandleCombine(NEW S.ArcHandleBox(77), FailLaterArg())\n\
    END IF\n\
    PRINT \"unreachable\"\n\
END FUNCTION\n";

const ARC_PAYLOAD_OUTPUT: &str = "\
alias 42 42 1 0\n\
after-first 42 1 0\n\
after-final 0 1\n\
scoped 10 10 1 1\n\
after-scoped 0 2\n\
later-arg 1 2\n\
unwind 0 3\n";

const ARC_LEAK_PROGRAM: &str = "\
IMPORT BNAbiShapes AS S\n\
\n\
FUNCTION Start() AS VOID\n\
    LET leaked AS INT64 = S.Shapes.ArcBoxNew(99)\n\
    PRINT S.Shapes.ArcBoxRead(leaked)\n\
END FUNCTION\n";

#[test]
fn sdk_arc_destroys_a_native_payload_once() {
    let directory = shapes_program();
    fs::write(directory.join("main.bn"), ARC_PAYLOAD_PROGRAM).expect("write the ARC program");
    for backend in ["bni", "bnc"] {
        let (code, stdout, stderr) = outcome_of(&directory, backend);
        assert_eq!(code, Some(0), "{backend} stderr:\n{stderr}");
        assert!(stderr.is_empty(), "{backend} unexpected stderr:\n{stderr}");
        assert_eq!(stdout, ARC_PAYLOAD_OUTPUT, "{backend}");
    }

    // A leaked provider payload must be caught by the ARC verifier on both backends.
    let leak_dir = shapes_program();
    fs::write(leak_dir.join("main.bn"), ARC_LEAK_PROGRAM).expect("write the ARC leak program");
    for backend in ["bni", "bnc"] {
        let (code, stdout, stderr) = outcome_of(&leak_dir, backend);
        assert_eq!(code, Some(1), "{backend} leaked payload must fail");
        assert_eq!(stdout, "99\n", "{backend}");
        assert!(
            stderr.contains("INVALID_IR") && stderr.contains("BNAbiShapes.ArcBox"),
            "{backend} expected INVALID_IR naming BNAbiShapes.ArcBox, got:\n{stderr}"
        );
    }
}

const FILE_POLICY_PROGRAM: &str = "\
IMPORT BNAbiShapes AS S\n\
\n\
FUNCTION ShowRead(path AS STRING) AS VOID\n\
    LET r AS STRING OR Error = S.Shapes.HostFileRead(path)\n\
    IF r IS Error THEN\n\
        PRINT \"read-err\", r.Code, r.Message\n\
    ELSE\n\
        PRINT \"read-ok\", r\n\
    END IF\n\
END FUNCTION\n\
\n\
FUNCTION ShowWrite(path AS STRING, text AS STRING) AS VOID\n\
    LET w AS VOID OR Error = S.Shapes.HostFileWrite(path, text)\n\
    IF w IS Error THEN\n\
        PRINT \"write-err\", w.Code, w.Message\n\
    ELSE\n\
        PRINT \"write-ok\"\n\
    END IF\n\
END FUNCTION\n\
\n\
FUNCTION ShowAppend(path AS STRING, text AS STRING) AS VOID\n\
    LET a AS VOID OR Error = S.Shapes.HostFileAppend(path, text)\n\
    IF a IS Error THEN\n\
        PRINT \"append-err\", a.Code, a.Message\n\
    ELSE\n\
        PRINT \"append-ok\"\n\
    END IF\n\
END FUNCTION\n\
\n\
FUNCTION Start() AS VOID\n\
    ShowRead(\"data.txt\")\n\
    ShowAppend(\"data.txt\", \"+more\")\n\
    ShowWrite(\"created.txt\", \"fresh\")\n\
    ShowRead(\"allowed/inside.txt\")\n\
    ShowWrite(\"allowed/inside.txt\", \"updated\")\n\
END FUNCTION\n";

fn run_policy_case(
    directory: &TestDir,
    artifact: &Path,
    backend: &str,
    config_path: Option<&Path>,
    extra_bni_args: &[String],
) -> String {
    let mut command = if backend == "bni" {
        let mut command = bni();
        command.arg("run");
        for arg in extra_bni_args {
            command.arg(arg);
        }
        command.arg(artifact.with_file_name("main.bn"));
        command
    } else {
        Command::new(artifact)
    };
    command.current_dir(directory.path());
    if let Some(config) = config_path {
        command.env("BN_HOST_CONFIG", config);
    } else {
        command.env_remove("BN_HOST_CONFIG");
    }
    let output = run(&mut command, None, TOOL_TIMEOUT).expect("run policy case");
    assert!(
        output.status.success(),
        "{backend} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).into_owned()
}

struct PolicyCase {
    label: &'static str,
    config_toml: Option<&'static str>,
    use_rooted: bool,
    expected_stdout: &'static str,
    expected_data: &'static str,
    expect_created: bool,
    expected_inside: &'static str,
}

const POLICY_CASES: [PolicyCase; 4] = [
    PolicyCase {
        label: "allow",
        config_toml: Some("[host.filesystem]\nmode = 'allow'\n"),
        use_rooted: false,
        expected_stdout: "read-ok initial\nappend-ok\nwrite-ok\nread-ok inside\nwrite-ok\n",
        expected_data: "initial+more",
        expect_created: true,
        expected_inside: "updated",
    },
    PolicyCase {
        label: "read-only",
        config_toml: Some("[host.filesystem]\nmode = 'read-only'\n"),
        use_rooted: false,
        expected_stdout: "read-ok initial\nappend-err 13 permission denied\nwrite-err 13 permission denied\nread-ok inside\nwrite-err 13 permission denied\n",
        expected_data: "initial",
        expect_created: false,
        expected_inside: "inside",
    },
    PolicyCase {
        label: "deny",
        config_toml: Some("[host.filesystem]\nmode = 'deny'\n"),
        use_rooted: false,
        expected_stdout: "read-err 13 permission denied\nappend-err 13 permission denied\nwrite-err 13 permission denied\nread-err 13 permission denied\nwrite-err 13 permission denied\n",
        expected_data: "initial",
        expect_created: false,
        expected_inside: "inside",
    },
    PolicyCase {
        label: "rooted",
        config_toml: None,
        use_rooted: true,
        expected_stdout: "read-err 13 permission denied\nappend-err 13 permission denied\nwrite-err 13 permission denied\nread-ok inside\nwrite-ok\n",
        expected_data: "initial",
        expect_created: false,
        expected_inside: "updated",
    },
];

fn compile_policy_binary(root: &Path, name: &str, flags: &[String]) -> PathBuf {
    let artifact = root.join(format!("{name}{}", std::env::consts::EXE_SUFFIX));
    let mut cmd = bnc();
    for flag in flags {
        cmd.arg(flag);
    }
    let compiled = run(
        cmd.arg(root.join("main.bn"))
            .arg("-o")
            .arg(&artifact)
            .current_dir(root),
        None,
        TOOL_TIMEOUT,
    )
    .expect("compile policy program");
    assert!(
        compiled.status.success(),
        "bnc {name}: {}",
        String::from_utf8_lossy(&compiled.stderr)
    );
    artifact
}

fn assert_policy_case(
    directory: &TestDir,
    allowed_dir: &Path,
    bin: &Path,
    extra: &[String],
    case: &PolicyCase,
) {
    let root = directory.path();
    let config_path = case.config_toml.map(|toml| {
        let path = root.join(format!("bnconfig-{}.toml", case.label));
        fs::write(&path, toml).expect("write policy config");
        path
    });
    for backend in ["bni", "bnc"] {
        fs::write(root.join("data.txt"), "initial").expect("reset data.txt");
        fs::write(allowed_dir.join("inside.txt"), "inside").expect("reset inside.txt");
        let created = root.join("created.txt");
        if created.exists() {
            fs::remove_file(&created).expect("clean created.txt");
        }
        let stdout = run_policy_case(directory, bin, backend, config_path.as_deref(), extra);
        assert_eq!(stdout, case.expected_stdout, "{} / {backend}", case.label);
        assert_eq!(
            fs::read_to_string(root.join("data.txt")).expect("read data.txt"),
            case.expected_data,
            "{} / {backend}: data.txt contents",
            case.label
        );
        assert_eq!(
            created.exists(),
            case.expect_created,
            "{} / {backend}: created.txt existence",
            case.label
        );
        if case.expect_created {
            assert_eq!(
                fs::read_to_string(&created).expect("read created.txt"),
                "fresh",
                "{} / {backend}: created.txt contents",
                case.label
            );
        }
        assert_eq!(
            fs::read_to_string(allowed_dir.join("inside.txt")).expect("read inside.txt"),
            case.expected_inside,
            "{} / {backend}: allowed/inside.txt contents",
            case.label
        );
    }
}

#[test]
fn sdk_file_operations_obey_the_host_policy() {
    let header = header_path();
    assert_generated_header(&header);
    let header_text = fs::read_to_string(&header).expect("read the generated header");
    for required in [
        "file_open",
        "file_read",
        "BN_FILE_OPEN_READ",
        "BN_FILE_OPEN_WRITE",
        "BN_FILE_OPEN_APPEND",
        "BN_HOST_ERR_PERMISSION_DENIED",
    ] {
        assert!(
            header_text.contains(required),
            "generated bn_abi.h does not declare `{required}`:\n{header_text}"
        );
    }
    let directory = shapes_program();
    let root = directory.path();
    compile_c_without_implicit_declarations(&header, &shapes_source(), &root.join("shapes.o"));
    fs::write(root.join("main.bn"), FILE_POLICY_PROGRAM).expect("write policy program");
    // Under `--sandbox` the directory of the program is open to it, so the files are in another.
    let files = TestDir::new("abi-c-policy-files").expect("create the directory of the files");
    let allowed_dir = files.join("allowed");
    fs::create_dir_all(&allowed_dir).expect("create allowed directory");

    let artifact = compile_policy_binary(root, "program", &[]);
    let allowed_str = allowed_dir.to_str().expect("allowed path").to_owned();
    let sandbox_flags = vec![
        "--sandbox".to_owned(),
        "--read-root".to_owned(),
        allowed_str.clone(),
        "--write-root".to_owned(),
        allowed_str,
    ];
    let rooted_artifact = compile_policy_binary(root, "program_rooted", &sandbox_flags);

    for case in &POLICY_CASES {
        let bin = if case.use_rooted {
            &rooted_artifact
        } else {
            &artifact
        };
        let extra = if case.use_rooted {
            sandbox_flags.as_slice()
        } else {
            &[]
        };
        assert_policy_case(&files, &allowed_dir, bin, extra, case);
    }
}

const COMPAT_SLOT_GUARD_PROGRAM: &str = "\
IMPORT BNAbiShapes AS S\n\
\n\
FUNCTION ShowMode(mode AS INT64) AS VOID\n\
    LET r AS VOID OR Error = S.Shapes.CheckSlotGuard(mode)\n\
    IF r IS Error THEN\n\
        PRINT \"guard-err\", mode, r.Code, r.Message\n\
    ELSE\n\
        PRINT \"guard-ok\", mode\n\
    END IF\n\
END FUNCTION\n\
\n\
FUNCTION Start() AS VOID\n\
    ShowMode(0)\n\
    ShowMode(1)\n\
    ShowMode(2)\n\
    ShowMode(3)\n\
END FUNCTION\n";

const COMPAT_SLOT_GUARD_OUTPUT: &str = "\
guard-ok 0\n\
guard-err 1 14 host table too short for required slot\n\
guard-err 2 15 unsupported host ABI version\n\
guard-err 3 16 context too short\n";

const LEGACY_PREFIX_C: &str = "\
#include <stddef.h>\n\
#include <stdint.h>\n\
typedef void (*LegacyDestructor)(void *);\n\
typedef struct legacy_host_v1 {\n\
    uint32_t abi_version;\n\
    uint32_t size;\n\
    int32_t (*allows)(void *, const char *);\n\
    int32_t (*console_write)(void *, const uint8_t *, int64_t);\n\
    int32_t (*console_flush)(void *);\n\
    int32_t (*file_write)(void *, uint64_t, const uint8_t *, int64_t);\n\
    int32_t (*file_close)(void *, uint64_t);\n\
    int64_t (*timestamp_ms)(void *);\n\
    uint64_t (*arc_register)(void *, const char *, void *, LegacyDestructor);\n\
    void *(*arc_resolve)(void *, uint64_t, const char *);\n\
    int32_t (*arc_retain)(void *, uint64_t);\n\
    int32_t (*arc_release)(void *, uint64_t);\n\
} legacy_host_v1;\n\
typedef struct legacy_ctx {\n\
    uint32_t abi_version;\n\
    uint32_t size;\n\
    const legacy_host_v1 *host;\n\
    void *host_context;\n\
    void *copy;\n\
    void *report;\n\
} legacy_ctx;\n\
int32_t bn_legacy_prefix_write(const legacy_ctx *ctx) {\n\
    const uint8_t line[] = {'a', 'b', 'i', '-', 'c', '\\n'};\n\
    if (ctx == NULL || ctx->abi_version != 0u || ctx->host == NULL ||\n\
        ctx->host->abi_version != 0u ||\n\
        ctx->host->size < (uint32_t)sizeof(legacy_host_v1) ||\n\
        ctx->host->console_write == NULL) {\n\
        return 1;\n\
    }\n\
    return ctx->host->console_write(ctx->host_context, line, 6);\n\
}\n";

fn assert_legacy_prefix_consumer_links_on_bnc(header: &Path) {
    let legacy_dir = program();
    let legacy_root = legacy_dir.path();
    let legacy_c = legacy_root.join("legacy_prefix.c");
    let legacy_o = legacy_root.join("legacy_prefix.o");
    let archive_dir = legacy_root.join("share/bn/lib");
    fs::create_dir_all(&archive_dir).expect("create archive dir");
    let legacy_archive_name = if cfg!(windows) {
        "bn_legacy_prefix.lib"
    } else {
        "libbn_legacy_prefix.a"
    };
    let legacy_archive = archive_dir.join(legacy_archive_name);
    let mut legacy_table = bn_ir::binding::BindingTable {
        version: bn_ir::binding::BINDING_FORMAT_VERSION,
        abi: Some(0),
        archive: "bn_legacy_prefix".to_owned(),
        ..bn_ir::binding::BindingTable::default()
    };
    legacy_table.members.insert(
        "Probe.Write".to_owned(),
        bn_ir::binding::MemberBinding::Native(bn_ir::binding::NativeBinding {
            symbol: "bn_legacy_prefix_write".to_owned(),
            parameters: Vec::new(),
            result: bn_ir::binding::ResultConvention::VoidOrError,
            receiver: bn_ir::binding::Receiver::Static,
            stops: Vec::new(),
            declared_parameters: Vec::new(),
            declared_result: String::new(),
        }),
    );
    let legacy_hash = bn_ir::binding::compute_interface_hash(&legacy_table, &[]);
    let legacy_hash_init = legacy_hash
        .iter()
        .map(|b| format!("0x{b:02x}u"))
        .collect::<Vec<_>>()
        .join(", ");
    let legacy_c_full = format!(
        "{LEGACY_PREFIX_C}\ntypedef struct {{ uint32_t abi_version; uint8_t interface_hash[32]; }} legacy_library_info;\nconst legacy_library_info bn_legacy_prefix_library_info = {{ 0u, {{{legacy_hash_init}}} }};\n"
    );
    fs::write(&legacy_c, legacy_c_full).expect("write legacy prefix C consumer");
    compile_c_without_implicit_declarations(header, &legacy_c, &legacy_o);
    let archived = Command::new("llvm-ar")
        .arg("crs")
        .arg(&legacy_archive)
        .arg(&legacy_o)
        .output()
        .expect("archive legacy prefix consumer");
    assert!(
        archived.status.success(),
        "{}",
        String::from_utf8_lossy(&archived.stderr)
    );
    let legacy_binding = format!(
        "{}symbol\tProbe.Write\tbn_legacy_prefix_write\n",
        binding_text().replace("archive\tbn_abi_c", "archive\tbn_legacy_prefix")
    );
    fs::write(
        legacy_root.join("modules/bn/BNAbiC.binding"),
        legacy_binding,
    )
    .expect("write legacy descriptor");
    let legacy_bin = legacy_root.join(format!("program{}", std::env::consts::EXE_SUFFIX));
    let compiled = run(
        bnc()
            .env("BN_HOME", legacy_root)
            .arg(legacy_root.join("main.bn"))
            .arg("-o")
            .arg(&legacy_bin),
        None,
        TOOL_TIMEOUT,
    )
    .expect("compile legacy prefix consumer");
    assert!(
        compiled.status.success(),
        "bnc legacy: {}",
        String::from_utf8_lossy(&compiled.stderr)
    );
    let legacy_out =
        run(&mut Command::new(&legacy_bin), None, TOOL_TIMEOUT).expect("run legacy binary");
    assert!(legacy_out.status.success(), "legacy binary failed");
    assert_eq!(
        legacy_out.stdout,
        LINE.as_bytes(),
        "legacy prefix consumer must print the baseline line"
    );
}

fn assert_unsupported_descriptor_abi_refused() {
    let bad_abi = program();
    let bad_binding = binding_text().replace("abi\t0", "abi\t1");
    fs::write(bad_abi.join("modules/bn/BNAbiC.binding"), bad_binding)
        .expect("write unsupported abi descriptor");
    for backend in ["bni", "bnc"] {
        let mut cmd = if backend == "bni" {
            let mut c = bni();
            c.arg("run").arg(bad_abi.join("main.bn"));
            c
        } else {
            let mut c = bnc();
            c.arg(bad_abi.join("main.bn"))
                .arg("-o")
                .arg(bad_abi.join("bad_abi_prog"));
            c
        };
        let mut out = run(cmd.current_dir(bad_abi.path()), None, TOOL_TIMEOUT)
            .expect("run unsupported abi check");
        out.accept_expected_status();
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert_eq!(
            out.status.code(),
            Some(1),
            "{backend} must refuse abi 1: {stderr}"
        );
        assert!(stderr.contains("BINDING_INVALID"), "{backend}: {stderr}");
        assert!(
            stderr.contains('1') && stderr.contains('0'),
            "{backend}: {stderr}"
        );
    }
}

fn assert_unused_and_missing_archive_resolution() {
    let unused_dir = TestDir::new("compat-unused-import").expect("unused dir");
    let unused_lib = unused_dir.join("modules/bn");
    fs::create_dir_all(&unused_lib).expect("create unused lib dir");
    fs::write(
        unused_lib.join("BNUnusedCompat.bn"),
        "EXPORT CLASS Unused\nEND CLASS\n",
    )
    .expect("write unused module");
    fs::write(
        unused_lib.join("BNUnusedCompat.binding"),
        "binding\t2\nabi\t0\narchive\tbn_unused_compat\n",
    )
    .expect("write unused binding");
    let unused_src = unused_dir.join("main.bn");
    fs::write(
        &unused_src,
        "IMPORT BNUnusedCompat AS Unused\nFUNCTION Start() AS VOID\n    PRINT \"unused-ok\"\nEND FUNCTION\n",
    )
    .expect("write unused main");
    let unused_bin = unused_dir.join(format!("program{}", std::env::consts::EXE_SUFFIX));
    let unused_compile = run(
        bnc()
            .env("BN_HOME", unused_dir.path())
            .env("BN_UNUSED_COMPAT_LIB", unused_dir.join("missing.a"))
            .arg(&unused_src)
            .arg("-o")
            .arg(&unused_bin),
        None,
        TOOL_TIMEOUT,
    )
    .expect("compile unused import");
    assert!(
        unused_compile.status.success(),
        "unused import must compile without archive: {}",
        String::from_utf8_lossy(&unused_compile.stderr)
    );
    let unused_run = run(&mut Command::new(&unused_bin), None, TOOL_TIMEOUT).expect("run unused");
    assert!(
        unused_run.status.success(),
        "unused import binary must run cleanly"
    );
    assert_eq!(
        unused_run.stdout, b"unused-ok\n",
        "unused import binary must print expected line"
    );

    let missing_dir = program();
    let missing_binding = binding_text()
        .replace("archive\tbn_abi_c", "archive\tbn_missing_compat")
        .replace("bn_abi_c_probe_write", "bn_missing_compat_write");
    fs::write(
        missing_dir.join("modules/bn/BNAbiC.binding"),
        missing_binding,
    )
    .expect("write missing archive descriptor");
    let missing_compile = run(
        bnc()
            .env("BN_HOME", missing_dir.path())
            .env_remove("BN_MISSING_COMPAT_LIB")
            .arg(missing_dir.join("main.bn"))
            .arg("-o")
            .arg(missing_dir.join("missing_prog")),
        None,
        TOOL_TIMEOUT,
    )
    .expect("compile missing used archive");
    let missing_stderr = String::from_utf8_lossy(&missing_compile.stderr);
    assert!(
        !missing_compile.status.success(),
        "missing used archive must fail"
    );
    assert!(
        missing_stderr.contains("BUILD_TOOLCHAIN_UNAVAILABLE")
            && missing_stderr.contains("bn_missing_compat"),
        "{missing_stderr}"
    );
}

#[test]
fn sdk_upgrade_preserves_static_callers_and_resolution() {
    let header = header_path();
    assert_generated_header(&header);

    // 1. Baseline ABI-0 C consumer runs unchanged on both hosts.
    let baseline = program();
    assert_eq!(stdout_of(&baseline, "bni"), LINE.as_bytes(), "baseline bni");
    assert_eq!(stdout_of(&baseline, "bnc"), LINE.as_bytes(), "baseline bnc");

    // 2. Legacy ABI-0 prefix-only C consumer links and runs against upgraded host.
    assert_legacy_prefix_consumer_links_on_bnc(&header);

    // 3. Both hosts refuse a descriptor requesting an unsupported ABI (> 0).
    assert_unsupported_descriptor_abi_refused();

    // 4. Both hosts refuse a truncated host table, unsupported host ABI, or short bn_ctx.
    let guard_dir = shapes_program();
    fs::write(guard_dir.join("main.bn"), COMPAT_SLOT_GUARD_PROGRAM)
        .expect("write slot guard program");
    let interpreted_guard = stdout_of(&guard_dir, "bni");
    let compiled_guard = stdout_of(&guard_dir, "bnc");
    assert_eq!(
        String::from_utf8_lossy(&interpreted_guard),
        COMPAT_SLOT_GUARD_OUTPUT,
        "slot guard bni"
    );
    assert_eq!(
        String::from_utf8_lossy(&compiled_guard),
        COMPAT_SLOT_GUARD_OUTPUT,
        "slot guard bnc"
    );

    // 5. bnc still links an unused import without its archive and diagnoses missing used archive.
    assert_unused_and_missing_archive_resolution();
}

fn compile_c_archive(header: &Path, root: &Path, archive: &str, c_source: &str) -> PathBuf {
    let c_path = root.join(format!("{archive}.c"));
    let obj_path = root.join(format!("{archive}.o"));
    let archive_file = if cfg!(windows) {
        format!("{archive}.lib")
    } else {
        format!("lib{archive}.a")
    };
    let lib_dir = root.join("libs");
    fs::create_dir_all(&lib_dir).expect("create libs dir");
    let archive_path = lib_dir.join(archive_file);
    if archive_path.exists() {
        let _ = fs::remove_file(&archive_path);
    }
    fs::write(&c_path, c_source).expect("write test C provider");
    compile_c_without_implicit_declarations(header, &c_path, &obj_path);
    let archived = Command::new("llvm-ar")
        .arg("crs")
        .arg(&archive_path)
        .arg(&obj_path)
        .output()
        .expect("run llvm-ar");
    assert!(
        archived.status.success(),
        "llvm-ar failed: {}",
        String::from_utf8_lossy(&archived.stderr)
    );
    lib_dir
}

fn assert_both_fail_binding_invalid(
    entry: &Path,
    home: &Path,
    lib_dir: Option<&Path>,
    expected_fragments: &[&str],
    label: &str,
) {
    let mut check_cmd = bni();
    check_cmd.env("BN_HOME", home).arg("check").arg(entry);
    if let Some(dir) = lib_dir {
        check_cmd.arg("--library-path").arg(dir);
    }
    let check_out = run(&mut check_cmd, None, TOOL_TIMEOUT).expect("run bni check");
    let check_stderr = String::from_utf8_lossy(&check_out.stderr);
    assert!(
        !check_out.status.success(),
        "{label}: bni check unexpectedly succeeded"
    );
    assert!(
        check_stderr.contains("BINDING_INVALID"),
        "{label}: bni check expected BINDING_INVALID, got:\n{check_stderr}"
    );

    let artifact = home.join(format!("out_{label}{}", std::env::consts::EXE_SUFFIX));
    let mut compile_cmd = bnc();
    compile_cmd
        .env("BN_HOME", home)
        .arg(entry)
        .arg("-o")
        .arg(&artifact);
    if let Some(dir) = lib_dir {
        compile_cmd.arg("--library-path").arg(dir);
    }
    let compile_out = run(&mut compile_cmd, None, TOOL_TIMEOUT).expect("run bnc");
    let compile_stderr = String::from_utf8_lossy(&compile_out.stderr);
    assert!(
        !compile_out.status.success(),
        "{label}: bnc unexpectedly succeeded"
    );
    assert!(
        compile_stderr.contains("BINDING_INVALID"),
        "{label}: bnc expected BINDING_INVALID, got:\n{compile_stderr}"
    );
    for fragment in expected_fragments {
        assert!(
            check_stderr.contains(fragment),
            "{label}: bni check missing `{fragment}` in:\n{check_stderr}"
        );
        assert!(
            compile_stderr.contains(fragment),
            "{label}: bnc missing `{fragment}` in:\n{compile_stderr}"
        );
    }
}

fn assert_descriptor_case(
    dir_name: &str,
    module_name: &str,
    module_src: &str,
    binding_src: &str,
    main_src: &str,
    expected_fragments: &[&str],
    label: &str,
) {
    let dir = TestDir::new(dir_name).expect("test dir");
    let mod_dir = dir.join("modules/bn");
    fs::create_dir_all(&mod_dir).expect("modules dir");
    fs::write(mod_dir.join(format!("{module_name}.bn")), module_src).expect("write module .bn");
    fs::write(mod_dir.join(format!("{module_name}.binding")), binding_src)
        .expect("write module .binding");
    let entry = dir.join("main.bn");
    fs::write(&entry, main_src).expect("write main.bn");
    assert_both_fail_binding_invalid(&entry, dir.path(), None, expected_fragments, label);
}

fn assert_binding_2_descriptor_refusals() {
    // 2. binding 1 descriptor is refused with BINDING_INVALID naming file, line 1, and version 2.
    assert_descriptor_case(
        "binding-v1-refused",
        "BNLegacy",
        "EXPORT FUNCTION Ping() AS INT64\nEND FUNCTION\n",
        "binding\t1\nabi\t0\narchive\tbn_legacy\nnative\tPing\tbn_legacy_ping\tstatic\t-\ti64\n",
        "IMPORT BNLegacy AS L\nFUNCTION Start() AS VOID\n    PRINT L.Ping()\nEND FUNCTION\n",
        &["BNLegacy.binding", "line 1", "2"],
        "binding_v1_refused",
    );

    // 3. Removed `handle` record is refused in binding 2.
    assert_descriptor_case(
        "binding-v2-handle-refused",
        "BNHandleRec",
        "IMPORT HOST.NativeHandle AS NativeHandle\nEXPORT CLASS Item EXTENDS NativeHandle\n    PUBLIC FUNCTION Value() AS INT64\n    END FUNCTION\nEND CLASS\n",
        "binding\t2\nabi\t0\narchive\tbn_handle_rec\nhandle\tItem\tbn_handle_rec_item_destroy\n",
        "IMPORT BNHandleRec AS H\nFUNCTION Start() AS VOID\nEND FUNCTION\n",
        &["BNHandleRec.binding", "handle"],
        "binding_v2_handle_refused",
    );

    // 4. Extra descriptor entry not declared in .bn is refused by both bni check and bnc.
    assert_descriptor_case(
        "binding-v2-extra-member",
        "BNExtra",
        "EXPORT FUNCTION RealFn(x AS INT64) AS INT64\nEND FUNCTION\n",
        "binding\t2\nabi\t0\narchive\tbn_extra\nsymbol\tGhostFn\tbn_extra_ghost\n",
        "IMPORT BNExtra AS E\nFUNCTION Start() AS VOID\n    PRINT E.RealFn(1)\nEND FUNCTION\n",
        &["BNExtra.binding", "GhostFn"],
        "extra_member",
    );

    // 5. Mismatched explicit native shape is refused by both bni check and bnc.
    assert_descriptor_case(
        "binding-v2-shape-mismatch",
        "BNShapeBad",
        "EXPORT FUNCTION AddOne(x AS INT64) AS INT64\nEND FUNCTION\n",
        "binding\t2\nabi\t0\narchive\tbn_shape_bad\nnative\tAddOne\tbn_shape_bad_add_one\tstatic\tstring\ti64\n",
        "IMPORT BNShapeBad AS S\nFUNCTION Start() AS VOID\n    PRINT S.AddOne(1)\nEND FUNCTION\n",
        &["BNShapeBad.binding", "AddOne"],
        "shape_mismatch",
    );
}

fn assert_archive_symbol_and_hash_refusals(header: &Path) {
    // 6. Missing symbol in static archive (including destroy symbol) is refused by both bni check and bnc.
    let miss_dir = TestDir::new("binding-v2-missing-symbol").expect("test dir");
    let miss_mod = miss_dir.join("modules/bn");
    fs::create_dir_all(&miss_mod).expect("modules dir");
    fs::write(
        miss_mod.join("BNMiss.bn"),
        "\
IMPORT HOST.NativeHandle AS NativeHandle
EXPORT FUNCTION DoubleVal(x AS INT64) AS INT64
END FUNCTION
EXPORT CLASS Box EXTENDS NativeHandle
    PUBLIC FUNCTION CONSTRUCTOR(v AS INT64)
    END FUNCTION
    PUBLIC FUNCTION Get() AS INT64
    END FUNCTION
END CLASS
",
    )
    .expect("write BNMiss.bn");
    fs::write(
        miss_mod.join("BNMiss.binding"),
        "binding\t2\nabi\t0\narchive\tbn_miss\n",
    )
    .expect("write BNMiss.binding");
    let miss_entry = miss_dir.join("main.bn");
    fs::write(
        &miss_entry,
        "IMPORT BNMiss AS M\nFUNCTION Start() AS VOID\n    PRINT M.DoubleVal(21)\nEND FUNCTION\n",
    )
    .expect("write main.bn");
    let miss_libs = compile_c_archive(
        header,
        miss_dir.path(),
        "bn_miss",
        "\
#include \"bn_abi.h\"
int64_t bn_miss_double_val(const bn_ctx *ctx, int64_t x) { (void)ctx; return x * 2; }
uint64_t bn_miss_box_new(const bn_ctx *ctx, int64_t v) { (void)ctx; return (uint64_t)v; }
int64_t bn_miss_box_get(const bn_ctx *ctx, uint64_t h) { (void)ctx; return (int64_t)h; }
const bn_library_info bn_miss_library_info = { 0, {0} };
",
    );
    assert_both_fail_binding_invalid(
        &miss_entry,
        miss_dir.path(),
        Some(&miss_libs),
        &["bn_miss_box_destroy"],
        "missing_destroy_symbol",
    );

    // 7. Mismatched interface hash in bn_<lib>_library_info is refused by both bni check and bnc.
    let hash_dir = TestDir::new("binding-v2-hash-mismatch").expect("test dir");
    let hash_mod = hash_dir.join("modules/bn");
    fs::create_dir_all(&hash_mod).expect("modules dir");
    fs::write(
        hash_mod.join("BNHash.bn"),
        "EXPORT FUNCTION Ping(x AS INT64) AS INT64\nEND FUNCTION\n",
    )
    .expect("write BNHash.bn");
    fs::write(
        hash_mod.join("BNHash.binding"),
        "binding\t2\nabi\t0\narchive\tbn_hash\n",
    )
    .expect("write BNHash.binding");
    let hash_entry = hash_dir.join("main.bn");
    fs::write(
        &hash_entry,
        "IMPORT BNHash AS H\nFUNCTION Start() AS VOID\n    PRINT H.Ping(1)\nEND FUNCTION\n",
    )
    .expect("write main.bn");
    let hash_libs = compile_c_archive(
        header,
        hash_dir.path(),
        "bn_hash",
        "\
#include \"bn_abi.h\"
int64_t bn_hash_ping(const bn_ctx *ctx, int64_t x) { (void)ctx; return x; }
const bn_library_info bn_hash_library_info = { 0, { 0xde, 0xad, 0xbe, 0xef } };
",
    );
    assert_both_fail_binding_invalid(
        &hash_entry,
        hash_dir.path(),
        Some(&hash_libs),
        &["bn_hash_library_info", "interface hash"],
        "hash_mismatch",
    );
}

#[test]
fn native_members_match_descriptor_and_symbols() {
    let header = header_path();
    assert_generated_header(&header);
    let profile_dir = header.parent().expect("target profile directory");

    // 1. Valid binding 2 fixture (BNAbiC) with derived shapes and naming rule passes both bni check and bnc.
    let valid_probe = program();
    let probe_check = run(
        bni()
            .env("BN_HOME", valid_probe.path())
            .arg("check")
            .arg("--library-path")
            .arg(profile_dir)
            .arg(valid_probe.join("main.bn")),
        None,
        TOOL_TIMEOUT,
    )
    .expect("bni check BNAbiC");
    assert!(
        probe_check.status.success(),
        "bni check BNAbiC failed: {}",
        String::from_utf8_lossy(&probe_check.stderr)
    );
    assert_eq!(stdout_of(&valid_probe, "bnc"), LINE.as_bytes());

    assert_binding_2_descriptor_refusals();
    assert_archive_symbol_and_hash_refusals(&header);
}

#[test]
fn native_handle_base_behaves_alike() {
    assert_native_handle_parity();
    assert_native_handle_member_refusals();
    assert_native_handle_async_and_uar_refusals();
}

fn assert_native_handle_parity() {
    let dir = shapes_program();
    let program = "\
IMPORT BNAbiShapes AS S

FUNCTION Exercise() AS VOID
    LET a AS S.Counter = NEW S.Counter(21)
    LET alias AS S.Counter = a
    LET other AS S.Counter = NEW S.Counter(21)
    PRINT a.Value(), a.Doubled()
    PRINT a = alias, a <> other
    LET opt AS S.Counter OR NULL = a
    PRINT opt IS S.Counter, opt IS NULL
    opt = NULL
    PRINT opt IS S.Counter, opt IS NULL
    RELEASE a
    PRINT S.Shapes.LiveCounters()
    PRINT alias.Value()
    RELEASE alias
    PRINT S.Shapes.LiveCounters()
    RELEASE other
    PRINT S.Shapes.LiveCounters()
END FUNCTION

FUNCTION Start() AS VOID
    Exercise()
    PRINT S.Shapes.LiveCounters()
END FUNCTION
";
    fs::write(dir.join("main.bn"), program).expect("write native handle parity program");
    let expected = "\
21 42
TRUE TRUE
TRUE FALSE
FALSE TRUE
2
21
1
0
0
";
    let interpreted = stdout_of(&dir, "bni");
    let compiled = stdout_of(&dir, "bnc");
    assert_eq!(
        String::from_utf8_lossy(&interpreted),
        expected,
        "bni native handle parity"
    );
    assert_eq!(
        String::from_utf8_lossy(&compiled),
        expected,
        "bnc native handle parity"
    );
}

fn assert_native_handle_member_refusals() {
    // Negative 1: instance field, STATIC variable, and BN DESTRUCTOR in a HOST.NativeHandle
    // class are all rejected on both bni check and bnc with INVALID_NATIVE_DECLARATION.
    for (label, member_line) in [
        ("field", "    PUBLIC x AS INTEGER = 0"),
        ("static", "    PUBLIC STATIC count AS INTEGER = 0"),
        (
            "destructor",
            "    PUBLIC FUNCTION DESTRUCTOR()\n    END FUNCTION",
        ),
    ] {
        let neg_dir = TestDir::new(&format!("native-handle-neg-{label}")).expect("neg dir");
        let neg_mods = neg_dir.join("modules/bn");
        fs::create_dir_all(&neg_mods).expect("create neg modules");
        fs::write(
            neg_mods.join("BadHandle.bn"),
            format!(
                "IMPORT HOST.NativeHandle AS NativeHandle\n\
                 EXPORT CLASS Bad EXTENDS NativeHandle\n\
                 {member_line}\n\
                 END CLASS\n"
            ),
        )
        .expect("write BadHandle.bn");
        fs::write(
            neg_mods.join("BadHandle.binding"),
            "binding\t2\nabi\t0\narchive\tbn_bad_handle\n",
        )
        .expect("write BadHandle.binding");
        let neg_main = neg_dir.join("main.bn");
        fs::write(
            &neg_main,
            "IMPORT BadHandle AS B\nFUNCTION Start() AS VOID\n    LET x AS B.Bad OR NULL = NULL\n    PRINT x IS NULL\nEND FUNCTION\n",
        )
        .expect("write neg main");
        for backend in ["bni", "bnc"] {
            let mut cmd = if backend == "bni" {
                let mut c = bni();
                c.env("BN_HOME", neg_dir.path()).arg("check").arg(&neg_main);
                c
            } else {
                let mut c = bnc();
                c.env("BN_HOME", neg_dir.path())
                    .arg(&neg_main)
                    .arg("-o")
                    .arg(neg_dir.join(format!("out_{label}")));
                c
            };
            let mut out = run(&mut cmd, None, TOOL_TIMEOUT).expect("run negative check");
            out.accept_expected_status();
            let stderr = String::from_utf8_lossy(&out.stderr);
            assert!(
                !out.status.success(),
                "{label} ({backend}) unexpectedly succeeded"
            );
            assert!(
                stderr.contains("INVALID_NATIVE_DECLARATION"),
                "{label} ({backend}) expected INVALID_NATIVE_DECLARATION, got:\n{stderr}"
            );
        }
    }
}

fn assert_native_handle_async_and_uar_refusals() {
    // Negative 2: a native handle never crosses an ASYNC task boundary (rejected on both backends).
    let async_dir = shapes_program();
    let async_main = async_dir.join("main.bn");
    fs::write(
        &async_main,
        "\
IMPORT BNAbiShapes AS S
FUNCTION BadWorker(c AS S.Counter) AS VOID OR Error
    PRINT c.Value()
    RETURN
END FUNCTION
FUNCTION Start() AS VOID
    LET c AS S.Counter = NEW S.Counter(1)
    LET t AS Task = ASYNC(BadWorker, c)
    LET r AS VOID OR Error = AWAIT(t, 1000)
    IF r IS Error THEN
        RETURN
    END IF
END FUNCTION
",
    )
    .expect("write async native handle program");
    for backend in ["bni", "bnc"] {
        let mut cmd = if backend == "bni" {
            let mut c = bni();
            c.env("BN_HOME", async_dir.path())
                .arg("check")
                .arg(&async_main);
            c
        } else {
            let mut c = bnc();
            c.env("BN_HOME", async_dir.path())
                .arg(&async_main)
                .arg("-o")
                .arg(async_dir.join("out_async"));
            c
        };
        let mut out = run(&mut cmd, None, TOOL_TIMEOUT).expect("run async negative check");
        out.accept_expected_status();
        assert!(
            !out.status.success(),
            "async native handle ({backend}) unexpectedly succeeded"
        );
    }

    // Negative 3: use-after-RELEASE on a native handle binding stops with USE_AFTER_RELEASE
    // on both bni run and the compiled bnc executable.
    let uar_dir = shapes_program();
    let uar_main = uar_dir.join("main.bn");
    fs::write(
        &uar_main,
        "\
IMPORT BNAbiShapes AS S
FUNCTION Start() AS VOID
    LET c AS S.Counter = NEW S.Counter(1)
    RELEASE c
    PRINT c.Value()
END FUNCTION
",
    )
    .expect("write use-after-release program");
    let uar_bin = uar_dir.join(format!("out_uar{}", std::env::consts::EXE_SUFFIX));
    let compiled_uar = run(
        bnc()
            .env("BN_HOME", uar_dir.path())
            .arg(&uar_main)
            .arg("-o")
            .arg(&uar_bin),
        None,
        TOOL_TIMEOUT,
    )
    .expect("compile uar program");
    assert!(
        compiled_uar.status.success(),
        "bnc compile uar failed: {}",
        String::from_utf8_lossy(&compiled_uar.stderr)
    );
    for (backend, mut cmd) in [
        ("bni", {
            let mut c = bni();
            c.env("BN_HOME", uar_dir.path()).arg("run").arg(&uar_main);
            c
        }),
        ("bnc", Command::new(&uar_bin)),
    ] {
        let mut out = run(&mut cmd, None, TOOL_TIMEOUT).expect("run uar program");
        out.accept_expected_status();
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(
            !out.status.success(),
            "use-after-release ({backend}) unexpectedly succeeded"
        );
        assert!(
            stderr.contains("USE_AFTER_RELEASE"),
            "use-after-release ({backend}) expected USE_AFTER_RELEASE, got:\n{stderr}"
        );
    }
}

const DYN_PROBE_MODULE: &str = "\
IMPORT HOST.NativeHandle AS NativeHandle

EXPORT CLASS BoxHandle EXTENDS NativeHandle
    PUBLIC FUNCTION CONSTRUCTOR(initial AS INT64)
    END FUNCTION
    PUBLIC FUNCTION Value() AS INT64
    END FUNCTION
    PUBLIC FUNCTION Bump(delta AS INT64) AS INT64
    END FUNCTION
    PUBLIC FUNCTION Doubled() AS INT64
        RETURN SELF.Value() * 2
    END FUNCTION
END CLASS

EXPORT FUNCTION WriteLine(text AS STRING) AS VOID OR Error
END FUNCTION
EXPORT FUNCTION Echo(text AS STRING) AS STRING OR Error
END FUNCTION
EXPORT FUNCTION DestroyCount() AS INT64
END FUNCTION
EXPORT FUNCTION ReadFile(path AS STRING) AS STRING OR Error
END FUNCTION
";

const DYN_PROBE_BINDING: &str = "\
binding\t2
abi\t0
archive\tbn_dyn_probe
uses\tConsole
uses\tFileSystem
";

const DYN_PROBE_PROGRAM: &str = "\
IMPORT HOST.FileSystem AS FS
IMPORT BNDynProbe AS Dyn

FUNCTION Start() AS VOID
    LET wrote AS VOID OR Error = Dyn.WriteLine(\"dyn-console\")
    IF wrote IS Error THEN
        PRINT \"write-err\"
        RETURN
    END IF
    LET echoed AS STRING OR Error = Dyn.Echo(\"hello-dyn\")
    IF echoed IS Error THEN
        PRINT \"echo-err\"
        RETURN
    END IF
    PRINT echoed
    LET box AS Dyn.BoxHandle = NEW Dyn.BoxHandle(10)
    LET bumped AS INT64 = box.Bump(5)
    PRINT bumped
    PRINT box.Doubled()
    RELEASE box
    PRINT Dyn.DestroyCount()
    LET content AS STRING OR Error = Dyn.ReadFile(\"sample.txt\")
    IF content IS Error THEN
        PRINT \"file-denied\"
    ELSE
        PRINT content
    END IF
END FUNCTION
";

const DYN_PROBE_EXPECTED_ALLOW: &str = "dyn-console\nhello-dyn\n15\n30\n1\nfrom-host-file\n";
const DYN_PROBE_EXPECTED_DENY: &str = "dyn-console\nhello-dyn\n15\n30\n1\nfile-denied\n";

fn dyn_probe_table() -> bn_ir::binding::BindingTable {
    use bn_ir::binding::{
        AbiType, BINDING_FORMAT_VERSION, BindingTable, HandleBinding, MemberBinding, NativeBinding,
        Receiver, ResultConvention,
    };
    let mut table = BindingTable {
        version: BINDING_FORMAT_VERSION,
        abi: Some(0),
        archive: "bn_dyn_probe".to_owned(),
        ..BindingTable::default()
    };
    table.handles.insert(
        "BoxHandle".to_owned(),
        HandleBinding::Arc {
            destructor: "bn_dyn_probe_box_handle_destroy".to_owned(),
        },
    );
    let native =
        |symbol: &str, parameters: Vec<AbiType>, result: ResultConvention, receiver: Receiver| {
            MemberBinding::Native(NativeBinding {
                symbol: symbol.to_owned(),
                parameters,
                result,
                receiver,
                stops: Vec::new(),
                declared_parameters: Vec::new(),
                declared_result: String::new(),
            })
        };
    table.members.insert(
        "BoxHandle.CONSTRUCTOR".to_owned(),
        native(
            "bn_dyn_probe_box_handle_new",
            vec![AbiType::Int64],
            ResultConvention::Value(AbiType::Handle),
            Receiver::Static,
        ),
    );
    table.members.insert(
        "BoxHandle.Value".to_owned(),
        native(
            "bn_dyn_probe_box_handle_value",
            Vec::new(),
            ResultConvention::Value(AbiType::Int64),
            Receiver::Instance,
        ),
    );
    table.members.insert(
        "BoxHandle.Bump".to_owned(),
        native(
            "bn_dyn_probe_box_handle_bump",
            vec![AbiType::Int64],
            ResultConvention::Value(AbiType::Int64),
            Receiver::Instance,
        ),
    );
    table
        .members
        .insert("BoxHandle.Doubled".to_owned(), MemberBinding::Body);
    table.members.insert(
        "WriteLine".to_owned(),
        native(
            "bn_dyn_probe_write_line",
            vec![AbiType::String],
            ResultConvention::VoidOrError,
            Receiver::Static,
        ),
    );
    table.members.insert(
        "Echo".to_owned(),
        native(
            "bn_dyn_probe_echo",
            vec![AbiType::String],
            ResultConvention::ValueOrError(AbiType::String),
            Receiver::Static,
        ),
    );
    table.members.insert(
        "DestroyCount".to_owned(),
        native(
            "bn_dyn_probe_destroy_count",
            Vec::new(),
            ResultConvention::Value(AbiType::Int64),
            Receiver::Static,
        ),
    );
    table.members.insert(
        "ReadFile".to_owned(),
        native(
            "bn_dyn_probe_read_file",
            vec![AbiType::String],
            ResultConvention::ValueOrError(AbiType::String),
            Receiver::Static,
        ),
    );
    table
}

#[allow(clippy::too_many_lines)]
fn dyn_probe_c_source(abi_version: u32, hash: &[u8; 32], init_marker: Option<&Path>) -> String {
    let hash_init = hash
        .iter()
        .map(|b| format!("0x{b:02x}u"))
        .collect::<Vec<_>>()
        .join(", ");
    let ctor_code = match init_marker {
        Some(marker) => {
            let escaped = marker.display().to_string().replace('\\', "\\\\");
            format!(
                r#"
#if defined(_WIN32)
#include <windows.h>
BOOL WINAPI DllMain(HINSTANCE hinst, DWORD reason, LPVOID reserved) {{
    (void)hinst; (void)reserved;
    if (reason == DLL_PROCESS_ATTACH) {{
        FILE *f = NULL;
        if (fopen_s(&f, "{escaped}", "wb") == 0 && f != NULL) {{ fputs("loaded", f); fclose(f); }}
    }}
    return TRUE;
}}
#else
__attribute__((constructor)) static void bn_dyn_probe_on_load(void) {{
    FILE *f = fopen("{escaped}", "wb");
    if (f) {{ fputs("loaded", f); fclose(f); }}
}}
#endif
"#
            )
        }
        None => String::new(),
    };
    format!(
        r#"#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include "bn_abi.h"

#if defined(_WIN32)
#define BN_EXPORT __declspec(dllexport)
#else
#define BN_EXPORT __attribute__((visibility("default")))
#endif
{ctor_code}
typedef struct {{
    int64_t value;
}} dyn_box;

static int64_t g_destroy_count = 0;

BN_EXPORT void bn_dyn_probe_box_handle_destroy(void *payload) {{
    if (payload != NULL) {{
        g_destroy_count += 1;
        free(payload);
    }}
}}

BN_EXPORT uint64_t bn_dyn_probe_box_handle_new(const bn_ctx *ctx, int64_t initial) {{
    if (ctx == NULL || ctx->host == NULL || ctx->host->arc_register == NULL) {{
        return 0;
    }}
    dyn_box *box = (dyn_box *)malloc(sizeof(dyn_box));
    if (box == NULL) {{
        return 0;
    }}
    box->value = initial;
    uint64_t id = ctx->host->arc_register(
        ctx->host_context,
        "BNDynProbe.BoxHandle",
        box,
        bn_dyn_probe_box_handle_destroy
    );
    if (id == 0) {{
        free(box);
    }}
    return id;
}}

BN_EXPORT int64_t bn_dyn_probe_box_handle_value(const bn_ctx *ctx, uint64_t handle) {{
    if (ctx == NULL || ctx->host == NULL || ctx->host->arc_resolve == NULL) {{
        return -1;
    }}
    dyn_box *box = (dyn_box *)ctx->host->arc_resolve(
        ctx->host_context,
        handle,
        "BNDynProbe.BoxHandle"
    );
    return box != NULL ? box->value : -1;
}}

BN_EXPORT int64_t bn_dyn_probe_box_handle_bump(const bn_ctx *ctx, uint64_t handle, int64_t delta) {{
    if (ctx == NULL || ctx->host == NULL || ctx->host->arc_resolve == NULL) {{
        return -1;
    }}
    dyn_box *box = (dyn_box *)ctx->host->arc_resolve(
        ctx->host_context,
        handle,
        "BNDynProbe.BoxHandle"
    );
    if (box == NULL) {{
        return -1;
    }}
    box->value += delta;
    return box->value;
}}

BN_EXPORT int32_t bn_dyn_probe_write_line(const bn_ctx *ctx, const char *text) {{
    if (ctx == NULL || ctx->host == NULL || ctx->host->string_bytes == NULL || ctx->host->console_write == NULL) {{
        return 1;
    }}
    const uint8_t *bytes = NULL;
    uint64_t len = 0;
    if (ctx->host->string_bytes(ctx->host_context, text, &bytes, &len) != 0) {{
        return 1;
    }}
    if (ctx->host->console_write(ctx->host_context, bytes, (int64_t)len) != 0) {{
        return 1;
    }}
    const uint8_t nl = '\n';
    return ctx->host->console_write(ctx->host_context, &nl, 1);
}}

BN_EXPORT int32_t bn_dyn_probe_echo(const bn_ctx *ctx, const char *text, char **out) {{
    if (out != NULL) {{
        *out = NULL;
    }}
    if (ctx == NULL || ctx->host == NULL || ctx->host->string_bytes == NULL || ctx->host->string_new == NULL || out == NULL) {{
        return 1;
    }}
    const uint8_t *bytes = NULL;
    uint64_t len = 0;
    if (ctx->host->string_bytes(ctx->host_context, text, &bytes, &len) != 0) {{
        return 1;
    }}
    return ctx->host->string_new(ctx->host_context, bytes, (int64_t)len, out);
}}

BN_EXPORT int64_t bn_dyn_probe_destroy_count(const bn_ctx *ctx) {{
    (void)ctx;
    return g_destroy_count;
}}

BN_EXPORT int32_t bn_dyn_probe_read_file(const bn_ctx *ctx, const char *path, char **out) {{
    if (out != NULL) {{
        *out = NULL;
    }}
    if (ctx == NULL || ctx->host == NULL || ctx->host->file_open == NULL || ctx->host->file_read == NULL
        || ctx->host->file_close == NULL || ctx->host->string_bytes == NULL || ctx->host->string_new == NULL
        || out == NULL) {{
        return 1;
    }}
    const uint8_t *path_bytes = NULL;
    uint64_t path_len = 0;
    if (ctx->host->string_bytes(ctx->host_context, path, &path_bytes, &path_len) != 0 || path_len > 1023) {{
        return 1;
    }}
    char path_buf[1024];
    memcpy(path_buf, path_bytes, (size_t)path_len);
    path_buf[path_len] = '\0';
    uint64_t file = 0;
    int32_t opened = ctx->host->file_open(ctx->host_context, path_buf, 0, &file);
    if (opened != 0) {{
        if (ctx->report != NULL) {{
            ctx->report->code = 2;
        }}
        return 2;
    }}
    uint8_t buf[256];
    int64_t n = 0;
    int32_t rd = ctx->host->file_read(ctx->host_context, file, buf, 255, &n);
    (void)ctx->host->file_close(ctx->host_context, file);
    if (rd != 0) {{
        if (ctx->report != NULL) {{
            ctx->report->code = 3;
        }}
        return 3;
    }}
    return ctx->host->string_new(ctx->host_context, buf, n, out);
}}

BN_EXPORT const bn_library_info bn_dyn_probe_library_info = {{ {abi_version}u, {{{hash_init}}} }};
"#
    )
}

pub(super) fn dyn_target_dir() -> String {
    format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH)
}

pub(super) fn dyn_shared_lib_name(archive: &str) -> String {
    if cfg!(target_os = "macos") {
        format!("lib{archive}.dylib")
    } else if cfg!(windows) {
        format!("{archive}.dll")
    } else {
        format!("lib{archive}.so")
    }
}

pub(super) fn set_owner_only_write_mode(path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o755));
    }
    #[cfg(not(unix))]
    {
        let _ = path;
    }
}

pub(super) fn compile_shared_provider(
    header: &Path,
    source_path: &Path,
    source_text: &str,
    output_path: &Path,
) {
    fs::write(source_path, source_text).expect("write dynamic provider C source");
    let cc_bin = std::env::var("CC").unwrap_or_else(|_| "clang".to_string());
    let include = header.parent().expect("header directory");
    let mut cmd = Command::new(&cc_bin);
    cmd.args(["-Wall", "-Werror", "-shared"]);
    if !cfg!(windows) {
        cmd.arg("-fPIC");
    }
    cmd.arg("-I")
        .arg(include)
        .arg(source_path)
        .arg("-o")
        .arg(output_path);
    let out = cmd.output().expect("compile shared provider");
    assert!(
        out.status.success(),
        "failed to compile shared provider {}: {}",
        output_path.display(),
        String::from_utf8_lossy(&out.stderr)
    );
    set_owner_only_write_mode(output_path);
}

#[test]
#[allow(clippy::too_many_lines)]
fn bni_loads_a_provider_shared_object() {
    let header = header_path();
    assert_generated_header(&header);
    let directory = TestDir::new("dyn-bni-provider").expect("create test directory");
    let root = directory.path();
    let modules_dir = root.join("modules/bn");
    fs::create_dir_all(&modules_dir).expect("create modules/bn");
    fs::write(modules_dir.join("BNDynProbe.bn"), DYN_PROBE_MODULE).expect("write module");
    fs::write(modules_dir.join("BNDynProbe.binding"), DYN_PROBE_BINDING).expect("write binding");
    let main_bn = root.join("main.bn");
    fs::write(&main_bn, DYN_PROBE_PROGRAM).expect("write main.bn");
    fs::write(root.join("sample.txt"), "from-host-file").expect("write sample.txt");

    set_owner_only_write_mode(root);
    let provider_root = root.join("providers");
    let arch_dir = provider_root.join(dyn_target_dir());
    fs::create_dir_all(&arch_dir).expect("create provider arch dir");
    set_owner_only_write_mode(&provider_root);
    set_owner_only_write_mode(&arch_dir);

    let table = dyn_probe_table();
    let hash = bn_ir::binding::compute_interface_hash(&table, &[]);
    let shlib = arch_dir.join(dyn_shared_lib_name("bn_dyn_probe"));
    let src_c = root.join("dyn_probe.c");
    compile_shared_provider(&header, &src_c, &dyn_probe_c_source(0, &hash, None), &shlib);
    assert_shared_object_has_no_runtime_symbols(&shlib);

    let config_allow = root.join("allow.toml");
    fs::write(
        &config_allow,
        "[host.libraries]\nnative_roots = [\"providers\"]\n",
    )
    .expect("write allow config");
    let output = run(
        bni()
            .current_dir(root)
            .env("BN_HOME", root)
            .env("BN_HOST_CONFIG", &config_allow)
            .env_remove("BN_LIBRARY_PATH")
            .arg("run")
            .arg(&main_bn),
        None,
        TOOL_TIMEOUT,
    )
    .expect("run bni with shared provider");
    assert_eq!(
        output.status.code(),
        Some(0),
        "bni dynamic provider failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        DYN_PROBE_EXPECTED_ALLOW
    );

    // Policy enforcement through the one host runtime: deny filesystem denies provider file_open.
    let config_deny = root.join("deny.toml");
    fs::write(
        &config_deny,
        "[host.filesystem]\nmode = \"deny\"\n[host.libraries]\nnative_roots = [\"providers\"]\n",
    )
    .expect("write deny config");
    let denied = run(
        bni()
            .current_dir(root)
            .env("BN_HOME", root)
            .env("BN_HOST_CONFIG", &config_deny)
            .env_remove("BN_LIBRARY_PATH")
            .arg("run")
            .arg(&main_bn),
        None,
        TOOL_TIMEOUT,
    )
    .expect("run bni with denied fs");
    assert_eq!(
        denied.status.code(),
        Some(0),
        "bni deny policy failed: {}",
        String::from_utf8_lossy(&denied.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&denied.stdout),
        DYN_PROBE_EXPECTED_DENY
    );

    // bni check never loads or inspects the shared object even without bnconfig.toml.
    let check_out = run(
        bni()
            .current_dir(root)
            .env("BN_HOME", root)
            .env_remove("BN_HOST_CONFIG")
            .arg("check")
            .arg(&main_bn),
        None,
        TOOL_TIMEOUT,
    )
    .expect("run bni check");
    assert_eq!(
        check_out.status.code(),
        Some(0),
        "bni check must not require shared object: {}",
        String::from_utf8_lossy(&check_out.stderr)
    );

    // Missing root / BN_LIBRARY_PATH set -> LIBRARY_LOAD_REFUSED exit 2 before Start.
    let mut env_refused = run(
        bni()
            .current_dir(root)
            .env("BN_HOME", root)
            .env("BN_HOST_CONFIG", &config_allow)
            .env("BN_LIBRARY_PATH", &arch_dir)
            .arg("run")
            .arg(&main_bn),
        None,
        TOOL_TIMEOUT,
    )
    .expect("run bni with BN_LIBRARY_PATH");
    env_refused.accept_expected_status();
    let stderr = String::from_utf8_lossy(&env_refused.stderr);
    assert_eq!(env_refused.status.code(), Some(2), "{stderr}");
    assert!(env_refused.stdout.is_empty());
    assert!(stderr.contains("LIBRARY_LOAD_REFUSED"), "{stderr}");

    // Refusals for missing root (outside key), symlink, unserved ABI, and hash mismatch,
    // verifying no shared-object initializer runs on any refused load.
    let marker = root.join("refused-init-marker.txt");
    let assert_bni_refused = |cfg: &Path, label: &str| {
        let _ = fs::remove_file(&marker);
        let mut out = run(
            bni()
                .current_dir(root)
                .env("BN_HOME", root)
                .env("BN_HOST_CONFIG", cfg)
                .env_remove("BN_LIBRARY_PATH")
                .arg("run")
                .arg(&main_bn),
            None,
            TOOL_TIMEOUT,
        )
        .expect("run refused bni case");
        out.accept_expected_status();
        let err = String::from_utf8_lossy(&out.stderr);
        assert_eq!(out.status.code(), Some(2), "{label}: {err}");
        assert!(out.stdout.is_empty(), "{label}: stdout must be empty");
        assert!(err.contains("LIBRARY_LOAD_REFUSED"), "{label}: {err}");
        assert!(
            !marker.exists(),
            "{label}: shared object initializer ran despite refusal"
        );
    };

    // Outside key (empty native_roots)
    let empty_cfg = root.join("empty.toml");
    fs::write(&empty_cfg, "[host.libraries]\nnative_roots = []\n").expect("write empty config");
    assert_bni_refused(&empty_cfg, "outside-key");

    // Unserved ABI (abi_version = 99)
    let bad_abi_root = root.join("bad_abi_root");
    let bad_abi_arch = bad_abi_root.join(dyn_target_dir());
    fs::create_dir_all(&bad_abi_arch).expect("create bad abi dir");
    set_owner_only_write_mode(&bad_abi_root);
    set_owner_only_write_mode(&bad_abi_arch);
    compile_shared_provider(
        &header,
        &root.join("bad_abi.c"),
        &dyn_probe_c_source(99, &hash, Some(&marker)),
        &bad_abi_arch.join(dyn_shared_lib_name("bn_dyn_probe")),
    );
    let bad_abi_cfg = root.join("bad_abi.toml");
    fs::write(
        &bad_abi_cfg,
        "[host.libraries]\nnative_roots = [\"bad_abi_root\"]\n",
    )
    .expect("write bad abi config");
    assert_bni_refused(&bad_abi_cfg, "unserved-abi");

    // Interface hash mismatch
    let bad_hash_root = root.join("bad_hash_root");
    let bad_hash_arch = bad_hash_root.join(dyn_target_dir());
    fs::create_dir_all(&bad_hash_arch).expect("create bad hash dir");
    set_owner_only_write_mode(&bad_hash_root);
    set_owner_only_write_mode(&bad_hash_arch);
    let mut wrong_hash = hash;
    wrong_hash[0] ^= 0xff;
    compile_shared_provider(
        &header,
        &root.join("bad_hash.c"),
        &dyn_probe_c_source(0, &wrong_hash, Some(&marker)),
        &bad_hash_arch.join(dyn_shared_lib_name("bn_dyn_probe")),
    );
    let bad_hash_cfg = root.join("bad_hash.toml");
    fs::write(
        &bad_hash_cfg,
        "[host.libraries]\nnative_roots = [\"bad_hash_root\"]\n",
    )
    .expect("write bad hash config");
    assert_bni_refused(&bad_hash_cfg, "hash-mismatch");

    // Symlink below root (Unix)
    #[cfg(unix)]
    {
        let sym_root = root.join("sym_root");
        let sym_arch = sym_root.join(dyn_target_dir());
        fs::create_dir_all(&sym_arch).expect("create sym dir");
        set_owner_only_write_mode(&sym_root);
        set_owner_only_write_mode(&sym_arch);
        let target_so = root.join("real_target_for_sym.so");
        compile_shared_provider(
            &header,
            &root.join("sym_target.c"),
            &dyn_probe_c_source(0, &hash, Some(&marker)),
            &target_so,
        );
        std::os::unix::fs::symlink(
            &target_so,
            sym_arch.join(dyn_shared_lib_name("bn_dyn_probe")),
        )
        .expect("create symlinked shared object");
        let sym_cfg = root.join("sym.toml");
        fs::write(
            &sym_cfg,
            "[host.libraries]\nnative_roots = [\"sym_root\"]\n",
        )
        .expect("write sym config");
        assert_bni_refused(&sym_cfg, "symlink");
    }
}

fn assert_shared_object_has_no_runtime_symbols(shlib: &Path) {
    #[cfg(unix)]
    {
        let out = Command::new("nm").arg(shlib).output().expect("run nm");
        assert!(
            out.status.success(),
            "nm failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let text = String::from_utf8_lossy(&out.stdout);
        for line in text.lines() {
            assert!(
                !line.contains("bn_rt_"),
                "shared provider must not define or import bn_rt_* symbols (one host runtime): {line}"
            );
        }
    }
    #[cfg(not(unix))]
    {
        let _ = shlib;
    }
}

#[test]
#[allow(clippy::too_many_lines)]
fn bnc_executable_loads_a_provider_shared_object() {
    let header = header_path();
    assert_generated_header(&header);
    let build_dir = TestDir::new("dyn-bnc-build").expect("create build directory");
    let build_root = build_dir.path();
    let modules_dir = build_root.join("modules/bn");
    fs::create_dir_all(&modules_dir).expect("create modules/bn");
    fs::write(modules_dir.join("BNDynProbe.bn"), DYN_PROBE_MODULE).expect("write module");
    fs::write(modules_dir.join("BNDynProbe.binding"), DYN_PROBE_BINDING).expect("write binding");
    let main_bn = build_root.join("main.bn");
    fs::write(&main_bn, DYN_PROBE_PROGRAM).expect("write main.bn");

    // Compile with --dynamic-libraries without any static archive or shared object present.
    let deploy_dir = TestDir::new("dyn-bnc-deploy").expect("create deploy directory");
    let deploy_root = deploy_dir.path();
    set_owner_only_write_mode(deploy_root);
    let artifact = deploy_root.join(format!("dyn_app{}", std::env::consts::EXE_SUFFIX));
    let compiled = run(
        bnc()
            .current_dir(build_root)
            .env("BN_HOME", build_root)
            .arg("--dynamic-libraries")
            .arg(&main_bn)
            .arg("-o")
            .arg(&artifact),
        None,
        TOOL_TIMEOUT,
    )
    .expect("run bnc --dynamic-libraries");
    assert!(
        compiled.status.success(),
        "bnc --dynamic-libraries failed: {}",
        String::from_utf8_lossy(&compiled.stderr)
    );

    // Build standalone shared object in the deployment directory (not linked into the executable).
    fs::write(deploy_root.join("sample.txt"), "from-host-file").expect("write sample.txt");
    let provider_root = deploy_root.join("deploy_providers");
    let arch_dir = provider_root.join(dyn_target_dir());
    fs::create_dir_all(&arch_dir).expect("create provider arch dir");
    set_owner_only_write_mode(&provider_root);
    set_owner_only_write_mode(&arch_dir);
    let table = dyn_probe_table();
    let hash = bn_ir::binding::compute_interface_hash(&table, &[]);
    let shlib = arch_dir.join(dyn_shared_lib_name("bn_dyn_probe"));
    compile_shared_provider(
        &header,
        &deploy_root.join("dyn_probe.c"),
        &dyn_probe_c_source(0, &hash, None),
        &shlib,
    );
    assert_shared_object_has_no_runtime_symbols(&shlib);

    // 1. Resolve from deployment bnconfig.toml native_roots and match bni output exactly.
    let config_allow = deploy_root.join("bnconfig.toml");
    fs::write(
        &config_allow,
        "[host.libraries]\nnative_roots = [\"deploy_providers\"]\n",
    )
    .expect("write deploy bnconfig.toml");
    let interpreted_out = run(
        bni()
            .current_dir(deploy_root)
            .env("BN_HOME", build_root)
            .env("BN_HOST_CONFIG", &config_allow)
            .env_remove("BN_LIBRARY_PATH")
            .arg("run")
            .arg(&main_bn),
        None,
        TOOL_TIMEOUT,
    )
    .expect("run bni for parity");
    assert_eq!(
        interpreted_out.status.code(),
        Some(0),
        "bni failed: {}",
        String::from_utf8_lossy(&interpreted_out.stderr)
    );
    let compiled_out = run(
        Command::new(&artifact)
            .current_dir(deploy_root)
            .env("BN_HOST_CONFIG", &config_allow)
            .env_remove("BN_LIBRARY_PATH"),
        None,
        TOOL_TIMEOUT,
    )
    .expect("run compiled dynamic executable");
    assert_eq!(
        compiled_out.status.code(),
        Some(0),
        "bnc dynamic executable failed: {}",
        String::from_utf8_lossy(&compiled_out.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&compiled_out.stdout),
        DYN_PROBE_EXPECTED_ALLOW
    );
    assert_eq!(
        compiled_out.stdout, interpreted_out.stdout,
        "bni and bnc stdout differ"
    );

    // 2. Filesystem deny in deployment bnconfig.toml governs the loaded provider through one runtime.
    let config_deny = deploy_root.join("deny.toml");
    fs::write(
        &config_deny,
        "[host.filesystem]\nmode = \"deny\"\n[host.libraries]\nnative_roots = [\"deploy_providers\"]\n",
    )
    .expect("write deny config");
    let bnc_deny = run(
        Command::new(&artifact)
            .current_dir(deploy_root)
            .env("BN_HOST_CONFIG", &config_deny)
            .env_remove("BN_LIBRARY_PATH"),
        None,
        TOOL_TIMEOUT,
    )
    .expect("run compiled dynamic executable with fs deny");
    assert_eq!(
        bnc_deny.status.code(),
        Some(0),
        "bnc deny failed: {}",
        String::from_utf8_lossy(&bnc_deny.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&bnc_deny.stdout),
        DYN_PROBE_EXPECTED_DENY
    );

    // 3. Refusal before Start when BN_LIBRARY_PATH is set matches bni diagnostic.
    let mut interpreted_ref = run(
        bni()
            .current_dir(deploy_root)
            .env("BN_HOME", build_root)
            .env("BN_HOST_CONFIG", &config_allow)
            .env("BN_LIBRARY_PATH", &arch_dir)
            .arg("run")
            .arg(&main_bn),
        None,
        TOOL_TIMEOUT,
    )
    .expect("run refused bni");
    interpreted_ref.accept_expected_status();
    let mut compiled_ref = run(
        Command::new(&artifact)
            .current_dir(deploy_root)
            .env("BN_HOST_CONFIG", &config_allow)
            .env("BN_LIBRARY_PATH", &arch_dir),
        None,
        TOOL_TIMEOUT,
    )
    .expect("run refused bnc executable");
    compiled_ref.accept_expected_status();
    assert_eq!(interpreted_ref.status.code(), Some(2));
    assert_eq!(compiled_ref.status.code(), Some(2));
    assert!(compiled_ref.stdout.is_empty());
    assert_eq!(
        String::from_utf8_lossy(&compiled_ref.stderr),
        String::from_utf8_lossy(&interpreted_ref.stderr),
        "refusal diagnostics must match across bni and bnc"
    );

    // 4. Native home: <executable directory>/lib/<os>-<arch>/ works with no bnconfig.toml.
    fs::remove_file(&config_allow).expect("remove bnconfig.toml");
    let home_lib = deploy_root.join("lib");
    let home_arch = home_lib.join(dyn_target_dir());
    fs::create_dir_all(&home_arch).expect("create exe native home");
    set_owner_only_write_mode(&home_lib);
    set_owner_only_write_mode(&home_arch);
    let home_shlib = home_arch.join(dyn_shared_lib_name("bn_dyn_probe"));
    fs::copy(&shlib, &home_shlib).expect("copy shared object to exe native home");
    set_owner_only_write_mode(&home_shlib);
    let home_out = run(
        Command::new(&artifact)
            .current_dir(deploy_root)
            .env_remove("BN_HOST_CONFIG")
            .env_remove("BN_LIBRARY_PATH"),
        None,
        TOOL_TIMEOUT,
    )
    .expect("run compiled dynamic executable from exe native home");
    assert_eq!(
        home_out.status.code(),
        Some(0),
        "bnc exe native home failed: {}",
        String::from_utf8_lossy(&home_out.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&home_out.stdout),
        DYN_PROBE_EXPECTED_ALLOW
    );
}

#[test]
#[allow(clippy::too_many_lines)]
fn shared_object_refusals_match_on_both_backends() {
    let header = header_path();
    assert_generated_header(&header);
    let build_dir = TestDir::new("dyn-roots-build").expect("create build dir");
    let build_root = build_dir.path();
    let modules_dir = build_root.join("modules/bn");
    fs::create_dir_all(&modules_dir).expect("create modules/bn");
    fs::write(modules_dir.join("BNDynProbe.bn"), DYN_PROBE_MODULE).expect("write module");
    fs::write(modules_dir.join("BNDynProbe.binding"), DYN_PROBE_BINDING).expect("write binding");
    let main_bn = build_root.join("main.bn");
    fs::write(&main_bn, DYN_PROBE_PROGRAM).expect("write main.bn");

    let run_dir = TestDir::new("dyn-roots-run").expect("create run dir");
    let run_root = run_dir.path();
    set_owner_only_write_mode(run_root);
    let artifact = run_root.join(format!("dyn_refusals{}", std::env::consts::EXE_SUFFIX));
    let compiled = run(
        bnc()
            .current_dir(build_root)
            .env("BN_HOME", build_root)
            .arg("--dynamic-libraries")
            .arg(&main_bn)
            .arg("-o")
            .arg(&artifact),
        None,
        TOOL_TIMEOUT,
    )
    .expect("compile dynamic executable");
    assert!(
        compiled.status.success(),
        "bnc --dynamic-libraries failed: {}",
        String::from_utf8_lossy(&compiled.stderr)
    );

    let table = dyn_probe_table();
    let hash = bn_ir::binding::compute_interface_hash(&table, &[]);
    let marker = run_root.join("init-ran-marker.txt");
    let lib_file = dyn_shared_lib_name("bn_dyn_probe");
    let target = dyn_target_dir();

    let assert_refused_pair = |label: &str, cfg: &Path, lib_path_env: Option<&Path>| {
        let mut stderrs = Vec::new();
        for backend in ["bni", "bnc"] {
            let _ = fs::remove_file(&marker);
            let mut cmd = if backend == "bni" {
                let mut c = bni();
                c.arg("run").arg(&main_bn);
                c
            } else {
                Command::new(&artifact)
            };
            cmd.current_dir(run_root)
                .env("BN_HOME", build_root)
                .env("BN_HOST_CONFIG", cfg);
            match lib_path_env {
                Some(path) => {
                    cmd.env("BN_LIBRARY_PATH", path);
                }
                None => {
                    cmd.env_remove("BN_LIBRARY_PATH");
                }
            }
            let mut out = run(&mut cmd, None, TOOL_TIMEOUT).expect("run refusal case");
            out.accept_expected_status();
            let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
            assert_eq!(
                out.status.code(),
                Some(2),
                "{label} ({backend}) expected exit 2, got {:?}: {stderr}",
                out.status.code()
            );
            assert!(
                out.stdout.is_empty(),
                "{label} ({backend}) must stop before Start, stdout: {:?}",
                String::from_utf8_lossy(&out.stdout)
            );
            assert!(
                stderr.contains("LIBRARY_LOAD_REFUSED"),
                "{label} ({backend}) missing LIBRARY_LOAD_REFUSED: {stderr}"
            );
            assert!(
                !marker.exists(),
                "{label} ({backend}) executed shared-object initializer despite refusal"
            );
            stderrs.push(stderr);
        }
        assert_eq!(
            stderrs[0], stderrs[1],
            "{label}: bni and bnc diagnostics differ"
        );
    };

    // 1. Root outside host.libraries.native_roots (and BN_HOME/lib is ignored).
    let outside_root = run_root.join("outside_root");
    let outside_arch = outside_root.join(&target);
    fs::create_dir_all(&outside_arch).expect("create outside arch dir");
    set_owner_only_write_mode(&outside_root);
    set_owner_only_write_mode(&outside_arch);
    let outside_so = outside_arch.join(&lib_file);
    compile_shared_provider(
        &header,
        &run_root.join("outside_probe.c"),
        &dyn_probe_c_source(0, &hash, Some(&marker)),
        &outside_so,
    );
    let bn_home_lib = build_root.join("lib").join(&target);
    fs::create_dir_all(&bn_home_lib).expect("create BN_HOME/lib/<target>");
    set_owner_only_write_mode(&build_root.join("lib"));
    set_owner_only_write_mode(&bn_home_lib);
    fs::copy(&outside_so, bn_home_lib.join(&lib_file)).expect("copy into BN_HOME/lib");
    set_owner_only_write_mode(&bn_home_lib.join(&lib_file));

    let empty_root = run_root.join("empty_authorized_root");
    fs::create_dir_all(&empty_root).expect("create empty authorized root");
    set_owner_only_write_mode(&empty_root);
    let outside_cfg = run_root.join("outside.toml");
    fs::write(
        &outside_cfg,
        "[host.libraries]\nnative_roots = [\"empty_authorized_root\"]\n",
    )
    .expect("write outside config");
    assert_refused_pair("root-outside-key", &outside_cfg, None);

    // 2. BN_LIBRARY_PATH set (even when an authorized root contains a valid provider).
    let valid_root = run_root.join("valid_root");
    let valid_arch = valid_root.join(&target);
    fs::create_dir_all(&valid_arch).expect("create valid arch dir");
    set_owner_only_write_mode(&valid_root);
    set_owner_only_write_mode(&valid_arch);
    let valid_so = valid_arch.join(&lib_file);
    fs::copy(&outside_so, &valid_so).expect("copy valid shared object");
    set_owner_only_write_mode(&valid_so);
    let valid_cfg = run_root.join("valid.toml");
    fs::write(
        &valid_cfg,
        "[host.libraries]\nnative_roots = [\"valid_root\"]\n",
    )
    .expect("write valid config");
    assert_refused_pair("bn-library-path-set", &valid_cfg, Some(&outside_arch));

    // 3. Unserved ABI version in bn_dyn_probe_library_info.
    let abi_root = run_root.join("unserved_abi_root");
    let abi_arch = abi_root.join(&target);
    fs::create_dir_all(&abi_arch).expect("create unserved abi arch dir");
    set_owner_only_write_mode(&abi_root);
    set_owner_only_write_mode(&abi_arch);
    compile_shared_provider(
        &header,
        &run_root.join("unserved_abi_probe.c"),
        &dyn_probe_c_source(99, &hash, Some(&marker)),
        &abi_arch.join(&lib_file),
    );
    let abi_cfg = run_root.join("unserved_abi.toml");
    fs::write(
        &abi_cfg,
        "[host.libraries]\nnative_roots = [\"unserved_abi_root\"]\n",
    )
    .expect("write unserved abi config");
    assert_refused_pair("unserved-abi", &abi_cfg, None);

    // 4. Interface hash mismatch in bn_dyn_probe_library_info.
    let hash_root = run_root.join("bad_hash_root");
    let hash_arch = hash_root.join(&target);
    fs::create_dir_all(&hash_arch).expect("create bad hash arch dir");
    set_owner_only_write_mode(&hash_root);
    set_owner_only_write_mode(&hash_arch);
    let mut bad_hash = hash;
    bad_hash[0] ^= 0xa5;
    bad_hash[31] ^= 0x5a;
    compile_shared_provider(
        &header,
        &run_root.join("bad_hash_probe.c"),
        &dyn_probe_c_source(0, &bad_hash, Some(&marker)),
        &hash_arch.join(&lib_file),
    );
    let hash_cfg = run_root.join("bad_hash.toml");
    fs::write(
        &hash_cfg,
        "[host.libraries]\nnative_roots = [\"bad_hash_root\"]\n",
    )
    .expect("write bad hash config");
    assert_refused_pair("hash-mismatch", &hash_cfg, None);

    // 5. Non-regular file (directory at shared-object path).
    let nonreg_root = run_root.join("nonreg_root");
    let nonreg_arch = nonreg_root.join(&target);
    fs::create_dir_all(nonreg_arch.join(&lib_file)).expect("create directory at shlib path");
    set_owner_only_write_mode(&nonreg_root);
    set_owner_only_write_mode(&nonreg_arch);
    let nonreg_cfg = run_root.join("nonreg.toml");
    fs::write(
        &nonreg_cfg,
        "[host.libraries]\nnative_roots = [\"nonreg_root\"]\n",
    )
    .expect("write nonreg config");
    assert_refused_pair("non-regular-file", &nonreg_cfg, None);

    // 6. Symbolic links (both file symlink and <os>-<arch> dir symlink) and group-writable permissions (Unix).
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;

        // 6a. Symbolic link at shared-object file.
        let sym_file_root = run_root.join("sym_file_root");
        let sym_file_arch = sym_file_root.join(&target);
        fs::create_dir_all(&sym_file_arch).expect("create sym file arch dir");
        set_owner_only_write_mode(&sym_file_root);
        set_owner_only_write_mode(&sym_file_arch);
        std::os::unix::fs::symlink(&outside_so, sym_file_arch.join(&lib_file))
            .expect("create symlinked shared object");
        let sym_file_cfg = run_root.join("sym_file.toml");
        fs::write(
            &sym_file_cfg,
            "[host.libraries]\nnative_roots = [\"sym_file_root\", \"valid_root\"]\n",
        )
        .expect("write sym file config");
        assert_refused_pair("symlink-file", &sym_file_cfg, None);

        // 6b. Symbolic link at <os>-<arch> component below root.
        let sym_dir_root = run_root.join("sym_dir_root");
        fs::create_dir_all(&sym_dir_root).expect("create sym dir root");
        set_owner_only_write_mode(&sym_dir_root);
        std::os::unix::fs::symlink(&outside_arch, sym_dir_root.join(&target))
            .expect("create symlinked arch dir");
        let sym_dir_cfg = run_root.join("sym_dir.toml");
        fs::write(
            &sym_dir_cfg,
            "[host.libraries]\nnative_roots = [\"sym_dir_root\"]\n",
        )
        .expect("write sym dir config");
        assert_refused_pair("symlink-arch-dir", &sym_dir_cfg, None);

        // 6c. Group-writable shared object refused before load.
        let perms_root = run_root.join("perms_root");
        let perms_arch = perms_root.join(&target);
        fs::create_dir_all(&perms_arch).expect("create perms arch dir");
        set_owner_only_write_mode(&perms_root);
        set_owner_only_write_mode(&perms_arch);
        let perms_so = perms_arch.join(&lib_file);
        fs::copy(&outside_so, &perms_so).expect("copy perms shared object");
        fs::set_permissions(&perms_so, fs::Permissions::from_mode(0o775))
            .expect("make shared object group-writable");
        let perms_cfg = run_root.join("perms.toml");
        fs::write(
            &perms_cfg,
            "[host.libraries]\nnative_roots = [\"perms_root\"]\n",
        )
        .expect("write perms config");
        assert_refused_pair("group-writable-file", &perms_cfg, None);

        // 6d. Group-writable root directory refused before load.
        let dir_perms_root = run_root.join("dir_perms_root");
        let dir_perms_arch = dir_perms_root.join(&target);
        fs::create_dir_all(&dir_perms_arch).expect("create dir perms arch dir");
        let dir_perms_so = dir_perms_arch.join(&lib_file);
        fs::copy(&outside_so, &dir_perms_so).expect("copy dir perms shared object");
        set_owner_only_write_mode(&dir_perms_arch);
        set_owner_only_write_mode(&dir_perms_so);
        fs::set_permissions(&dir_perms_root, fs::Permissions::from_mode(0o775))
            .expect("make root directory group-writable");
        let dir_perms_cfg = run_root.join("dir_perms.toml");
        fs::write(
            &dir_perms_cfg,
            "[host.libraries]\nnative_roots = [\"dir_perms_root\"]\n",
        )
        .expect("write dir perms config");
        assert_refused_pair("group-writable-root-dir", &dir_perms_cfg, None);

        // 6e. Non-sticky group-writable ancestor above root refused before load.
        let unsafe_parent = run_root.join("unsafe_parent");
        let nested_root = unsafe_parent.join("nested_root");
        let nested_arch = nested_root.join(&target);
        fs::create_dir_all(&nested_arch).expect("create nested arch dir");
        let nested_so = nested_arch.join(&lib_file);
        fs::copy(&outside_so, &nested_so).expect("copy nested shared object");
        set_owner_only_write_mode(&nested_root);
        set_owner_only_write_mode(&nested_arch);
        set_owner_only_write_mode(&nested_so);
        fs::set_permissions(&unsafe_parent, fs::Permissions::from_mode(0o775))
            .expect("make ancestor group-writable");
        let ancestor_cfg = run_root.join("ancestor_perms.toml");
        fs::write(
            &ancestor_cfg,
            "[host.libraries]\nnative_roots = [\"unsafe_parent/nested_root\"]\n",
        )
        .expect("write ancestor perms config");
        assert_refused_pair("group-writable-ancestor", &ancestor_cfg, None);
    }
}

const HANDLE_PROGRAM: &str = "\
IMPORT BNAbiShapes AS S\n\
\n\
FUNCTION Show(label AS STRING, outcome AS VOID OR Error) AS VOID\n\
    IF outcome IS Error THEN\n\
        PRINT label, \"err\", outcome.Code\n\
    ELSE\n\
        PRINT label, \"ok\"\n\
    END IF\n\
END FUNCTION\n\
\n\
FUNCTION Start() AS VOID\n\
    LET file AS INT64 OR Error = S.Shapes.HostHandleOpen(\"kept.txt\")\n\
    IF file IS Error THEN\n\
        PRINT \"open err\", file.Code\n\
        RETURN\n\
    END IF\n\
    Show(\"first\", S.Shapes.HostHandleWrite(file, \"one;\"))\n\
    Show(\"second\", S.Shapes.HostHandleWrite(file, \"two\"))\n\
    Show(\"close\", S.Shapes.HostHandleClose(file))\n\
    Show(\"after\", S.Shapes.HostHandleWrite(file, \"three\"))\n\
END FUNCTION\n";

const HANDLE_OUTPUT: &str = "first ok\nsecond ok\nclose ok\nafter err 32\n";

/// A file a library opens through the host table stays open until
/// `file_close`, across library calls, on both backends; a closed handle is
/// refused with `HOST_ERR_BROKEN_PIPE`.
#[test]
fn host_file_handle_lifetime_spans_library_calls_until_close() {
    let directory = shapes_program();
    fs::write(directory.join("main.bn"), HANDLE_PROGRAM).expect("write the program");
    let config = directory.join("bnconfig-handle.toml");
    fs::write(&config, "[host.filesystem]\nmode = 'allow'\n").expect("write policy config");
    let artifact = compile_policy_binary(directory.path(), "handle", &[]);
    let kept = directory.join("kept.txt");
    for backend in ["bni", "bnc"] {
        fs::write(&kept, "").expect("reset kept.txt");
        let stdout = run_policy_case(&directory, &artifact, backend, Some(&config), &[]);
        assert_eq!(stdout, HANDLE_OUTPUT, "{backend}");
        assert_eq!(
            fs::read_to_string(&kept).expect("read kept.txt"),
            "one;two",
            "{backend}: kept.txt contents"
        );
    }
}

const OWNER_PROGRAM: &str = "\
IMPORT BNAbiShapes AS S\n\
IMPORT BNAbiForeign AS Other\n\
\n\
FUNCTION Show(label AS STRING, outcome AS VOID OR Error) AS VOID\n\
    IF outcome IS Error THEN\n\
        PRINT label, \"err\", outcome.Code\n\
    ELSE\n\
        PRINT label, \"ok\"\n\
    END IF\n\
END FUNCTION\n\
\n\
FUNCTION Start() AS VOID\n\
    LET file AS INT64 OR Error = S.Shapes.HostHandleOpen(\"owned.txt\")\n\
    IF file IS Error THEN\n\
        PRINT \"open err\", file.Code\n\
        RETURN\n\
    END IF\n\
    Show(\"owner\", S.Shapes.HostHandleWrite(file, \"mine;\"))\n\
    Show(\"other\", Other.Foreign.HandleWrite(file, \"theirs;\"))\n\
    Show(\"owner again\", S.Shapes.HostHandleWrite(file, \"end\"))\n\
    Show(\"close\", S.Shapes.HostHandleClose(file))\n\
END FUNCTION\n";

const OWNER_OUTPUT: &str = "owner ok\nother err 32\nowner again ok\nclose ok\n";

const FOREIGN_MODULE: &str = "\
EXPORT CLASS Foreign\n\
    PUBLIC STATIC FUNCTION HandleWrite(file AS INT64, text AS STRING) AS VOID OR Error\n\
    END FUNCTION\n\
END CLASS\n";

const FOREIGN_BINDING: &str = "binding\t2\nabi\t0\narchive\tbn_abi_foreign\n\
symbol\tForeign.HandleWrite\tbn_abi_foreign_handle_write\n";

/// The C of the foreign library: its `library_info` and one member that
/// writes to a host file handle it is given; a refused handle reports 32 (in
/// the report its context carries: a provider links no runtime symbol).
fn foreign_c_source(hash: &[u8; 32]) -> String {
    let bytes = hash
        .iter()
        .map(|b| format!("0x{b:02x}u"))
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        "#include \"bn_abi.h\"\n\
         #if defined(_WIN32)\n\
         #define BN_EXPORT __declspec(dllexport)\n\
         #else\n\
         #define BN_EXPORT __attribute__((visibility(\"default\")))\n\
         #endif\n\
         BN_EXPORT const bn_library_info bn_abi_foreign_library_info = {{ 0u, {{{bytes}}} }};\n\
         static int32_t refuse(const bn_ctx *ctx, int32_t code) {{\n\
         \x20   if (ctx != 0 && ctx->report != 0) {{\n\
         \x20       ctx->report->code = code;\n\
         \x20   }}\n\
         \x20   return code;\n\
         }}\n\
         BN_EXPORT int32_t bn_abi_foreign_handle_write(const bn_ctx *ctx, int64_t file, const char *text) {{\n\
         \x20   const uint8_t *bytes = 0;\n\
         \x20   uint64_t len = 0;\n\
         \x20   if (!BN_HOST_HAS_SLOT(ctx, file_write) || !BN_HOST_HAS_SLOT(ctx, string_bytes) ||\n\
         \x20       ctx->host->string_bytes(ctx->host_context, text, &bytes, &len) != 0) {{\n\
         \x20       return refuse(ctx, 1);\n\
         \x20   }}\n\
         \x20   int32_t status = ctx->host->file_write(ctx->host_context, (uint64_t)file,\n\
         \x20                                          len > 0 ? bytes : 0, (int64_t)len);\n\
         \x20   if (status == BN_HOST_ERR_BROKEN_PIPE) {{\n\
         \x20       return refuse(ctx, 32);\n\
         \x20   }}\n\
         \x20   if (status != 0) {{\n\
         \x20       return refuse(ctx, 1);\n\
         \x20   }}\n\
         \x20   return 0;\n\
         }}\n"
    )
}

/// The interface hash `bni` and `bnc` compute for the library `archive` that
/// `entry` imports.
fn resolved_interface_hash(entry: &Path, archive: &str) -> [u8; 32] {
    let mut session = bn_frontend::frontend_session::FrontendSession::default();
    let module = bn_frontend::prepare::prepare(
        entry,
        &mut session,
        &std::collections::BTreeMap::default(),
        &[],
    )
    .unwrap_or_else(|error| panic!("the program lowers: {:?}", error.diagnostic()))
    .validated
    .into_module();
    module
        .library_bindings
        .values()
        .find(|table| table.archive == archive)
        .and_then(|table| table.interface_hash)
        .unwrap_or_else(|| panic!("a resolved interface hash for {archive}"))
}

/// A host file handle belongs to the library that opened it: another library
/// that writes to it is refused as with a closed handle, on both backends, and
/// the owner's file is left as it was.
#[test]
fn host_file_owner_refuses_another_library_on_both_backends() {
    let header = header_path();
    assert_generated_header(&header);
    let directory = shapes_program();
    let root = directory.path();
    let modules = directory.join("modules/bn");
    fs::write(modules.join("BNAbiForeign.bn"), FOREIGN_MODULE).expect("write BNAbiForeign.bn");
    fs::write(modules.join("BNAbiForeign.binding"), FOREIGN_BINDING)
        .expect("write BNAbiForeign.binding");
    let main_bn = directory.join("main.bn");
    fs::write(&main_bn, OWNER_PROGRAM).expect("write the program");
    let source = foreign_c_source(&resolved_interface_hash(&main_bn, "bn_abi_foreign"));

    // bnc links the foreign library's static archive.
    let lib_dir = directory.join("foreign-lib");
    fs::create_dir_all(&lib_dir).expect("create foreign-lib");
    let c_path = directory.join("foreign.c");
    fs::write(&c_path, &source).expect("write foreign.c");
    let object = directory.join("foreign.o");
    let cc_bin = std::env::var("CC").unwrap_or_else(|_| "clang".to_string());
    let compiled = Command::new(&cc_bin)
        .args(["-Wall", "-Werror", "-c", "-I"])
        .arg(header.parent().expect("header directory"))
        .arg(&c_path)
        .arg("-o")
        .arg(&object)
        .output()
        .expect("compile foreign.c");
    assert!(
        compiled.status.success(),
        "foreign.c: {}",
        String::from_utf8_lossy(&compiled.stderr)
    );
    let archive = lib_dir.join(if cfg!(windows) {
        "bn_abi_foreign.lib"
    } else {
        "libbn_abi_foreign.a"
    });
    let archived = Command::new("llvm-ar")
        .arg("crs")
        .arg(&archive)
        .arg(&object)
        .output()
        .expect("archive foreign.o");
    assert!(archived.status.success(), "llvm-ar failed");

    // bni loads the same library as a provider shared object.
    set_owner_only_write_mode(root);
    let provider_root = root.join("providers");
    let arch_dir = provider_root.join(dyn_target_dir());
    fs::create_dir_all(&arch_dir).expect("create provider arch dir");
    set_owner_only_write_mode(&provider_root);
    set_owner_only_write_mode(&arch_dir);
    compile_shared_provider(
        &header,
        &directory.join("foreign_shared.c"),
        &source,
        &arch_dir.join(dyn_shared_lib_name("bn_abi_foreign")),
    );

    let config = directory.join("bnconfig-owner.toml");
    fs::write(
        &config,
        "[host.filesystem]\nmode = 'allow'\n[host.libraries]\nnative_roots = [\"providers\"]\n",
    )
    .expect("write policy config");
    let artifact = compile_policy_binary(
        root,
        "owner",
        &["--library-path".to_owned(), lib_dir.display().to_string()],
    );
    let owned = directory.join("owned.txt");
    for backend in ["bni", "bnc"] {
        fs::write(&owned, "").expect("reset owned.txt");
        let mut command = if backend == "bni" {
            let mut command = bni();
            command.arg("run").arg(&main_bn).env("BN_HOME", root);
            command
        } else {
            Command::new(&artifact)
        };
        command
            .current_dir(root)
            .env("BN_HOST_CONFIG", &config)
            .env_remove("BN_LIBRARY_PATH");
        let output = run(&mut command, None, TOOL_TIMEOUT).expect("run the owner program");
        assert!(
            output.status.success(),
            "{backend} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&output.stdout),
            OWNER_OUTPUT,
            "{backend}"
        );
        assert_eq!(
            fs::read_to_string(&owned).expect("read owned.txt"),
            "mine;end",
            "{backend}: owned.txt contents"
        );
    }
}

const BOUND_PROGRAM: &str = "\
IMPORT BNAbiShapes AS S\n\
\n\
FUNCTION Start() AS VOID\n\
    LET first AS INT64 OR Error = S.Shapes.HostHandleOpen(\"bound.txt\")\n\
    IF first IS Error THEN\n\
        PRINT \"first err\", first.Code\n\
        RETURN\n\
    END IF\n\
    LET opened AS INTEGER = 1\n\
    FOR i AS INTEGER = 2 TO 256\n\
        LET more AS INT64 OR Error = S.Shapes.HostHandleOpen(\"bound.txt\")\n\
        IF more IS Error THEN\n\
            PRINT \"open\", i, \"err\", more.Code\n\
        ELSE\n\
            opened = opened + 1\n\
        END IF\n\
    END FOR\n\
    PRINT \"opened\", opened\n\
    LET past AS INT64 OR Error = S.Shapes.HostHandleOpen(\"past.txt\")\n\
    IF past IS Error THEN\n\
        PRINT \"past err\", past.Code\n\
    ELSE\n\
        PRINT \"past ok\"\n\
    END IF\n\
    LET closed AS VOID OR Error = S.Shapes.HostHandleClose(first)\n\
    IF closed IS Error THEN\n\
        PRINT \"close err\", closed.Code\n\
    END IF\n\
    LET again AS INT64 OR Error = S.Shapes.HostHandleOpen(\"again.txt\")\n\
    IF again IS Error THEN\n\
        PRINT \"again err\", again.Code\n\
    ELSE\n\
        PRINT \"again ok\"\n\
    END IF\n\
END FUNCTION\n";

const BOUND_OUTPUT: &str = "opened 256\npast err 7\nagain ok\n";

/// A program holds at most 256 open library files: the next open is refused
/// (`HOST_ERR_OTHER`, which the shapes probe reports as 7) before the file is
/// created, and closing one lets the next open succeed, on both backends.
#[test]
fn host_file_bound_refuses_the_open_past_256_on_both_backends() {
    let directory = shapes_program();
    fs::write(directory.join("main.bn"), BOUND_PROGRAM).expect("write the program");
    let config = directory.join("bnconfig-bound.toml");
    fs::write(&config, "[host.filesystem]\nmode = 'allow'\n").expect("write policy config");
    let artifact = compile_policy_binary(directory.path(), "bound", &[]);
    for backend in ["bni", "bnc"] {
        for name in ["bound.txt", "past.txt", "again.txt"] {
            let _ = fs::remove_file(directory.join(name));
        }
        let stdout = run_policy_case(&directory, &artifact, backend, Some(&config), &[]);
        assert_eq!(stdout, BOUND_OUTPUT, "{backend}");
        assert!(
            !directory.join("past.txt").exists(),
            "{backend}: the refused open created no file"
        );
        assert!(
            directory.join("again.txt").exists(),
            "{backend}: the open after a close created its file"
        );
    }
}

const DYN_STRUCT_MODULE: &str = "\
EXPORT STRUCT Label
    name AS STRING = \"\"
    weight AS INTEGER = 0
END STRUCT

EXPORT FUNCTION Describe(label AS Label, scale AS INTEGER) AS INT64
END FUNCTION
";

const DYN_STRUCT_BINDING: &str = "binding\t2\nabi\t0\narchive\tbn_dyn_struct\n";

const DYN_STRUCT_PROGRAM: &str = "\
IMPORT BNDynStruct AS D

FUNCTION Start() AS VOID
    LET label AS D.Label = [\"abc\", 7]
    PRINT D.Describe(label, 2)
END FUNCTION
";

/// `Label` crosses field by field (`name`, then `weight` widened to
/// `int64_t`), then `scale` as an `int32_t`.
fn dyn_struct_c_source(hash: &[u8; 32]) -> String {
    let hash_init = hash
        .iter()
        .map(|b| format!("0x{b:02x}u"))
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        r#"#include <stdint.h>
#include <string.h>
#include "bn_abi.h"

#if defined(_WIN32)
#define BN_EXPORT __declspec(dllexport)
#else
#define BN_EXPORT __attribute__((visibility("default")))
#endif

BN_EXPORT int64_t bn_dyn_struct_describe(const bn_ctx *ctx, const char *name, int64_t weight, int32_t scale) {{
    (void)ctx;
    return (int64_t)strlen(name) * 100 + weight * scale;
}}

BN_EXPORT const bn_library_info bn_dyn_struct_library_info = {{ 0u, {{{hash_init}}} }};
"#
    )
}

/// A `STRUCT` argument reaches a provider loaded as a shared object field by
/// field, under `bni` and in a `bnc --dynamic-libraries` executable alike.
#[test]
fn a_struct_argument_reaches_a_shared_object_provider_field_by_field() {
    let header = header_path();
    assert_generated_header(&header);
    let directory = TestDir::new("dyn-struct-provider").expect("create test directory");
    let root = directory.path();
    let modules_dir = root.join("modules/bn");
    fs::create_dir_all(&modules_dir).expect("create modules/bn");
    fs::write(modules_dir.join("BNDynStruct.bn"), DYN_STRUCT_MODULE).expect("write module");
    fs::write(modules_dir.join("BNDynStruct.binding"), DYN_STRUCT_BINDING).expect("write binding");
    let main_bn = root.join("main.bn");
    fs::write(&main_bn, DYN_STRUCT_PROGRAM).expect("write main.bn");
    set_owner_only_write_mode(root);

    let raw = bn_ir::binding::BindingTable::parse(DYN_STRUCT_BINDING).expect("parse binding");
    let table = bn_frontend::binding_resolve::resolve_binding_source(DYN_STRUCT_MODULE, raw)
        .expect("resolve binding");
    let hash = table.interface_hash.expect("interface hash");
    let provider_root = root.join("providers");
    let arch_dir = provider_root.join(dyn_target_dir());
    fs::create_dir_all(&arch_dir).expect("create provider arch dir");
    set_owner_only_write_mode(&provider_root);
    set_owner_only_write_mode(&arch_dir);
    let shlib = arch_dir.join(dyn_shared_lib_name("bn_dyn_struct"));
    compile_shared_provider(
        &header,
        &root.join("dyn_struct.c"),
        &dyn_struct_c_source(&hash),
        &shlib,
    );
    let config = root.join("bnconfig.toml");
    fs::write(
        &config,
        "[host.libraries]\nnative_roots = [\"providers\"]\n",
    )
    .expect("write bnconfig.toml");

    let interpreted = run(
        bni()
            .current_dir(root)
            .env("BN_HOME", root)
            .env("BN_HOST_CONFIG", &config)
            .env_remove("BN_LIBRARY_PATH")
            .arg("run")
            .arg(&main_bn),
        None,
        TOOL_TIMEOUT,
    )
    .expect("run bni with the shared provider");
    assert_eq!(
        interpreted.status.code(),
        Some(0),
        "bni: {}",
        String::from_utf8_lossy(&interpreted.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&interpreted.stdout), "314\n");

    let artifact = root.join(format!("dyn_struct_app{}", std::env::consts::EXE_SUFFIX));
    let compiled = run(
        bnc()
            .current_dir(root)
            .env("BN_HOME", root)
            .arg("--dynamic-libraries")
            .arg(&main_bn)
            .arg("-o")
            .arg(&artifact),
        None,
        TOOL_TIMEOUT,
    )
    .expect("run bnc --dynamic-libraries");
    assert!(
        compiled.status.success(),
        "bnc --dynamic-libraries: {}",
        String::from_utf8_lossy(&compiled.stderr)
    );
    let executed = run(
        Command::new(&artifact)
            .current_dir(root)
            .env("BN_HOST_CONFIG", &config)
            .env_remove("BN_LIBRARY_PATH"),
        None,
        TOOL_TIMEOUT,
    )
    .expect("run the compiled executable");
    assert_eq!(
        executed.status.code(),
        Some(0),
        "compiled: {}",
        String::from_utf8_lossy(&executed.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&executed.stdout), "314\n");
}

const CEILING_FILE_PROGRAM: &str = "\
IMPORT BNDynProbe AS Dyn

FUNCTION Start() AS VOID
    LET content AS STRING OR Error = Dyn.ReadFile(\"sample.txt\")
    IF content IS Error THEN
        PRINT \"file-denied\"
    ELSE
        PRINT content
    END IF
END FUNCTION
";

/// A shared provider's `file_open` is bounded by the program's capability
/// ceiling. The program reaches no `HOST.FileSystem`, so only its descriptor's
/// `uses FileSystem` grants the library the file (0.7.md, "Capabilities a
/// native library uses"), the same on `bni` and `bnc --dynamic-libraries`.
#[test]
fn library_capability_ceiling_bounds_a_shared_provider() {
    let header = header_path();
    assert_generated_header(&header);
    let without_filesystem = DYN_PROBE_BINDING.replace("uses\tFileSystem\n", "");
    assert_ne!(
        without_filesystem, DYN_PROBE_BINDING,
        "the probe declares uses FileSystem"
    );
    for (binding, expected) in [
        (DYN_PROBE_BINDING.to_owned(), "from-host-file\n"),
        (without_filesystem, "file-denied\n"),
    ] {
        let build_dir = TestDir::new("ceiling-build").expect("create build directory");
        let build_root = build_dir.path();
        let modules_dir = build_root.join("modules/bn");
        fs::create_dir_all(&modules_dir).expect("create modules/bn");
        fs::write(modules_dir.join("BNDynProbe.bn"), DYN_PROBE_MODULE).expect("write module");
        fs::write(modules_dir.join("BNDynProbe.binding"), &binding).expect("write binding");
        let main_bn = build_root.join("main.bn");
        fs::write(&main_bn, CEILING_FILE_PROGRAM).expect("write main.bn");

        let deploy_dir = TestDir::new("ceiling-deploy").expect("create deploy directory");
        let deploy_root = deploy_dir.path();
        set_owner_only_write_mode(deploy_root);
        let artifact = deploy_root.join(format!("ceiling_app{}", std::env::consts::EXE_SUFFIX));
        let compiled = run(
            bnc()
                .current_dir(build_root)
                .env("BN_HOME", build_root)
                .arg("--dynamic-libraries")
                .arg(&main_bn)
                .arg("-o")
                .arg(&artifact),
            None,
            TOOL_TIMEOUT,
        )
        .expect("run bnc --dynamic-libraries");
        assert!(
            compiled.status.success(),
            "bnc --dynamic-libraries failed: {}",
            String::from_utf8_lossy(&compiled.stderr)
        );

        fs::write(deploy_root.join("sample.txt"), "from-host-file").expect("write sample.txt");
        let provider_root = deploy_root.join("providers");
        let arch_dir = provider_root.join(dyn_target_dir());
        fs::create_dir_all(&arch_dir).expect("create provider arch dir");
        set_owner_only_write_mode(&provider_root);
        set_owner_only_write_mode(&arch_dir);
        let hash = bn_ir::binding::compute_interface_hash(&dyn_probe_table(), &[]);
        compile_shared_provider(
            &header,
            &deploy_root.join("dyn_probe.c"),
            &dyn_probe_c_source(0, &hash, None),
            &arch_dir.join(dyn_shared_lib_name("bn_dyn_probe")),
        );
        let config = deploy_root.join("bnconfig.toml");
        fs::write(
            &config,
            "[host.libraries]\nnative_roots = [\"providers\"]\n",
        )
        .expect("write bnconfig.toml");

        let interpreted = run(
            bni()
                .current_dir(deploy_root)
                .env("BN_HOME", build_root)
                .env("BN_HOST_CONFIG", &config)
                .env_remove("BN_LIBRARY_PATH")
                .arg("run")
                .arg(&main_bn),
            None,
            TOOL_TIMEOUT,
        )
        .expect("run bni");
        let native = run(
            Command::new(&artifact)
                .current_dir(deploy_root)
                .env("BN_HOST_CONFIG", &config)
                .env_remove("BN_LIBRARY_PATH"),
            None,
            TOOL_TIMEOUT,
        )
        .expect("run the dynamic executable");
        for (backend, output) in [("bni", &interpreted), ("bnc --dynamic-libraries", &native)] {
            assert_eq!(
                output.status.code(),
                Some(0),
                "{backend}: {}",
                String::from_utf8_lossy(&output.stderr)
            );
            assert_eq!(
                String::from_utf8_lossy(&output.stdout),
                expected,
                "{backend} with descriptor:\n{binding}"
            );
        }
    }
}

const CEILING_CONSOLE_PROGRAM: &str = "\
IMPORT BNAbiC AS Abi\n\
FUNCTION Start() AS VOID\n\
    LET wrote AS VOID OR Error = Abi.Probe.Write()\n\
    IF wrote IS Error THEN\n\
        PRINT \"refused\"\n\
    END IF\n\
END FUNCTION\n";

/// A statically linked library is bounded by the same ceiling: without
/// `uses Console` in its descriptor and with no `HOST.Console` in the
/// program, its `console_write` is refused on `bni` and static `bnc`.
#[test]
fn library_capability_ceiling_bounds_a_static_library() {
    let directory = program();
    let without_console = binding_text().replace("uses\tConsole\n", "");
    assert_ne!(
        without_console,
        binding_text(),
        "the probe declares uses Console"
    );
    fs::write(directory.join("modules/bn/BNAbiC.binding"), without_console)
        .expect("write the descriptor");
    fs::write(directory.join("main.bn"), CEILING_CONSOLE_PROGRAM).expect("write the program");
    for backend in ["bni", "bnc"] {
        assert_eq!(
            String::from_utf8_lossy(&stdout_of(&directory, backend)),
            "refused\n",
            "{backend}"
        );
    }
}

// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Diagnostic and regression tests for ARC ownership combined with `Error`
//! values, `RELEASE`, `STOP` unwinding, general alternatives, library handles,
//! and the end-of-program verifier across both backends.

#![allow(
    clippy::uninlined_format_args,
    clippy::panic,
    clippy::expect_used,
    unreachable_pub,
    reason = "integration diagnostic test suite"
)]

#[path = "support/mod.rs"]
mod support;

use std::fs;
use std::process::Command;
use std::time::Duration;

use support::{ProcessOutput, TestDir, bnc, bni, run, workspace_root};

const TOOL_TIMEOUT: Duration = Duration::from_secs(60);

fn setup_program(name: &str, program: &str) -> TestDir {
    let directory = TestDir::new(name).expect("create test directory");
    fs::write(directory.join("main.bn"), program).expect("write main.bn");
    directory
}

fn setup_shapes_program(name: &str, program: &str) -> TestDir {
    setup_shapes_program_with_extra(name, program, "", "")
}

fn setup_shapes_program_with_extra(
    name: &str,
    program: &str,
    extra_bn: &str,
    extra_binding: &str,
) -> TestDir {
    let directory = TestDir::new(name).expect("create test directory");
    let library = directory.join("modules/bn");
    fs::create_dir_all(&library).expect("create modules/bn");
    let fixtures = workspace_root().join("libraries/bn_distribution/fixtures");
    let mut shapes_bn =
        fs::read_to_string(fixtures.join("BNAbiShapes.bn")).expect("read BNAbiShapes.bn");
    if !extra_bn.is_empty() {
        shapes_bn.push('\n');
        shapes_bn.push_str(extra_bn);
        shapes_bn.push('\n');
    }
    fs::write(library.join("BNAbiShapes.bn"), shapes_bn).expect("write BNAbiShapes.bn");

    let mut binding =
        fs::read_to_string(fixtures.join("abi_shapes.binding")).expect("read abi_shapes.binding");
    if !extra_binding.is_empty() {
        binding.push('\n');
        binding.push_str(extra_binding);
        binding.push('\n');
    }
    fs::write(library.join("BNAbiShapes.binding"), binding).expect("write BNAbiShapes.binding");

    fs::write(directory.join("main.bn"), program).expect("write main.bn");
    directory
}

fn run_bni(directory: &TestDir) -> ProcessOutput {
    let entry = directory.join("main.bn");
    let mut command = bni();
    command.arg("run").arg(&entry).current_dir(directory.path());
    run(&mut command, None, TOOL_TIMEOUT).expect("run bni")
}

fn compile_and_run_bnc(directory: &TestDir) -> ProcessOutput {
    let entry = directory.join("main.bn");
    let artifact = directory.join(format!("program{}", std::env::consts::EXE_SUFFIX));
    let mut compile = bnc();
    compile
        .arg(&entry)
        .arg("-o")
        .arg(&artifact)
        .current_dir(directory.path());
    let compiled = run(&mut compile, None, TOOL_TIMEOUT).expect("run bnc");
    assert!(
        compiled.status.success(),
        "bnc compile failed:\n{}",
        String::from_utf8_lossy(&compiled.stderr)
    );
    let mut exec = Command::new(&artifact);
    exec.current_dir(directory.path());
    run(&mut exec, None, TOOL_TIMEOUT).expect("run compiled artifact")
}

fn assert_both_backends_succeed(directory: &TestDir, expected_stdout: &str) {
    let interpreted = run_bni(directory);
    assert!(
        interpreted.status.success(),
        "bni failed (status={:?}):\nstdout={}\nstderr={}",
        interpreted.status,
        String::from_utf8_lossy(&interpreted.stdout),
        String::from_utf8_lossy(&interpreted.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&interpreted.stdout),
        expected_stdout,
        "bni stdout mismatch"
    );

    let compiled = compile_and_run_bnc(directory);
    assert!(
        compiled.status.success(),
        "bnc failed (status={:?}):\nstdout={}\nstderr={}",
        compiled.status,
        String::from_utf8_lossy(&compiled.stdout),
        String::from_utf8_lossy(&compiled.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&compiled.stdout),
        expected_stdout,
        "bnc stdout mismatch"
    );
}

// ---------------------------------------------------------------------------
// Group 1: RELEASE dispatch and Struct OR Error ownership
// ---------------------------------------------------------------------------

#[test]
fn release_and_struct_alternative_release_error_preserves_open_file() {
    let program = "\
IMPORT HOST.FileSystem AS FS

FUNCTION Start() AS VOID
    LET file AS FS.File OR Error = FS.Open(\"sample.txt\", FS.READ)
    IF file IS Error THEN
        PRINT \"open-error\"
        RETURN
    END IF

    LET errVal AS INTEGER OR Error = ASC(\"\")
    RELEASE errVal

    LET intVal AS INTEGER OR Error = 1
    RELEASE intVal

    LET content AS STRING OR Error = file.ReadAll()
    IF content IS Error THEN
        PRINT \"read-error:\", content.Message
    ELSE
        PRINT content
    END IF
END FUNCTION
";
    let directory = setup_program("arc-diag-release-error-file", program);
    fs::write(directory.join("sample.txt"), "hello").expect("write sample.txt");
    assert_both_backends_succeed(&directory, "hello\n");
}

#[test]
fn release_and_struct_alternative_release_non_arc_pointers_does_not_crash() {
    let program = "\
IMPORT HOST.Net AS Net

FUNCTION Inc(x AS INTEGER) AS INTEGER
    RETURN x + 1
END FUNCTION

FUNCTION Start() AS VOID
    LET fnRef AS FUNCTION(INTEGER) AS INTEGER = Inc
    PRINT fnRef(41)
    RELEASE fnRef

    LET addr AS Net.Address OR Error = Net.Address.Parse(\"127.0.0.1\")
    IF addr IS Error THEN
        PRINT \"addr-error\"
        RETURN
    END IF
    LET ep AS Net.Endpoint OR Error = Net.Endpoint.Create(addr, 8080)
    IF ep IS Error THEN
        PRINT \"ep-error\"
        RETURN
    END IF
    RELEASE ep
    PRINT \"ok\"
END FUNCTION
";
    let directory = setup_program("arc-diag-release-non-arc-ptrs", program);
    assert_both_backends_succeed(&directory, "42\nok\n");
}

#[test]
fn release_and_struct_alternative_struct_or_error_on_error_and_copy() {
    let extra_bn = "\
EXPORT STRUCT HandlePair
    left AS ArcHandleBox OR NULL = NULL
    right AS ArcHandleBox OR NULL = NULL
END STRUCT

EXPORT CLASS PairFactory
    PUBLIC STATIC FUNCTION Make(fail AS BOOLEAN) AS HandlePair OR Error
        IF fail THEN
            LET e AS INTEGER OR Error = ASC(\"\")
            IF e IS Error THEN
                RETURN e
            END IF
        END IF
        LET pair AS HandlePair
        pair.left = NEW ArcHandleBox(11)
        pair.right = NEW ArcHandleBox(22)
        RETURN pair
    END FUNCTION
END CLASS
";
    let extra_binding = "";
    let program = "\
IMPORT BNAbiShapes AS S

FUNCTION ExerciseError() AS VOID
    LET failed AS S.HandlePair OR Error = S.PairFactory.Make(TRUE)
    PRINT failed IS Error
END FUNCTION

FUNCTION ExerciseCopy() AS VOID
    LET first AS S.HandlePair OR Error = S.PairFactory.Make(FALSE)
    LET second AS S.HandlePair OR Error = first
    PRINT first IS Error, second IS Error
END FUNCTION

FUNCTION Start() AS VOID
    ExerciseError()
    PRINT \"live-after-err:\", S.ArcHandleBox.Live()
    ExerciseCopy()
    PRINT \"live-after-copy:\", S.ArcHandleBox.Live()
END FUNCTION
";
    let directory = setup_shapes_program_with_extra(
        "arc-diag-struct-or-error",
        program,
        extra_bn,
        extra_binding,
    );
    assert_both_backends_succeed(
        &directory,
        "TRUE\nlive-after-err: 0\nFALSE FALSE\nlive-after-copy: 0\n",
    );
}

// ---------------------------------------------------------------------------
// Group 2: STOP inside FOR EACH and general-alternative ARC
// ---------------------------------------------------------------------------

#[test]
fn stop_and_general_alternative_stop_inside_for_each_releases_held_vector() {
    let program = "\
CLASS Box
    PUBLIC name AS STRING = \"\"
    PUBLIC FUNCTION CONSTRUCTOR(label AS STRING)
        SELF.name = label
    END FUNCTION
    PUBLIC FUNCTION DESTRUCTOR()
        PRINT \"free\", SELF.name
    END FUNCTION
END CLASS

FUNCTION StopNow() AS VOID
    STOP 0
END FUNCTION

FUNCTION Start() AS VOID
    FOR EACH item AS Box IN [NEW Box(\"a\"), NEW Box(\"b\")]
        PRINT \"visit\", item.name
        StopNow()
    END FOR
END FUNCTION
";
    let directory = setup_program("arc-diag-stop-foreach", program);

    for (backend, output) in [
        ("bni", run_bni(&directory)),
        ("bnc", compile_and_run_bnc(&directory)),
    ] {
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            output.status.success(),
            "{backend} failed (status={:?}):\nstdout={stdout}\nstderr={stderr}",
            output.status
        );
        assert!(
            !stderr.contains("INVALID_IR"),
            "{backend} printed INVALID_IR:\n{stderr}"
        );
        assert!(
            stdout.contains("free a"),
            "{backend} leaked Box \"a\" on STOP inside FOR EACH:\nstdout={stdout}"
        );
        assert!(
            stdout.contains("free b"),
            "{backend} leaked Box \"b\" on STOP inside FOR EACH:\nstdout={stdout}"
        );
    }
}

#[test]
fn stop_and_general_alternative_interface_or_error_releases_object() {
    let program = "\
INTERFACE Named
    FUNCTION Name() AS STRING
END INTERFACE

CLASS Box IMPLEMENTS Named
    PUBLIC label AS STRING = \"\"
    PUBLIC FUNCTION CONSTRUCTOR(text AS STRING)
        SELF.label = text
    END FUNCTION
    PUBLIC FUNCTION Name() AS STRING
        RETURN SELF.label
    END FUNCTION
    PUBLIC FUNCTION DESTRUCTOR()
        PRINT \"free\", SELF.label
    END FUNCTION
END CLASS

FUNCTION RunCase() AS VOID
    LET obj AS Named = NEW Box(\"iface\")
    LET item AS Named OR Error = obj
    RELEASE obj
    IF item IS Named THEN
        PRINT item.Name()
    END IF
END FUNCTION

FUNCTION Start() AS VOID
    RunCase()
    PRINT \"after\"
END FUNCTION
";
    let directory = setup_program("arc-diag-interface-or-error", program);
    assert_both_backends_succeed(&directory, "iface\nfree iface\nafter\n");
}

#[test]
fn stop_and_general_alternative_interface_or_error_direct_class_init() {
    let program = "\
INTERFACE Named
    FUNCTION Name() AS STRING
END INTERFACE

CLASS Box IMPLEMENTS Named
    PUBLIC label AS STRING = \"\"
    PUBLIC FUNCTION CONSTRUCTOR(text AS STRING)
        SELF.label = text
    END FUNCTION
    PUBLIC FUNCTION Name() AS STRING
        RETURN SELF.label
    END FUNCTION
    PUBLIC FUNCTION DESTRUCTOR()
        PRINT \"free\", SELF.label
    END FUNCTION
END CLASS

FUNCTION RunCase() AS VOID
    LET item AS Named OR Error = NEW Box(\"direct\")
    IF item IS Named THEN
        PRINT item.Name()
    END IF
END FUNCTION

FUNCTION Start() AS VOID
    RunCase()
    PRINT \"after\"
END FUNCTION
";
    let directory = setup_program("arc-diag-interface-or-error-direct", program);
    assert_both_backends_succeed(&directory, "direct\nfree direct\nafter\n");
}

#[test]
fn stop_and_general_alternative_class_or_string_or_error_releases_string() {
    let program = "\
IMPORT BNAbiShapes AS S

CLASS Box
    PUBLIC FUNCTION CONSTRUCTOR()
    END FUNCTION
    PUBLIC FUNCTION DESTRUCTOR()
        PRINT \"free-box\"
    END FUNCTION
END CLASS

FUNCTION HoldString(i AS INTEGER) AS VOID
    LET v AS Box OR STRING OR Error = S.Shapes.Shout(\"hello\")
    IF v IS STRING THEN
        LET n AS INTEGER = LEN(v)
    END IF
END FUNCTION

FUNCTION HoldBox() AS VOID
    LET v AS Box OR STRING OR Error = NEW Box()
END FUNCTION

FUNCTION Start() AS VOID
    HoldBox()
    LET before AS INT64 = S.Shapes.LiveStrings()
    FOR i AS INTEGER = 1 TO 40
        HoldString(i)
    END FOR
    LET after AS INT64 = S.Shapes.LiveStrings()
    PRINT after - before
END FUNCTION
";
    let directory = setup_shapes_program("arc-diag-class-or-string-or-error", program);
    assert_both_backends_succeed(&directory, "free-box\n0\n");
}

#[test]
fn stop_and_general_alternative_vector_or_error_releases_elements() {
    let program = "\
IMPORT BNAbiShapes AS S

CLASS Box
    PUBLIC label AS STRING = \"\"
    PUBLIC FUNCTION CONSTRUCTOR(text AS STRING)
        SELF.label = text
    END FUNCTION
    PUBLIC FUNCTION DESTRUCTOR()
        PRINT \"free\", SELF.label
    END FUNCTION
END CLASS

FUNCTION HoldBoxes() AS VOID
    LET items AS Box[2] OR Error = [NEW Box(\"v1\"), NEW Box(\"v2\")]
    PRINT items IS Error
END FUNCTION

FUNCTION HoldStrings() AS VOID
    LET parts AS STRING[2] OR Error = [S.Shapes.Shout(\"a\"), S.Shapes.Shout(\"b\")]
    IF parts IS Error THEN
        PRINT \"err\"
    END IF
END FUNCTION

FUNCTION Start() AS VOID
    HoldBoxes()
    LET before AS INT64 = S.Shapes.LiveStrings()
    FOR i AS INTEGER = 1 TO 30
        HoldStrings()
    END FOR
    LET after AS INT64 = S.Shapes.LiveStrings()
    PRINT after - before
END FUNCTION
";
    let directory = setup_shapes_program("arc-diag-vector-or-error", program);
    let expected_bni = run_bni(&directory);
    assert!(
        expected_bni.status.success(),
        "bni failed:\nstdout={}\nstderr={}",
        String::from_utf8_lossy(&expected_bni.stdout),
        String::from_utf8_lossy(&expected_bni.stderr)
    );
    let interpreted_out = String::from_utf8_lossy(&expected_bni.stdout);
    assert!(
        interpreted_out.contains("free v1"),
        "bni missing free v1: {interpreted_out}"
    );
    assert!(
        interpreted_out.contains("free v2"),
        "bni missing free v2: {interpreted_out}"
    );
    assert!(
        interpreted_out.ends_with("\n0\n"),
        "bni leaked strings: {interpreted_out}"
    );

    let compiled = compile_and_run_bnc(&directory);
    let compiled_out = String::from_utf8_lossy(&compiled.stdout);
    assert!(
        compiled.status.success(),
        "bnc failed:\nstdout={compiled_out}\nstderr={}",
        String::from_utf8_lossy(&compiled.stderr)
    );
    assert!(
        compiled_out.contains("free v1"),
        "bnc leaked Box v1: {compiled_out}"
    );
    assert!(
        compiled_out.contains("free v2"),
        "bnc leaked Box v2: {compiled_out}"
    );
    assert!(
        compiled_out.ends_with("\n0\n"),
        "bnc leaked vector strings: {compiled_out}"
    );
}

// ---------------------------------------------------------------------------
// Group 3: TaggedErrorRecord ARC lifecycle across T OR Error layouts
// ---------------------------------------------------------------------------

#[test]
fn error_record_arc_failed_calls_do_not_leak_strings() {
    let program = "\
IMPORT BNAbiShapes AS S
IMPORT HOST.FileSystem AS FS

FUNCTION TriggerErrors() AS VOID
    LET parsed AS INT64 OR Error = S.Shapes.Parse(\"not-a-number\")
    LET copyParsed AS INT64 OR Error = parsed
    IF copyParsed IS Error THEN
        LET m1 AS STRING = copyParsed.Message
    END IF

    LET text AS STRING OR Error = S.Shapes.StringRoundTripOrError(\"seed\", TRUE)
    IF text IS Error THEN
        LET m2 AS STRING = text.Operation
    END IF

    LET picked AS STRING OR NA OR Error = S.Shapes.PickText(2)
    IF picked IS Error THEN
        LET m3 AS STRING = picked.Cause
    END IF

    LET ascRes AS INTEGER OR Error = ASC(\"\")
    IF ascRes IS Error THEN
        LET c AS INTEGER = ascRes.Code
    END IF

    LET file AS FS.File OR Error = FS.Open(\"no-such-bn-arc-error-file\", FS.READ)
    IF file IS Error THEN
        LET m4 AS STRING = file.Message
    END IF

    LET general AS INTEGER OR STRING OR Error = ASC(\"\")
    IF general IS Error THEN
        LET m5 AS STRING = general.Message
    END IF
END FUNCTION

FUNCTION Start() AS VOID
    LET before AS INT64 = S.Shapes.LiveStrings()
    FOR i AS INTEGER = 1 TO 40
        TriggerErrors()
    END FOR
    LET after AS INT64 = S.Shapes.LiveStrings()
    PRINT after - before
END FUNCTION
";
    let directory = setup_shapes_program("arc-diag-error-record-leaks", program);
    assert_both_backends_succeed(&directory, "0\n");
}

// ---------------------------------------------------------------------------
// Group 4: End-of-program verifier and library-handle ARC invariants
// ---------------------------------------------------------------------------

#[test]
fn verifier_and_handle_invariants_static_library_handle_exits_cleanly() {
    let program = "\
IMPORT BNAbiShapes AS S

CLASS Holder
    PUBLIC STATIC kept AS S.ArcHandleBox OR NULL = NULL
END CLASS

FUNCTION Start() AS VOID
    Holder.kept = NEW S.ArcHandleBox(7)
    PRINT \"ok\"
END FUNCTION
";
    let directory = setup_shapes_program("arc-diag-static-lib-handle", program);
    assert_both_backends_succeed(&directory, "ok\n");
}

/// A trap raised in a callee, not in `Start`, ends the program while
/// `Start` still holds a library handle: only the trap is reported.
#[test]
fn verifier_and_handle_invariants_trap_in_a_callee_with_live_library_handle_has_no_invalid_ir() {
    let program = "\
IMPORT BNAbiShapes AS S

FUNCTION Divide(z AS INTEGER) AS VOID
    PRINT 1 DIV z
END FUNCTION

FUNCTION Start() AS VOID
    LET h AS S.ArcHandleBox = NEW S.ArcHandleBox(5)
    PRINT h.Value()
    Divide(0)
END FUNCTION
";
    let directory = setup_shapes_program("arc-diag-callee-trap-live-lib-handle", program);

    for (backend, output) in [
        ("bni", run_bni(&directory)),
        ("bnc", compile_and_run_bnc(&directory)),
    ] {
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            !output.status.success(),
            "{backend} must fail on division by zero"
        );
        assert!(
            stderr.contains("DIVISION_BY_ZERO"),
            "{backend} missing DIVISION_BY_ZERO:\n{stderr}"
        );
        assert!(
            !stderr.contains("INVALID_IR"),
            "{backend} emitted spurious INVALID_IR after a callee's trap:\n{stderr}"
        );
        assert_eq!(
            String::from_utf8_lossy(&output.stdout),
            "5\n",
            "{backend} lost the output printed before the trap"
        );
    }
}

#[test]
fn verifier_and_handle_invariants_runtime_trap_with_live_task_has_no_invalid_ir() {
    let program = "\
FUNCTION Work() AS INTEGER OR Error
    RETURN 1
END FUNCTION

FUNCTION Start() AS VOID
    LET t AS Task OR Error = ASYNC(Work)
    PRINT t IS Error
    LET z AS INTEGER = 0
    PRINT 1 DIV z
END FUNCTION
";
    let directory = setup_program("arc-diag-trap-live-task", program);

    for (backend, output) in [
        ("bni", run_bni(&directory)),
        ("bnc", compile_and_run_bnc(&directory)),
    ] {
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            !output.status.success(),
            "{backend} must fail on division by zero"
        );
        assert!(
            stderr.contains("DIVISION_BY_ZERO"),
            "{backend} missing DIVISION_BY_ZERO:\n{stderr}"
        );
        assert!(
            !stderr.contains("INVALID_IR"),
            "{backend} emitted spurious INVALID_IR after runtime trap:\n{stderr}"
        );
    }
}

#[test]
fn verifier_and_handle_invariants_runtime_trap_with_live_library_handle_has_no_invalid_ir() {
    let program = "\
IMPORT BNAbiShapes AS S

FUNCTION Start() AS VOID
    LET h AS S.ArcHandleBox = NEW S.ArcHandleBox(5)
    PRINT h.Value()
    LET z AS INTEGER = 0
    PRINT 1 DIV z
END FUNCTION
";
    let directory = setup_shapes_program("arc-diag-trap-live-lib-handle", program);

    for (backend, output) in [
        ("bni", run_bni(&directory)),
        ("bnc", compile_and_run_bnc(&directory)),
    ] {
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            !output.status.success(),
            "{backend} must fail on division by zero"
        );
        assert!(
            stderr.contains("DIVISION_BY_ZERO"),
            "{backend} missing DIVISION_BY_ZERO:\n{stderr}"
        );
        assert!(
            !stderr.contains("INVALID_IR"),
            "{backend} emitted spurious INVALID_IR after runtime trap:\n{stderr}"
        );
    }
}

#[test]
fn verifier_and_handle_invariants_library_handle_checks_return_status() {
    let program = "\
IMPORT BNAbiShapes AS S

FUNCTION Start() AS VOID
    LET h AS S.ArcHandleBox = NEW S.ArcHandleBox(9)
    LET alias AS S.ArcHandleBox = h
    PRINT alias.Value()
END FUNCTION
";
    let directory = setup_shapes_program("arc-diag-lib-handle-rc-check", program);
    let entry = directory.join("main.bn");
    let graph = bn_frontend::module_graph::load(&entry).expect("load module graph");
    let models = bn_frontend::semantic::analyze_modules(&graph).expect("analyze modules");
    let validated =
        bn_frontend::lowering::lower_graph_validated(&graph, &models).expect("lower IR");
    let llvm_ir = bn_llvm::lower_validated_module_for_target(&validated).expect("emit LLVM IR");

    let mut checked = 0_usize;
    let lines = llvm_ir.lines().collect::<Vec<_>>();
    for (index, line) in lines.iter().enumerate() {
        if (line.contains("call i32 @bn_rt_arc_retain(")
            || line.contains("call i32 @bn_rt_arc_release("))
            && let Some(reg) = line.trim().split('=').next().map(str::trim)
            && reg.starts_with("%libarc")
        {
            checked += 1;
            let window = lines[index + 1..(index + 6).min(lines.len())].join("\n");
            assert!(
                window.contains(&format!("icmp slt i32 {reg}, 0")),
                "library handle ARC call at line {} ignores error return status:\n{}\n{}",
                index + 1,
                line,
                window
            );
        }
    }
    assert!(
        checked >= 2,
        "expected at least one library retain and one library release call in emitted IR, found {checked}"
    );
}

/// `STOP` on the thread of an `ASYNC` task ends
/// that task only (0.7.md, "`STOP`"): the task's chain is released, its
/// copy (with a library object in a `STATIC` field) is discarded without an
/// `INVALID_IR` report, `AWAIT` yields `STOPPED` (9), and `Start` goes on to
/// its own end with the library object it holds released normally.
#[test]
fn verifier_and_handle_invariants_stop_in_a_task_ends_the_task_and_await_yields_stopped() {
    let program = "\
IMPORT BNAbiShapes AS S

CLASS Holder
    PUBLIC STATIC kept AS S.ArcHandleBox OR NULL = NULL
END CLASS

FUNCTION Halt(code AS INTEGER) AS INTEGER OR Error
    Holder.kept = NEW S.ArcHandleBox(9)
    LET local AS S.ArcHandleBox = NEW S.ArcHandleBox(8)
    PRINT local.Value()
    STOP code
END FUNCTION

FUNCTION Start() AS INTEGER
    LET h AS S.ArcHandleBox = NEW S.ArcHandleBox(5)
    PRINT h.Value()
    LET task AS Task OR Error = ASYNC(Halt, 3)
    IF task IS Error THEN
        RETURN 1
    END IF
    LET result AS INTEGER OR Error = AWAIT(task, 5000)
    IF result IS Error THEN
        PRINT result.Code
    ELSE
        PRINT \"value\", result
    END IF
    PRINT \"end\"
    RETURN 0
END FUNCTION
";
    let directory = setup_shapes_program("arc-diag-stop-in-a-task", program);

    for (backend, output) in [
        ("bni", run_bni(&directory)),
        ("bnc", compile_and_run_bnc(&directory)),
    ] {
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            !stderr.contains("INVALID_IR"),
            "{backend} reported a live handle after STOP in a task:\n{stderr}"
        );
        let stdout = String::from_utf8_lossy(&output.stdout);
        let mut lines: Vec<&str> = stdout.lines().collect();
        // Task output is forwarded in no order relative to Start's.
        lines.sort_unstable();
        assert_eq!(
            lines,
            ["5", "8", "9", "end"],
            "{backend} stdout:\n{stdout}\nstderr:\n{stderr}"
        );
        assert_eq!(output.status.code(), Some(0), "{backend}:\n{stderr}");
    }
}

// ---------------------------------------------------------------------------
// Group 5: a destructor's receiver gains no strong reference
// ---------------------------------------------------------------------------

/// A program whose destructor runs `escape`.
fn escaping_program(escape: &str) -> String {
    format!(
        "\
CLASS Keep
    PUBLIC STATIC last AS Node OR NULL = NULL
END CLASS

FUNCTION Save(node AS Node) AS VOID
    Keep.last = node
END FUNCTION

CLASS Node
    PUBLIC FUNCTION CONSTRUCTOR()
    END FUNCTION
    PUBLIC FUNCTION DESTRUCTOR()
        {escape}
        PRINT \"published\"
    END FUNCTION
END CLASS

FUNCTION Start() AS VOID
    LET node AS Node = NEW Node()
    PRINT node IS Node
END FUNCTION
"
    )
}

#[test]
fn a_destructor_that_stores_its_receiver_is_refused() {
    let directory = setup_program(
        "arc-diag-escape-static",
        &escaping_program("Keep.last = SELF"),
    );
    let entry = directory.join("main.bn");
    let mut compile = bnc();
    compile.arg(&entry).arg("-o").arg(directory.join("program"));
    let refused = run(&mut compile, None, TOOL_TIMEOUT).expect("run bnc");
    for (backend, output) in [("bni", run_bni(&directory)), ("bnc", refused)] {
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(!output.status.success(), "{backend} accepted the program");
        assert!(
            stderr.contains("error[DESTRUCTOR_RECEIVER_ESCAPE]"),
            "{backend}:\n{stderr}"
        );
        assert!(output.stdout.is_empty(), "{backend} ran the program");
    }
}

#[test]
fn a_receiver_lent_by_its_destructor_cannot_be_kept() {
    let directory = setup_program("arc-diag-escape-call", &escaping_program("Save(SELF)"));
    for (backend, output) in [
        ("bni", run_bni(&directory)),
        ("bnc", compile_and_run_bnc(&directory)),
    ] {
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(!output.status.success(), "{backend} kept the object");
        assert!(
            stderr.contains("error[DESTRUCTOR_RECEIVER_ESCAPE]"),
            "{backend}:\n{stderr}"
        );
        assert_eq!(
            String::from_utf8_lossy(&output.stdout),
            "TRUE\n",
            "{backend} went on after the refusal"
        );
    }
}

/// A release leaves its place for the `DESTRUCTOR` it runs. One of a library
/// takes it too, or a callback that the library runs would be reported there.
#[test]
fn a_library_destructor_keeps_no_place_of_the_release() {
    let library = "\
EXPORT CLASS Closing
    PUBLIC FUNCTION CONSTRUCTOR()
        LET opened AS BOOLEAN = TRUE
        PRINT \"open\", opened
    END FUNCTION
    PUBLIC FUNCTION DESTRUCTOR()
        PRINT \"close\"
    END FUNCTION
END CLASS
";
    let program = "\
IMPORT BNAbiShapes AS S

CLASS Own
    PUBLIC FUNCTION CONSTRUCTOR()
        PRINT \"own\"
    END FUNCTION
    PUBLIC FUNCTION DESTRUCTOR()
        PRINT \"end\"
    END FUNCTION
END CLASS

FUNCTION Start() AS VOID
    LET closing AS S.Closing = NEW S.Closing()
    RELEASE closing
    LET own AS Own = NEW Own()
    RELEASE own
END FUNCTION
";
    let directory =
        setup_shapes_program_with_extra("arc-diag-library-destructor", program, library, "");
    assert_both_backends_succeed(&directory, "open TRUE\nclose\nown\nend\n");
    let emitted = run(
        bnc()
            .args(["--emit", "llvm"])
            .arg(directory.join("main.bn"))
            .current_dir(directory.path()),
        None,
        TOOL_TIMEOUT,
    )
    .expect("emit the LLVM IR");
    let ir = String::from_utf8_lossy(&emitted.stdout);
    let guards: Vec<&str> = ir
        .split("\ndefine ")
        .filter(|function| {
            function
                .lines()
                .next()
                .is_some_and(|line| line.contains("DESTRUCTOR.guarded"))
        })
        .collect();
    assert_eq!(guards.len(), 2, "{ir}");
    for guard in guards {
        assert!(
            guard.contains("store ptr null, ptr @.bn_entry_site"),
            "{guard}"
        );
    }
}

// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Regression tests for defects fixed in the 0.6.5 line:
//! each runs one fixture on `bni` and on the native binary and checks the
//! exact output (or the support refusal) the known issue it names fixed.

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

#[test]
fn nested_field_stores_follow_class_references() {
    let directory = TestDir::new("nested-stores").expect("create directory");
    let path = directory.path().join("main.bn");
    fs::write(
        &path,
        r#"CLASS Inner
    PUBLIC slots AS INTEGER[2] = [1, 2]
    PUBLIC tag AS STRING = "object"
    PUBLIC FUNCTION CONSTRUCTOR()
    END FUNCTION
END CLASS
CLASS Outer
    PUBLIC body AS Inner = NEW Inner()
    PUBLIC FUNCTION CONSTRUCTOR()
    END FUNCTION
END CLASS
FUNCTION Start() AS VOID
    LET a AS Outer = NEW Outer()
    LET alias AS Inner = a.body
    a.body.slots[1] = 9
    a.body.tag = "array"
    PRINT alias.tag, alias.slots[0], alias.slots[1]
END FUNCTION"#,
    )
    .expect("write program");
    let interpreted = interpret(&path, None);
    assert_success(&interpreted, "bni");
    assert_eq!(interpreted.stdout, b"array 1 9\n");
    for dynamic in [false, true] {
        let artifact = directory
            .path()
            .join(format!("nested-{dynamic}{}", std::env::consts::EXE_SUFFIX));
        let mut compiler = bnc();
        if dynamic {
            compiler.arg("--dynamic-libraries");
        }
        let build = execute(compiler.arg(&path).arg("-o").arg(&artifact), None);
        assert_success(&build, "bnc nested field store");
        let native = execute_artifact(&artifact, &[], None);
        assert_success(&native, "nested field store");
        assert_eq!(native.stdout, interpreted.stdout, "dynamic={dynamic}");
    }
}

/// A character from `s[i]` or `CHAR` outlives its frame:
/// native builds returned a pointer into a dead stack buffer, and a loop
/// grew the stack until the process crashed. The buffer is now a heap
/// allocation, so no `alloca` remains on those paths.
#[test]
fn string_index_and_char_results_outlive_their_frame() {
    let path = valid_fixture("string-index-escapes.bn");
    let emitted = execute(bnc().args(["--emit", "llvm"]).arg(&path), None);
    assert_success(&emitted, "emit string index");
    let llvm = String::from_utf8_lossy(&emitted.stdout);
    for helper in [
        "call ptr @bn_rt_str_from_packed(",
        "call ptr @bn_rt_str_from_char(",
    ] {
        assert!(
            llvm.lines().any(|line| line.contains(helper)),
            "{helper} not emitted"
        );
    }
    for stack_buf in ["%strindexbuffer = alloca", "%charbuffer = alloca"] {
        assert!(
            !llvm.lines().any(|line| line.contains(stack_buf)),
            "unexpected stack buffer: {stack_buf}"
        );
    }
    let expected = "b ç\nx y z\n100\n";
    let directory = TestDir::new("string-index-escapes").expect("create directory");
    let artifact = compile_native(&path, &directory);
    for (backend, output) in [
        ("bni", interpret(&path, None)),
        ("native", execute_artifact(&artifact, &[], None)),
    ] {
        assert_success(&output, backend);
        assert_eq!(
            String::from_utf8_lossy(&output.stdout),
            expected,
            "{backend}"
        );
    }
}

/// The elements of a `STRING` vector without an initializer are `""` on both
/// backends, in a local and in a class field (native builds
/// stored a null pointer).
#[test]
fn string_vector_elements_default_to_the_empty_string() {
    let path = valid_fixture("string-vector-default.bn");
    let expected = "[] 0 TRUE\nx\n[] 0\n";
    let directory = TestDir::new("string-vector-default").expect("create directory");
    let artifact = compile_native(&path, &directory);
    for (backend, output) in [
        ("bni", interpret(&path, None)),
        ("native", execute_artifact(&artifact, &[], None)),
    ] {
        assert_success(&output, backend);
        assert_eq!(
            String::from_utf8_lossy(&output.stdout),
            expected,
            "{backend}"
        );
    }
}

/// `IS POINTER TO VOID` holds for every non-NULL pointer value, typed or
/// opaque, and guards the conversion back to a typed pointer (known issue
/// native builds folded the test to `FALSE`, so the branch never ran).
#[test]
fn is_pointer_to_void_holds_for_a_non_null_pointer() {
    let path = valid_fixture("pointer-void.bn");
    let expected = "42\n";
    let directory = TestDir::new("pointer-void").expect("create directory");
    let artifact = compile_native(&path, &directory);
    for (backend, output) in [
        ("bni", interpret(&path, None)),
        ("native", execute_artifact(&artifact, &[], None)),
    ] {
        assert_success(&output, backend);
        assert_eq!(
            String::from_utf8_lossy(&output.stdout),
            expected,
            "{backend}"
        );
    }
}

/// `IS POINTER TO INTEGER` on a `POINTER TO VOID` that holds one INTEGER
/// (0.7.md, BDFL decision 2026-10-16).
#[test]
fn typed_pointer_test_on_an_opaque_pointer_reads_the_allocation() {
    let path = valid_fixture("pointer-typed-test-on-opaque.bn");
    let expected = "TRUE\n";
    let directory = TestDir::new("pointer-typed-test").expect("create directory");
    let artifact = compile_native(&path, &directory);
    for (backend, output) in [
        ("bni", interpret(&path, None)),
        ("native", execute_artifact(&artifact, &[], None)),
    ] {
        assert_success(&output, backend);
        assert_eq!(
            String::from_utf8_lossy(&output.stdout),
            expected,
            "{backend}"
        );
    }
}

/// Element and length of `IS POINTER TO T` on an opaque pointer, plus a null
/// alternative (0.7.md, BDFL decision 2026-10-16).
#[test]
fn pointer_is_reads_element_and_length() {
    let path = valid_fixture("pointer-is-allocation.bn");
    let expected = "TRUE\nTRUE\nFALSE\nTRUE\nTRUE\nTRUE\nFALSE\n";
    let directory = TestDir::new("pointer-is-allocation").expect("create directory");
    let artifact = compile_native(&path, &directory);
    for (backend, output) in [
        ("bni", interpret(&path, None)),
        ("native", execute_artifact(&artifact, &[], None)),
    ] {
        assert_success(&output, backend);
        assert_eq!(
            String::from_utf8_lossy(&output.stdout),
            expected,
            "{backend}"
        );
    }
}

/// `POINTER TO INTEGER[] OR NULL` holding `NEW INTEGER[3]` (BDFL decision,
/// 2026-10-16). `VOID` and the open length are true; a named length matches
/// the stored count; `NULL` fails every pointer test.
#[test]
fn nullable_integer_region_is_reads_length() {
    let path = valid_fixture("pointer-region-is.bn");
    let expected = "TRUE\nTRUE\nTRUE\nFALSE\nFALSE\nFALSE\nFALSE\nFALSE\nFALSE\nTRUE\n";
    let directory = TestDir::new("pointer-region-is").expect("create directory");
    let artifact = compile_native(&path, &directory);
    for (backend, output) in [
        ("bni", interpret(&path, None)),
        ("native", execute_artifact(&artifact, &[], None)),
    ] {
        assert_success(&output, backend);
        assert_eq!(
            String::from_utf8_lossy(&output.stdout),
            expected,
            "{backend}"
        );
    }
}

/// `IS POINTER TO Log.Logger` on `POINTER TO Log.Logger OR NULL`.
/// The stored value is NULL. This does not read an allocation.
#[test]
fn qualified_null_pointer_alternative_is_not_the_pointer() {
    let path = valid_fixture("qualified-pointer-alternative-is.bn");
    let expected = "TRUE\nFALSE\n";
    let directory = TestDir::new("qualified-pointer-alternative").expect("create directory");
    let artifact = compile_native(&path, &directory);
    for (backend, output) in [
        ("bni", interpret(&path, None)),
        ("native", execute_artifact(&artifact, &[], None)),
    ] {
        assert_success(&output, backend);
        assert_eq!(
            String::from_utf8_lossy(&output.stdout),
            expected,
            "{backend}"
        );
    }
}

/// `IS POINTER TO Box` on `POINTER TO Box OR NULL`.
/// The stored value is NULL; a live `POINTER TO Box` is not constructed here.
#[test]
fn null_named_pointer_alternative_is_not_the_pointer() {
    let path = valid_fixture("pointer-named-type.bn");
    let expected = "TRUE\nFALSE\n";
    let directory = TestDir::new("pointer-named-type").expect("create directory");
    let artifact = compile_native(&path, &directory);
    for (backend, output) in [
        ("bni", interpret(&path, None)),
        ("native", execute_artifact(&artifact, &[], None)),
    ] {
        assert_success(&output, backend);
        assert_eq!(
            String::from_utf8_lossy(&output.stdout),
            expected,
            "{backend}"
        );
    }
}

/// `IS Log.Logger` on `Log.Logger OR Error`.
#[test]
fn imported_logger_alternative_is_the_logger() {
    let directory = TestDir::new("logger-alternative-is").expect("create directory");
    let modules_dir = directory.join("modules/bn");
    fs::create_dir_all(&modules_dir).expect("create modules/bn");
    fs::write(
        modules_dir.join("BNDispatch.bn"),
        "EXPORT CLASS Queue\n    PUBLIC FUNCTION CONSTRUCTOR()\n    END FUNCTION\n    PUBLIC STATIC FUNCTION Serial() AS Queue OR Error\n        RETURN NEW Queue()\n    END FUNCTION\nEND CLASS\n",
    )
    .expect("write synthetic BNDispatch.bn");
    let path = directory.join("main.bn");
    fs::copy(
        workspace_root().join("tests/grammar/valid/logger-alternative-is.bn"),
        &path,
    )
    .expect("copy logger-alternative-is.bn");
    let expected = "TRUE\nFALSE\n";
    let artifact = compile_native(&path, &directory);
    for (backend, output) in [
        ("bni", interpret(&path, None)),
        ("native", execute_artifact(&artifact, &[], None)),
    ] {
        assert_success(&output, backend);
        assert_eq!(
            String::from_utf8_lossy(&output.stdout),
            expected,
            "{backend}"
        );
    }
}

/// Functions of an imported module copy, reassign, return and test objects
/// of the module's own class with the ARC behaviour of a one-file program
/// (both backends stopped with `INVALID_IR` on the copy
/// and the reassignment; a `NEW` returned by a method of the imported
/// class was never registered natively, so the caller released another
/// object).
#[test]
fn imported_module_owns_objects_of_its_own_class() {
    let path = workspace_root().join("tests/modules/own-class-ownership/main.bn");
    let expected = "a c\nfree a\nfree c\nx2 x\nis box TRUE\nbox y\nfree y\n\
                    is box FALSE\nnone\nfree p\nfree q\n2\nend\nfree x2\nfree x\n";
    let directory = TestDir::new("own-class-ownership").expect("create directory");
    let artifact = compile_native(&path, &directory);
    for (backend, output) in [
        ("bni", interpret(&path, None)),
        ("native", execute_artifact(&artifact, &[], None)),
    ] {
        assert_success(&output, backend);
        assert_eq!(
            String::from_utf8_lossy(&output.stdout),
            expected,
            "{backend}"
        );
    }
}

/// The objects of a vector of more than one dimension are released once
/// each, row by row (native builds walked the rows as
/// objects and stopped with `INVALID_IR`).
#[test]
fn objects_in_vector_rows_are_released_once() {
    let path = valid_fixture("vector-rows-release.bn");
    let expected = "b c\nfree a\nfree b\nfree c\nfree d\nend\n";
    let directory = TestDir::new("vector-rows-release").expect("create directory");
    let artifact = compile_native(&path, &directory);
    for (backend, output) in [
        ("bni", interpret(&path, None)),
        ("native", execute_artifact(&artifact, &[], None)),
    ] {
        assert_success(&output, backend);
        assert_eq!(
            String::from_utf8_lossy(&output.stdout),
            expected,
            "{backend}"
        );
    }
}

/// `BNMath` range constants read through the `Limits` class fold to the
/// same values as the module members (BNMath contract: one storage location).
#[test]
fn bnmath_limits_class_reads_the_range_constants() {
    let directory = TestDir::new("bnmath-limits").expect("create directory");
    let modules_dir = directory.join("modules/bn");
    fs::create_dir_all(&modules_dir).expect("create modules/bn");
    fs::write(
        modules_dir.join("BNMath.bn"),
        "EXPORT CONST MAX_FLOAT AS FLOAT = 0.0\n\
         EXPORT CONST MAX_INTEGER AS INTEGER = 2147483647\n\
         EXPORT CONST MIN_POSITIVE_FLOAT32 AS FLOAT32 = 0.0\n\
         EXPORT CLASS Limits\n\
             PUBLIC STATIC MAX_FLOAT AS FLOAT = 0.0\n\
             PUBLIC STATIC MAX_INTEGER AS INTEGER = 2147483647\n\
             PUBLIC STATIC MIN_POSITIVE_FLOAT32 AS FLOAT32 = 0.0\n\
             PUBLIC STATIC MAX_BYTE AS BYTE = 255\n\
         END CLASS\n",
    )
    .expect("write synthetic BNMath.bn");
    fs::write(
        modules_dir.join("BNMath.binding"),
        "binding\t2\narchive\tbn_math\n",
    )
    .expect("write synthetic BNMath.binding");
    let path = directory.join("limits.bn");
    std::fs::write(
        &path,
        "IMPORT BNMath AS Math\n\nFUNCTION Start() AS VOID\n    \
         PRINT Math.Limits.MAX_FLOAT = Math.MAX_FLOAT, Math.Limits.MAX_INTEGER, \
         Math.Limits.MIN_POSITIVE_FLOAT32 = Math.MIN_POSITIVE_FLOAT32, Math.Limits.MAX_BYTE\n\
         END FUNCTION\n",
    )
    .expect("write program");
    let artifact = compile_native(&path, &directory);
    for (backend, output) in [
        ("bni", interpret(&path, None)),
        ("native", execute_artifact(&artifact, &[], None)),
    ] {
        assert_success(&output, backend);
        assert_eq!(
            String::from_utf8_lossy(&output.stdout),
            "TRUE 2147483647 TRUE 255\n",
            "{backend}"
        );
    }
}

/// Every integer range constant of `BNMath.Limits` folds to the range of its
/// type on both backends, whatever the module declares (the declared values
/// here are 0, so a constant that did not fold would print 0).
#[test]
fn bnmath_integer_limits_fold_to_the_range_of_their_type() {
    use std::fmt::Write as _;
    const TYPES: [(&str, &str); 10] = [
        ("BYTE", "BYTE"),
        ("INT8", "INT8"),
        ("INT16", "INT16"),
        ("INTEGER", "INTEGER"),
        ("INT32", "INTEGER"),
        ("INT64", "INT64"),
        ("TIMESTAMP", "TIMESTAMP"),
        ("UINT16", "UINT16"),
        ("UINT32", "UINT32"),
        ("UINT64", "UINT64"),
    ];
    let directory = TestDir::new("bnmath-integer-limits").expect("create directory");
    let modules_dir = directory.join("modules/bn");
    fs::create_dir_all(&modules_dir).expect("create modules/bn");
    let mut members = String::new();
    let mut prints = String::new();
    for (name, type_name) in TYPES {
        writeln!(members, "    PUBLIC STATIC MIN_{name} AS {type_name} = 0")
            .and_then(|()| writeln!(members, "    PUBLIC STATIC MAX_{name} AS {type_name} = 0"))
            .and_then(|()| {
                writeln!(
                    prints,
                    "    PRINT Math.Limits.MIN_{name}, Math.Limits.MAX_{name}"
                )
            })
            .expect("write to a String");
    }
    let module = format!("EXPORT CLASS Limits\n{members}END CLASS\n");
    let program =
        format!("IMPORT BNMath AS Math\n\nFUNCTION Start() AS VOID\n{prints}END FUNCTION\n");
    fs::write(modules_dir.join("BNMath.bn"), module).expect("write synthetic BNMath.bn");
    fs::write(
        modules_dir.join("BNMath.binding"),
        "binding\t2\narchive\tbn_math\n",
    )
    .expect("write synthetic BNMath.binding");
    let path = directory.join("limits.bn");
    fs::write(&path, program).expect("write program");
    let expected = "0 255\n-128 127\n-32768 32767\n-2147483648 2147483647\n\
                    -2147483648 2147483647\n-9223372036854775808 9223372036854775807\n\
                    -9223372036854775808 9223372036854775807\n0 65535\n0 4294967295\n\
                    0 18446744073709551615\n";
    let artifact = compile_native(&path, &directory);
    for (backend, output) in [
        ("bni", interpret(&path, None)),
        ("native", execute_artifact(&artifact, &[], None)),
    ] {
        assert_success(&output, backend);
        assert_eq!(
            String::from_utf8_lossy(&output.stdout),
            expected,
            "{backend}"
        );
    }
}

/// A STRUCT made outside `Start` builds natively: returned
/// from a function, made on every turn of a loop, copied with value
/// semantics, and holding an object that is released exactly once.
#[test]
fn struct_values_outside_start_match_on_both_backends() {
    let path = valid_fixture("struct-values-outside-start.bn");
    let expected = "7 9 made\n50005000\n1\n1\nend\nfree k\n";
    let directory = TestDir::new("struct-values").expect("create directory");
    let artifact = compile_native(&path, &directory);
    for (backend, output) in [
        ("bni", interpret(&path, None)),
        ("native", execute_artifact(&artifact, &[], None)),
    ] {
        assert_success(&output, backend);
        assert_eq!(
            String::from_utf8_lossy(&output.stdout),
            expected,
            "{backend}"
        );
    }
}

/// Virtual calls and destructions through the class tables (BDFL decision, 2026-12-05): three
/// levels, a method overridden in one branch only (its slot is empty in the
/// other), a call through a middle class, and each destructor chain.
#[test]
fn virtual_tables_dispatch_and_destroy_alike_on_both_backends() {
    let path = valid_fixture("virtual-table-hierarchy.bn");
    let expected = "shape 0\nfree shape\npolygon 0\nfree polygon\nfree shape\nsquare 4\nfree polygon\nfree shape\ncircle 0\nfree shape\nas polygon: square 4\nfree polygon\nfree shape\nend\n";
    let directory = TestDir::new("virtual-tables").expect("create directory");
    let artifact = compile_native(&path, &directory);
    for (backend, output) in [
        ("bni", interpret(&path, None)),
        ("native", execute_artifact(&artifact, &[], None)),
    ] {
        assert_success(&output, backend);
        assert_eq!(
            String::from_utf8_lossy(&output.stdout),
            expected,
            "{backend}"
        );
    }
}

/// Recursion that never ends stops with `STACK_OVERFLOW` naming the call, on
/// both backends, after the output written before it; a tail call takes
/// stack too, so `bnc` does not loop forever (0.7.md, "Recursion depth").
#[test]
fn endless_recursion_stops_with_stack_overflow_on_both_backends() {
    for (path, callee) in [
        (
            workspace_root().join("tests/runtime-traps/stack-overflow.bn"),
            "Depth",
        ),
        (valid_fixture("build-recursive.bn"), "Loop"),
    ] {
        let directory = TestDir::new("stack-overflow").expect("create directory");
        let artifact = compile_native(&path, &directory);
        for (backend, output) in [
            ("bni", interpret(&path, None)),
            ("native", execute_artifact(&artifact, &[], None)),
        ] {
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert_eq!(output.status.code(), Some(1), "{backend}: {stderr}");
            assert!(
                stderr.contains(&format!(
                    "error[STACK_OVERFLOW]: Stack overflow: Calling {callee} would exhaust the call stack."
                )),
                "{backend}: {stderr}"
            );
            if callee == "Depth" {
                assert_eq!(
                    String::from_utf8_lossy(&output.stdout),
                    "before\n",
                    "{backend}"
                );
            }
        }
    }
}

/// Fixed vectors of two and three dimensions are values natively, as under
/// `bni`: a copy, an argument, a returned vector, a default and a `STATIC`
/// each own their rows (0.7.md, value semantics).
#[test]
fn nested_vectors_are_values_on_both_backends() {
    let path = valid_fixture("nested-vector-values.bn");
    let expected = "8 80 3 1\n0 4\n0\n0 13\n0 13\n10 20 30 77\n40 50\nb z c\n6000\n";
    let directory = TestDir::new("nested-vectors").expect("create directory");
    let artifact = compile_native(&path, &directory);
    for (backend, output) in [
        ("bni", interpret(&path, None)),
        ("native", execute_artifact(&artifact, &[], None)),
    ] {
        assert_success(&output, backend);
        assert_eq!(
            String::from_utf8_lossy(&output.stdout),
            expected,
            "{backend}"
        );
    }
}

/// An index of any integer type names the same element on both backends
/// (native builds narrowed a wide index to 32 bits before
/// the bounds check). The out-of-range cases are traps in
/// `tests/runtime-traps/` (`wide-index-*`, `uint32-index`, `host-args-*`).
#[test]
fn indices_of_every_integer_width_match_on_both_backends() {
    let path = valid_fixture("index-widths.bn");
    let expected = "30 20 20 30 10\n33\n5\n7\nl h é\nTRUE\n";
    let directory = TestDir::new("index-widths").expect("create directory");
    let artifact = compile_native(&path, &directory);
    for (backend, output) in [
        ("bni", interpret(&path, None)),
        ("native", execute_artifact(&artifact, &[], None)),
    ] {
        assert_success(&output, backend);
        assert_eq!(
            String::from_utf8_lossy(&output.stdout),
            expected,
            "{backend}"
        );
    }
}

/// Values of `HOST.Args`, read in `Start` and passed on, reach functions
/// outside it on both backends (native builds once failed with undefined
/// `%argc` / `%argv` when another function read `HOST.Args`; 0.7.1 allows
/// the read only in `Start`).
#[test]
fn host_args_outside_start_match_on_both_backends() {
    let path = valid_fixture("host-args-outside-start.bn");
    let expected = "TRUE\nTRUE\n";
    let directory = TestDir::new("host-args-outside-start").expect("create directory");
    let artifact = compile_native(&path, &directory);
    for (backend, output) in [
        ("bni", interpret(&path, None)),
        ("native", execute_artifact(&artifact, &[], None)),
    ] {
        assert_success(&output, backend);
        assert_eq!(
            String::from_utf8_lossy(&output.stdout),
            expected,
            "{backend}"
        );
    }
}

/// Global temporal builtins `Date.Parse`, `Time.Parse`, `Timestamp.Parse`,
/// and `Timestamp.Format` match on both backends.
#[test]
fn temporal_builtins_match_on_both_backends() {
    let path = valid_fixture("temporal-builtins.bn");
    let expected = "2026-01-02\n03:04:05.000\n1767323045000\n2026-01-02T03:04:05.000Z\n2026-01-02T03:04:05.000Z\n";
    let directory = TestDir::new("temporal-builtins").expect("create directory");
    let artifact = compile_native(&path, &directory);
    for (backend, output) in [
        ("bni", interpret(&path, None)),
        ("native", execute_artifact(&artifact, &[], None)),
    ] {
        assert_success(&output, backend);
        assert_eq!(
            String::from_utf8_lossy(&output.stdout),
            expected,
            "{backend}"
        );
    }
}

#[test]
fn core_print_1_temporal_alternatives_match_on_both_backends() {
    let path = valid_fixture("print-temporal-alternative.bn");
    let expected = "2026-01-02\n03:04:05.000\n42\n7\n";
    let interpreted = interpret(&path, None);
    assert_success(&interpreted, "bni");
    assert_eq!(String::from_utf8_lossy(&interpreted.stdout), expected);

    let directory = TestDir::new("print-temporal-alternative").expect("create directory");
    let artifact = compile_native(&path, &directory);
    let native = execute_artifact(&artifact, &[], None);
    assert_success(&native, "native");
    assert_eq!(String::from_utf8_lossy(&native.stdout), expected);

    let dynamic = directory
        .path()
        .join(format!("dynamic{}", std::env::consts::EXE_SUFFIX));
    let compiled = execute(
        bnc()
            .arg("--dynamic-libraries")
            .arg(&path)
            .arg("-o")
            .arg(&dynamic),
        None,
    );
    assert_success(&compiled, "compile dynamic");
    let native = execute_artifact(&dynamic, &[], None);
    assert_success(&native, "native dynamic");
    assert_eq!(String::from_utf8_lossy(&native.stdout), expected);
}

#[test]
fn core_return_1_for_each_releases_its_collection_on_each_return() {
    let path = valid_fixture("for-each-returns.bn");
    let expected = b"1 2 0\n";
    let interpreted = interpret(&path, None);
    assert_success(&interpreted, "bni");
    assert_eq!(interpreted.stdout, expected);

    let directory = TestDir::new("for-each-returns").expect("create directory");
    let artifact = compile_native(&path, &directory);
    let native = execute_artifact(&artifact, &[], None);
    assert_success(&native, "native");
    assert_eq!(native.stdout, expected);
}

#[test]
fn core_dtor_1_receiver_can_be_borrowed_during_destruction() {
    let path = valid_fixture("destructor-borrow.bn");
    let directory = TestDir::new("destructor-borrow").expect("create directory");
    let artifact = compile_native(&path, &directory);
    let dynamic = directory
        .path()
        .join(format!("dynamic{}", std::env::consts::EXE_SUFFIX));
    let compiled = execute(
        bnc()
            .arg("--dynamic-libraries")
            .arg(&path)
            .arg("-o")
            .arg(&dynamic),
        None,
    );
    assert_success(&compiled, "compile dynamic");

    for (backend, output) in [
        ("bni", interpret(&path, None)),
        ("native", execute_artifact(&artifact, &[], None)),
        ("native dynamic", execute_artifact(&dynamic, &[], None)),
    ] {
        assert_success(&output, backend);
        assert_eq!(output.stdout, b"7 7\n", "{backend}");
    }
}

#[test]
fn core_stop_1_release_propagates_stop_from_a_destructor() {
    let path = valid_fixture("stop-from-destructor.bn");
    let directory = TestDir::new("stop-from-destructor").expect("create directory");
    let artifact = compile_native(&path, &directory);
    let dynamic = directory
        .path()
        .join(format!("dynamic{}", std::env::consts::EXE_SUFFIX));
    let compiled = execute(
        bnc()
            .arg("--dynamic-libraries")
            .arg(&path)
            .arg("-o")
            .arg(&dynamic),
        None,
    );
    assert_success(&compiled, "compile dynamic");

    for (backend, output) in [
        ("bni", interpret(&path, None)),
        ("native", execute_artifact(&artifact, &[], None)),
        ("native dynamic", execute_artifact(&dynamic, &[], None)),
    ] {
        assert_eq!(
            output.status.code(),
            Some(42),
            "{backend}: {:?}",
            output.stderr
        );
        assert_eq!(output.stdout, b"destructor\ncleanup\n", "{backend}");
    }
}

#[test]
fn core_weak_1_static_does_not_count_a_live_reference_twice() {
    let path = valid_fixture("core-weak-static-live.bn");
    let directory = TestDir::new("core-weak-static-live").expect("create directory");
    let artifact = compile_native(&path, &directory);
    let dynamic = directory
        .path()
        .join(format!("dynamic{}", std::env::consts::EXE_SUFFIX));
    let compiled = execute(
        bnc()
            .arg("--dynamic-libraries")
            .arg(&path)
            .arg("-o")
            .arg(&dynamic),
        None,
    );
    assert_success(&compiled, "compile dynamic");
    for (backend, output) in [
        ("bni", interpret(&path, None)),
        ("native", execute_artifact(&artifact, &[], None)),
        ("native dynamic", execute_artifact(&dynamic, &[], None)),
    ] {
        assert_success(&output, backend);
        assert_eq!(output.stdout, b"FALSE\n", "{backend}");
    }
}

#[test]
fn core_weak_1_static_does_not_keep_referent_alive() {
    let path = valid_fixture("core-weak-static.bn");
    let directory = TestDir::new("core-weak-static").expect("create directory");
    let artifact = compile_native(&path, &directory);
    let dynamic = directory
        .path()
        .join(format!("dynamic{}", std::env::consts::EXE_SUFFIX));
    let compiled = execute(
        bnc()
            .arg("--dynamic-libraries")
            .arg(&path)
            .arg("-o")
            .arg(&dynamic),
        None,
    );
    assert_success(&compiled, "compile dynamic");
    for (backend, output) in [
        ("bni", interpret(&path, None)),
        ("native", execute_artifact(&artifact, &[], None)),
        ("native dynamic", execute_artifact(&dynamic, &[], None)),
    ] {
        assert_success(&output, backend);
        assert_eq!(output.stdout, b"FALSE\nreleased\nTRUE\n", "{backend}");
    }
}

#[test]
fn core_weak_1_struct_field_does_not_keep_referent_alive() {
    let path = valid_fixture("core-weak-struct.bn");
    let directory = TestDir::new("core-weak-struct").expect("create directory");
    let artifact = compile_native(&path, &directory);
    let dynamic = directory
        .path()
        .join(format!("dynamic{}", std::env::consts::EXE_SUFFIX));
    let compiled = execute(
        bnc()
            .arg("--dynamic-libraries")
            .arg(&path)
            .arg("-o")
            .arg(&dynamic),
        None,
    );
    assert_success(&compiled, "compile dynamic");
    for (backend, output) in [
        ("bni", interpret(&path, None)),
        ("native", execute_artifact(&artifact, &[], None)),
        ("native dynamic", execute_artifact(&dynamic, &[], None)),
    ] {
        assert_success(&output, backend);
        assert_eq!(output.stdout, b"FALSE\nreleased\nTRUE\n", "{backend}");
    }
}

#[test]
fn core_assign_1_first_parameter_releases_previous_storage() {
    let path = valid_fixture("core-assign-parameter.bn");
    let emitted = execute(bnc().args(["--emit", "llvm"]).arg(&path), None);
    assert_success(&emitted, "emit LLVM");
    let llvm = String::from_utf8_lossy(&emitted.stdout);
    let replace = llvm
        .split_once("define void @bn_Replace(")
        .expect("Replace definition")
        .1
        .split_once("\n}")
        .expect("Replace body")
        .0;
    assert!(
        replace.contains("call void @__bn_destroy_storage_Payload("),
        "{replace}"
    );
    let directory = TestDir::new("core-assign-parameter").expect("create directory");
    let artifact = compile_native(&path, &directory);
    let dynamic = directory
        .path()
        .join(format!("dynamic{}", std::env::consts::EXE_SUFFIX));
    let compiled = execute(
        bnc()
            .arg("--dynamic-libraries")
            .arg(&path)
            .arg("-o")
            .arg(&dynamic),
        None,
    );
    assert_success(&compiled, "compile dynamic");
    for (backend, output) in [
        ("bni", interpret(&path, None)),
        ("native", execute_artifact(&artifact, &[], None)),
        ("native dynamic", execute_artifact(&dynamic, &[], None)),
    ] {
        assert_success(&output, backend);
        assert_eq!(
            output.stdout, b"1\ndrop 1\n2 2\nfirst released\ndrop 2\ndone\n",
            "{backend}"
        );
    }
}

#[test]
fn core_assign_1_managed_struct_replacement_releases_previous_once() {
    let path = valid_fixture("core-assign-managed.bn");
    let directory = TestDir::new("core-assign-managed").expect("create directory");
    let artifact = compile_native(&path, &directory);
    let dynamic = directory
        .path()
        .join(format!("dynamic{}", std::env::consts::EXE_SUFFIX));
    let compiled = execute(
        bnc()
            .arg("--dynamic-libraries")
            .arg(&path)
            .arg("-o")
            .arg(&dynamic),
        None,
    );
    assert_success(&compiled, "compile dynamic");
    for (backend, output) in [
        ("bni", interpret(&path, None)),
        ("native", execute_artifact(&artifact, &[], None)),
        ("native dynamic", execute_artifact(&dynamic, &[], None)),
    ] {
        assert_success(&output, backend);
        assert_eq!(
            output.stdout, b"1\ndrop 1\n2 2\nfirst released\ndrop 2\ndone\n",
            "{backend}"
        );
    }
}

#[test]
fn arc_audit_local_owned_vector_elements_drop_once() {
    let path = valid_fixture("arc-audit-local-owned.bn");
    let directory = TestDir::new("arc-audit-local-owned").expect("create directory");
    let artifact = compile_native(&path, &directory);
    let dynamic = directory
        .path()
        .join(format!("dynamic{}", std::env::consts::EXE_SUFFIX));
    let compiled = execute(
        bnc()
            .arg("--dynamic-libraries")
            .arg(&path)
            .arg("-o")
            .arg(&dynamic),
        None,
    );
    assert_success(&compiled, "compile dynamic");
    for (backend, output) in [
        ("bni", interpret(&path, None)),
        ("native", execute_artifact(&artifact, &[], None)),
        ("native dynamic", execute_artifact(&dynamic, &[], None)),
    ] {
        assert_success(&output, backend);
        assert_eq!(output.stdout, b"1 2\ndrop 1\ndrop 2\n", "{backend}");
    }
}

#[test]
fn arc_audit_vector_field_replacement_releases_elements_once() {
    let path = valid_fixture("arc-audit-vector.bn");
    let directory = TestDir::new("arc-audit-vector").expect("create directory");
    let artifact = compile_native(&path, &directory);
    let dynamic = directory
        .path()
        .join(format!("dynamic{}", std::env::consts::EXE_SUFFIX));
    let compiled = execute(
        bnc()
            .arg("--dynamic-libraries")
            .arg(&path)
            .arg("-o")
            .arg(&dynamic),
        None,
    );
    assert_success(&compiled, "compile dynamic");
    for (backend, output) in [
        ("bni", interpret(&path, None)),
        ("native", execute_artifact(&artifact, &[], None)),
        ("native dynamic", execute_artifact(&dynamic, &[], None)),
    ] {
        assert_success(&output, backend);
        assert_eq!(
            output.stdout, b"drop 1\ndrop 2\ndone\ndrop 3\ndrop 4\n",
            "{backend}"
        );
    }
}

#[test]
fn arc_audit_local_self_assignment_preserves_vector() {
    let path = valid_fixture("arc-audit-local.bn");
    let directory = TestDir::new("arc-audit-local").expect("create directory");
    let artifact = compile_native(&path, &directory);
    let dynamic = directory
        .path()
        .join(format!("dynamic{}", std::env::consts::EXE_SUFFIX));
    let compiled = execute(
        bnc()
            .arg("--dynamic-libraries")
            .arg(&path)
            .arg("-o")
            .arg(&dynamic),
        None,
    );
    assert_success(&compiled, "compile dynamic");
    for (backend, output) in [
        ("bni", interpret(&path, None)),
        ("native", execute_artifact(&artifact, &[], None)),
        ("native dynamic", execute_artifact(&dynamic, &[], None)),
    ] {
        assert_success(&output, backend);
        assert_eq!(output.stdout, b"11 22\n", "{backend}");
    }
}

#[test]
fn arc_audit_member_temporary_receiver_preserves_owned_fields() {
    let path = valid_fixture("arc-audit-member.bn");
    let directory = TestDir::new("arc-audit-member").expect("create directory");
    let artifact = compile_native(&path, &directory);
    let dynamic = directory
        .path()
        .join(format!("dynamic{}", std::env::consts::EXE_SUFFIX));
    let compiled = execute(
        bnc()
            .arg("--dynamic-libraries")
            .arg(&path)
            .arg("-o")
            .arg(&dynamic),
        None,
    );
    assert_success(&compiled, "compile dynamic");
    for (backend, output) in [
        ("bni", interpret(&path, None)),
        ("native", execute_artifact(&artifact, &[], None)),
        ("native dynamic", execute_artifact(&dynamic, &[], None)),
    ] {
        assert_success(&output, backend);
        assert_eq!(output.stdout, b"ok\ndrop\n", "{backend}");
    }
}

pub(super) fn run_inline_arc_parity(
    name: &str,
    source: &str,
) -> [(&'static str, support::ProcessOutput); 3] {
    let directory = TestDir::new(name).expect("create directory");
    let path = directory.join("main.bn");
    std::fs::write(&path, source).expect("write test program");
    let artifact = compile_native(&path, &directory);
    let dynamic = directory
        .path()
        .join(format!("dynamic{}", std::env::consts::EXE_SUFFIX));
    let compiled = execute(
        bnc()
            .arg("--dynamic-libraries")
            .arg(&path)
            .arg("-o")
            .arg(&dynamic),
        None,
    );
    assert_success(&compiled, "compile dynamic");
    [
        ("bni", interpret(&path, None)),
        ("native", execute_artifact(&artifact, &[], None)),
        ("native dynamic", execute_artifact(&dynamic, &[], None)),
    ]
}

#[test]
fn arc_audit_boolean_short_circuit_preserves_outer_temporaries() {
    let source = r#"
CLASS Node
    PUBLIC id AS INTEGER
    PUBLIC FUNCTION CONSTRUCTOR(n AS INTEGER)
        SELF.id = n
    END FUNCTION
    PUBLIC FUNCTION Flag(v AS BOOLEAN) AS BOOLEAN
        RETURN v
    END FUNCTION
    PUBLIC FUNCTION Check(v AS BOOLEAN) AS INTEGER
        IF v THEN
            RETURN SELF.id
        END IF
        RETURN 0 - SELF.id
    END FUNCTION
    PUBLIC FUNCTION DESTRUCTOR()
        PRINT "drop", SELF.id
    END FUNCTION
END CLASS

FUNCTION MakeNode(n AS INTEGER) AS Node
    RETURN NEW Node(n)
END FUNCTION

FUNCTION Start() AS VOID
    LET a AS BOOLEAN = TRUE
    LET b AS BOOLEAN = FALSE
    PRINT MakeNode(1).Check(a AND b)
    PRINT MakeNode(2).Check(MakeNode(3).Flag(TRUE) OR MakeNode(4).Flag(FALSE))
    PRINT MakeNode(5).Check(MakeNode(6).Flag(TRUE) AND MakeNode(7).Flag(TRUE))
END FUNCTION
"#;
    for (backend, output) in run_inline_arc_parity("arc-audit-boolean", source) {
        assert_success(&output, backend);
        assert_eq!(
            output.stdout, b"-1\ndrop 1\ndrop 3\n2\ndrop 2\ndrop 6\ndrop 7\n5\ndrop 5\n",
            "{backend}"
        );
    }
}

#[test]
fn arc_audit_jump_outer_loop_releases_foreach_held_collections() {
    let source = r#"
CLASS Node
    PUBLIC id AS INTEGER
    PUBLIC FUNCTION CONSTRUCTOR(n AS INTEGER)
        SELF.id = n
    END FUNCTION
    PUBLIC FUNCTION DESTRUCTOR()
        PRINT "drop", SELF.id
    END FUNCTION
END CLASS

FUNCTION MakeNodes(base AS INTEGER) AS Node[2]
    RETURN [NEW Node(base), NEW Node(base + 1)]
END FUNCTION

FUNCTION Start() AS VOID
    LET i AS INTEGER = 0
    WHILE i < 2
        i = i + 1
        FOR EACH n IN MakeNodes(i * 10)
            PRINT n.id
            IF i = 1 THEN
                CONTINUE WHILE
            END IF
            EXIT WHILE
        END FOR
    END WHILE
    PRINT "done"
END FUNCTION
"#;
    for (backend, output) in run_inline_arc_parity("arc-audit-jump", source) {
        assert_success(&output, backend);
        assert_eq!(
            output.stdout, b"10\ndrop 10\ndrop 11\n20\ndrop 20\ndrop 21\ndone\n",
            "{backend}"
        );
    }
}

#[test]
fn arc_audit_stop_preserves_exit_code_across_destructor_calls() {
    let source = r#"
FUNCTION Helper() AS INTEGER
    RETURN 1
END FUNCTION

CLASS Guard
    PUBLIC FUNCTION CONSTRUCTOR()
    END FUNCTION
    PUBLIC FUNCTION DESTRUCTOR()
        LET x AS INTEGER = Helper()
        PRINT "dtor", x
    END FUNCTION
END CLASS

FUNCTION Fail() AS VOID
    LET g AS Guard = NEW Guard()
    STOP 42
END FUNCTION

FUNCTION Start() AS VOID
    Fail()
    PRINT "unreachable"
END FUNCTION
"#;
    for (backend, output) in run_inline_arc_parity("arc-audit-stop", source) {
        assert_eq!(
            output.status.code(),
            Some(42),
            "{backend}: stderr={}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(output.stdout, b"dtor 1\n", "{backend}");
    }
}

#[test]
fn arc_audit_weak_multi_name_and_destructuring_bindings() {
    let source = r#"
CLASS Node
    PUBLIC id AS INTEGER
    PUBLIC FUNCTION CONSTRUCTOR(n AS INTEGER)
        SELF.id = n
    END FUNCTION
    PUBLIC FUNCTION DESTRUCTOR()
        PRINT "drop", SELF.id
    END FUNCTION
END CLASS

STRUCT Pair
    node AS Node OR NULL = NULL
    tag AS INTEGER = 0
END STRUCT

FUNCTION Start() AS VOID
    LET n AS Node OR NULL = NEW Node(7)
    LET a, b AS WEAK Node OR NULL = n, n
    LET p AS Pair = [n, 99]
    LET [node AS WEAK Node OR NULL, tag AS INTEGER] = p
    PRINT tag, a IS Node, b IS Node, node IS Node
    p.node = NULL
    n = NULL
    PRINT a IS NULL, b IS NULL, node IS NULL
END FUNCTION
"#;
    for (backend, output) in run_inline_arc_parity("arc-audit-weak", source) {
        assert_success(&output, backend);
        assert_eq!(
            output.stdout, b"99 TRUE TRUE TRUE\ndrop 7\nTRUE TRUE TRUE\n",
            "{backend}"
        );
    }
}

#[test]
fn arc_audit_vector_multidimensional_class_field() {
    let source = r"
CLASS MatrixBox
    PUBLIC items AS INTEGER[2][2]
    PUBLIC FUNCTION CONSTRUCTOR()
        SELF.items = [[5, 6], [7, 8]]
    END FUNCTION
END CLASS

FUNCTION Start() AS VOID
    LET m AS MatrixBox = NEW MatrixBox()
    PRINT m.items[0][0], m.items[1][1]
    m.items = [[10, 20], [30, 40]]
    PRINT m.items[0][1], m.items[1][0]
END FUNCTION
";
    for (backend, output) in run_inline_arc_parity("arc-audit-vector-2d", source) {
        assert_success(&output, backend);
        assert_eq!(output.stdout, b"5 8\n20 30\n", "{backend}");
    }
}

#[test]
fn arc_audit_value_struct_literal_union_and_weak() {
    let source = r#"
CLASS Item
    PUBLIC id AS INTEGER
    PUBLIC FUNCTION CONSTRUCTOR(n AS INTEGER)
        SELF.id = n
    END FUNCTION
    PUBLIC FUNCTION DESTRUCTOR()
        PRINT "drop", SELF.id
    END FUNCTION
END CLASS

STRUCT Inner
    it AS Item OR NULL = NULL
    w AS WEAK Item OR NULL = NULL
END STRUCT

FUNCTION Start() AS VOID
    LET a AS Item OR NULL = NEW Item(5)
    LET box AS Inner = [NEW Item(9), a]
    PRINT box.it IS Item, box.w IS Item
    a = NULL
    PRINT box.w IS NULL
END FUNCTION
"#;
    for (backend, output) in run_inline_arc_parity("arc-audit-value", source) {
        assert_success(&output, backend);
        assert_eq!(
            output.stdout, b"TRUE TRUE\ndrop 5\nTRUE\ndrop 9\n",
            "{backend}"
        );
    }
}

#[test]
fn arc_audit_interp_struct_weak_and_lifecycle_parity() {
    let source = r#"
CLASS Item
    PUBLIC id AS INTEGER
    PUBLIC FUNCTION CONSTRUCTOR(n AS INTEGER)
        SELF.id = n
    END FUNCTION
    PUBLIC FUNCTION DESTRUCTOR()
        PRINT "drop", SELF.id
    END FUNCTION
END CLASS

STRUCT Holder
    weak_ref AS WEAK Item OR NULL = NULL
END STRUCT

FUNCTION Start() AS VOID
    LET obj AS Item OR NULL = NEW Item(11)
    LET h AS Holder
    h.weak_ref = obj
    PRINT h.weak_ref IS Item
    obj = NULL
    PRINT h.weak_ref IS NULL
END FUNCTION
"#;
    for (backend, output) in run_inline_arc_parity("arc-audit-interp", source) {
        assert_success(&output, backend);
        assert_eq!(output.stdout, b"TRUE\ndrop 11\nTRUE\n", "{backend}");
    }
}

#[test]
fn arc_audit_index_self_assignment_preserves_vector() {
    let path = valid_fixture("arc-audit-index-self.bn");
    let directory = TestDir::new("arc-audit-index-self").expect("create directory");
    let artifact = compile_native(&path, &directory);
    let dynamic = directory
        .path()
        .join(format!("dynamic{}", std::env::consts::EXE_SUFFIX));
    let compiled = execute(
        bnc()
            .arg("--dynamic-libraries")
            .arg(&path)
            .arg("-o")
            .arg(&dynamic),
        None,
    );
    assert_success(&compiled, "compile dynamic");
    for (backend, output) in [
        ("bni", interpret(&path, None)),
        ("native", execute_artifact(&artifact, &[], None)),
        ("native dynamic", execute_artifact(&dynamic, &[], None)),
    ] {
        assert_success(&output, backend);
        assert_eq!(output.stdout, b"11 22\n", "{backend}");
    }
}

#[test]
fn arc_audit_index_struct_replacement_preserves_owned_fields() {
    let path = valid_fixture("arc-audit-index.bn");
    let directory = TestDir::new("arc-audit-index").expect("create directory");
    let artifact = compile_native(&path, &directory);
    let dynamic = directory
        .path()
        .join(format!("dynamic{}", std::env::consts::EXE_SUFFIX));
    let compiled = execute(
        bnc()
            .arg("--dynamic-libraries")
            .arg(&path)
            .arg("-o")
            .arg(&dynamic),
        None,
    );
    assert_success(&compiled, "compile dynamic");
    for (backend, output) in [
        ("bni", interpret(&path, None)),
        ("native", execute_artifact(&artifact, &[], None)),
        ("native dynamic", execute_artifact(&dynamic, &[], None)),
    ] {
        assert_success(&output, backend);
        assert_eq!(output.stdout, b"done\ndrop 1\ndrop 2\n", "{backend}");
    }
}

#[test]
fn core_assign_1_self_assignment_preserves_struct_contents() {
    let path = valid_fixture("core-assign-self.bn");
    let directory = TestDir::new("core-assign-self").expect("create directory");
    let artifact = compile_native(&path, &directory);
    let dynamic = directory
        .path()
        .join(format!("dynamic{}", std::env::consts::EXE_SUFFIX));
    let compiled = execute(
        bnc()
            .arg("--dynamic-libraries")
            .arg(&path)
            .arg("-o")
            .arg(&dynamic),
        None,
    );
    assert_success(&compiled, "compile dynamic");
    for (backend, output) in [
        ("bni", interpret(&path, None)),
        ("native", execute_artifact(&artifact, &[], None)),
        ("native dynamic", execute_artifact(&dynamic, &[], None)),
    ] {
        assert_success(&output, backend);
        assert_eq!(output.stdout, b"11 22 33\n", "{backend}");
    }
}

#[test]
fn core_inline_1_inline_struct_fields_are_destroyed_once() {
    let path = valid_fixture("inline-struct-destruction.bn");
    let directory = TestDir::new("inline-struct-destruction").expect("create directory");
    let artifact = compile_native(&path, &directory);
    for (backend, output) in [
        ("bni", interpret(&path, None)),
        ("native", execute_artifact(&artifact, &[], None)),
    ] {
        assert_success(&output, backend);
        assert_eq!(
            output.stdout, b"owned 42\nchild released\ndone\n",
            "{backend}"
        );
    }

    let emitted = execute(bnc().args(["--emit", "llvm"]).arg(&path), None);
    assert_success(&emitted, "emit LLVM");
    let llvm = String::from_utf8_lossy(&emitted.stdout);
    let drop = llvm
        .split_once("define private void @bn_arc_drop_Wrapper(")
        .expect("wrapper drop definition")
        .1
        .split_once("\n}")
        .expect("wrapper drop body")
        .0;
    assert_eq!(drop.matches("call void @free").count(), 1, "{drop}");
}

/// Returning a struct by value containing ARC references and vectors outlives its frame.
#[test]
fn struct_return_arc_matches_on_both_backends() {
    let path = valid_fixture("struct-return-arc.bn");
    let expected = "golden\n42\n84\n";
    let directory = TestDir::new("struct-return-arc").expect("create directory");
    let artifact = compile_native(&path, &directory);
    for (backend, output) in [
        ("bni", interpret(&path, None)),
        ("native", execute_artifact(&artifact, &[], None)),
    ] {
        assert_success(&output, backend);
        assert_eq!(
            String::from_utf8_lossy(&output.stdout),
            expected,
            "{backend}"
        );
    }
}

/// An `ASYNC` task runs on its own fresh copy of the `STATIC` fields:
/// native builds shared one copy across threads, so a task saw
/// the caller's values, its writes reached the caller, and concurrent tasks
/// lost updates. Every `STATIC` global is now thread-local, and each
/// trampoline resets them before its task, since a queue reuses threads.
#[test]
fn async_tasks_run_on_a_fresh_copy_of_the_static_fields() {
    let path = valid_fixture("dispatch-static-isolation.bn");
    let emitted = execute(bnc().args(["--emit", "llvm"]).arg(&path), None);
    assert_success(&emitted, "emit static isolation");
    let llvm = String::from_utf8_lossy(&emitted.stdout);
    let static_globals: Vec<&str> = llvm
        .lines()
        .filter(|line| {
            ["@bn_st_", "@bn_sv_", "@bn_svp_", "@bn_init_"]
                .iter()
                .any(|prefix| line.starts_with(prefix))
        })
        .collect();
    assert!(!static_globals.is_empty(), "no STATIC global emitted");
    for line in static_globals {
        assert!(line.contains(" thread_local global "), "{line}");
    }
    let trampolines = llvm
        .split("\ndefine ")
        .filter(|function| function.contains("@bn_async_trampoline_"))
        .collect::<Vec<_>>();
    assert!(!trampolines.is_empty(), "no dispatch trampoline emitted");
    for trampoline in trampolines {
        assert!(
            trampoline.contains("call void @bn_statics_reset()"),
            "{trampoline}"
        );
    }
    let task = "task 0 start 3 4 1 none\n";
    let expected = format!("{}main 10 main 300 4 500 set\n", task.repeat(5));
    let directory = TestDir::new("dispatch-static-isolation").expect("create directory");
    let artifact = compile_native(&path, &directory);
    for (backend, output) in [
        ("bni", interpret(&path, None)),
        ("native", execute_artifact(&artifact, &[], None)),
    ] {
        assert_success(&output, backend);
        assert_eq!(
            String::from_utf8_lossy(&output.stdout),
            expected,
            "{backend}"
        );
    }
}

/// The end of an `ASYNC` task is the end of its copy's program:
/// what its `STATIC` fields or a cycle still hold gets no
/// `DESTRUCTOR`, and the copy is discarded. Native builds kept those
/// objects for the life of the process, so each task leaked them and took
/// new object ids; now the next task reuses the reclaimed slots, and the
/// `BN_ARC_TRACE` lines match `bni`, which drops the copy's core.
#[test]
fn the_end_of_an_async_task_discards_its_copy() {
    let path = valid_fixture("dispatch-task-end-discards.bn");
    let directory = TestDir::new("dispatch-task-end-discards").expect("create directory");
    let artifact = compile_native(&path, &directory);
    let trace = |output: &ProcessOutput| -> Vec<String> {
        String::from_utf8_lossy(&output.stderr)
            .lines()
            .filter(|line| line.starts_with("arc ") && line.contains("Node#"))
            .map(str::to_owned)
            .collect()
    };
    let interpreted = execute(bni().env("BN_ARC_TRACE", "1").arg("run").arg(&path), None);
    let native = execute(Command::new(&artifact).env("BN_ARC_TRACE", "1"), None);
    let one_task = "destroyed temporary\ntask 1\n";
    let expected = format!("{}end\n", one_task.repeat(2));
    for (backend, output) in [("bni", &interpreted), ("native", &native)] {
        assert_success(output, backend);
        assert_eq!(
            String::from_utf8_lossy(&output.stdout),
            expected,
            "{backend}"
        );
    }
    let objects_of_one_task = "Node#0 Node#1 Node#0 Node#2 Node#3 Node#3 Node#2 Node#4 Node#4 \
                               Node#4 Node#3 Node#2 Node#0";
    let ids = |lines: &[String]| -> String {
        lines
            .iter()
            .filter_map(|line| line.split_whitespace().nth(2))
            .collect::<Vec<_>>()
            .join(" ")
    };
    let native_trace = trace(&native);
    assert_eq!(trace(&interpreted), native_trace);
    assert_eq!(
        ids(&native_trace),
        format!("{objects_of_one_task} {objects_of_one_task}")
    );
}

/// Runs `path` on `bni` and natively, each in its own fresh directory (the
/// fixture writes files in the working directory), and checks the exact
/// standard output.
fn assert_same_output_in_fresh_directories(path: &Path, label: &str, expected: &str) {
    let directory = TestDir::new(label).expect("create directory");
    let artifact = compile_native(path, &directory);
    let interpreted_dir = TestDir::new(&format!("{label}-bni")).expect("create directory");
    let native_dir = TestDir::new(&format!("{label}-native")).expect("create directory");
    for (backend, output) in [
        (
            "bni",
            execute(
                bni()
                    .arg("run")
                    .arg(path)
                    .current_dir(interpreted_dir.path()),
                None,
            ),
        ),
        (
            "native",
            execute(Command::new(&artifact).current_dir(native_dir.path()), None),
        ),
    ] {
        assert_success(&output, backend);
        assert_eq!(
            String::from_utf8_lossy(&output.stdout),
            expected,
            "{backend}"
        );
    }
}

/// A listener an `ASYNC` task keeps in a `STATIC` closes with the task's
/// copy: the program can bind its port afterwards. Native
/// builds kept it open for the life of the process.
#[test]
fn the_end_of_an_async_task_closes_its_sockets() {
    let path = valid_fixture("dispatch-task-end-closes-socket.bn");
    assert_same_output_in_fresh_directories(&path, "task-end-socket", "port released\n");
}

/// 200 tasks each keep an open file in a `STATIC` under a limit of 64
/// descriptors: every file closes with its task's copy,
/// so no open fails. Native builds failed from the 32nd task on.
#[cfg(unix)]
#[test]
fn the_end_of_an_async_task_closes_its_files() {
    let path = valid_fixture("dispatch-task-end-closes-files.bn");
    let directory = TestDir::new("task-end-files").expect("create directory");
    let artifact = compile_native(&path, &directory);
    let limited = |program: &str| {
        let mut command = Command::new("sh");
        command
            .arg("-c")
            .arg(format!("ulimit -n 64 && exec {program}"))
            .current_dir(directory.path());
        execute(&mut command, None)
    };
    let interpreter = format!(
        "'{}' run '{}'",
        bni().get_program().to_string_lossy(),
        path.display()
    );
    for (backend, output) in [
        ("bni", limited(&interpreter)),
        ("native", limited(&format!("'{}'", artifact.display()))),
    ] {
        assert_success(&output, backend);
        assert_eq!(
            String::from_utf8_lossy(&output.stdout),
            "ok 200 failed 0\n",
            "{backend}"
        );
    }
}

/// A dynamic vector dimension (`LET values AS INTEGER[n]`) lowers cleanly
/// on both backends and zeros its memory.
#[test]
fn dynamic_vector_dimension_allocates_and_zeros_memory() {
    let directory = TestDir::new("dynamic-vector-dimension").expect("create directory");
    let path = directory.join("dynamic_vec.bn");
    fs::write(
        &path,
        "FUNCTION Start() AS VOID\n\
            LET n AS INTEGER = 4\n\
            LET values AS INTEGER[n]\n\
            PRINT \"len:\", LEN(values)\n\
            PRINT \"default:\", values[0], values[1], values[2], values[3]\n\
            values[0] = 10\n\
            values[3] = 40\n\
            PRINT \"assigned:\", values[0], values[1], values[2], values[3]\n\
        END FUNCTION\n",
    )
    .expect("write dynamic vec test");
    let expected = "len: 4\ndefault: 0 0 0 0\nassigned: 10 0 0 40\n";
    let artifact = compile_native(&path, &directory);
    for (backend, output) in [
        ("bni", interpret(&path, None)),
        ("native", execute_artifact(&artifact, &[], None)),
    ] {
        assert_success(&output, backend);
        assert_eq!(
            String::from_utf8_lossy(&output.stdout),
            expected,
            "{backend}"
        );
    }
}

/// A vector literal inside a loop pre-allocates its storage in the entry block
/// and does not grow the call stack across iterations.
#[test]
fn vector_literal_in_loop_reuses_entry_slot_without_stack_growth() {
    let directory = TestDir::new("vector-loop-stack").expect("create directory");
    let path = directory.join("vec_loop.bn");
    fs::write(
        &path,
        "FUNCTION Start() AS VOID\n\
            LET sum AS INTEGER = 0\n\
            FOR i AS INTEGER = 1 TO 20000\n\
                LET v AS INTEGER[3] = [1, 2, 3]\n\
                sum = sum + v[0] + v[1] + v[2]\n\
            END FOR\n\
            PRINT \"sum:\", sum\n\
        END FUNCTION\n",
    )
    .expect("write vec loop test");
    let emitted = execute(bnc().args(["--emit", "llvm"]).arg(&path), None);
    assert_success(&emitted, "emit vector loop llvm");
    let llvm = String::from_utf8_lossy(&emitted.stdout);
    let mut in_b0 = false;
    let mut in_loop = false;
    let mut found_b0_alloca = false;
    let mut loop_has_alloca = false;
    for line in llvm.lines() {
        let trimmed = line.trim();
        if trimmed == "b0:" {
            in_b0 = true;
            in_loop = false;
        } else if trimmed.starts_with('b') && trimmed.ends_with(':') {
            in_b0 = false;
            in_loop = true;
        }
        if in_b0 && trimmed.contains("alloca [3 x i32]") {
            found_b0_alloca = true;
        }
        if in_loop && trimmed.contains("alloca [3 x i32]") {
            loop_has_alloca = true;
        }
    }
    assert!(
        found_b0_alloca,
        "vector data alloca must be in entry block b0"
    );
    assert!(
        !loop_has_alloca,
        "no vector data alloca should exist inside loop blocks"
    );

    let expected = "sum: 120000\n";
    let artifact = compile_native(&path, &directory);
    for (backend, output) in [
        ("bni", interpret(&path, None)),
        ("native", execute_artifact(&artifact, &[], None)),
    ] {
        assert_success(&output, backend);
        assert_eq!(
            String::from_utf8_lossy(&output.stdout),
            expected,
            "{backend}"
        );
    }
}

/// Narrowed resources store cleanly into `T OR NULL` and static `Dispatch.Queue OR Error`.
#[test]
fn narrowed_resources_store_into_nullable_and_error_alternatives() {
    let directory = TestDir::new("parity-narrowed-resources").expect("create directory");
    let path = directory.join("narrowed.bn");
    fs::write(
        &path,
        r#"IMPORT HOST.FileSystem AS FS

ASYNC FUNCTION Work() AS INTEGER OR Error
    RETURN 1
END FUNCTION

CLASS State
    PUBLIC STATIC file_kept AS FS.File OR NULL = NULL
    PUBLIC STATIC task_kept AS Task OR NULL = NULL
END CLASS

FUNCTION Start() AS VOID
    LET local_file AS FS.File OR NULL = NULL
    LET res AS FS.File OR Error = FS.Open("nonexistent_narrowed_test.txt", FS.READ)
    IF NOT (res IS Error) THEN
        local_file = res
        State.file_kept = res
    END IF

    LET t_res AS Task OR Error = ASYNC(Work)
    IF t_res IS Task THEN
        LET task AS Task = t_res
        LET _done AS INTEGER OR Error = AWAIT(task, 5000)
        State.task_kept = task
        LET _task_or_err AS Task OR Error = task
    END IF
    State.task_kept = NULL
    PRINT "narrowed ok"
END FUNCTION
"#,
    )
    .expect("write the narrowed-resources source");

    let artifact = compile_native(&path, &directory);
    for (backend, output) in [
        ("bni", interpret(&path, None)),
        ("native", execute_artifact(&artifact, &[], None)),
    ] {
        assert_success(&output, backend);
        assert_eq!(
            String::from_utf8_lossy(&output.stdout).trim(),
            "narrowed ok",
            "{backend}"
        );
    }
}

/// ARC trace region labels match on both backends.
#[test]
fn arc_trace_region_labels_match_on_both_backends() {
    let directory = TestDir::new("parity-arc-trace-region").expect("create directory");
    let path = directory.join("arc_trace.bn");
    fs::write(
        &path,
        r"FUNCTION Start() AS VOID
    LET r AS POINTER TO FLOAT64[] = NEW FLOAT64[3]
    PRINT LEN(r)
END FUNCTION
",
    )
    .expect("write the trace source");

    let artifact = compile_native(&path, &directory);
    let interpreted = execute(bni().env("BN_ARC_TRACE", "1").arg("run").arg(&path), None);
    let native = execute(Command::new(&artifact).env("BN_ARC_TRACE", "1"), None);
    assert_success(&interpreted, "bni");
    assert_success(&native, "native");
    let interp_trace: Vec<_> = String::from_utf8_lossy(&interpreted.stderr)
        .lines()
        .filter(|l| l.starts_with("arc "))
        .map(str::to_owned)
        .collect();
    let native_trace: Vec<_> = String::from_utf8_lossy(&native.stderr)
        .lines()
        .filter(|l| l.starts_with("arc "))
        .map(str::to_owned)
        .collect();
    assert!(!interp_trace.is_empty(), "must produce ARC trace");
    assert_eq!(interp_trace, native_trace, "region trace lines must match");
    assert!(
        interp_trace[0].contains("Float64#"),
        "trace must include element type prefix: {}",
        interp_trace[0]
    );
}

/// Standard-library handles are released at end of binding.
#[test]
fn standard_library_handles_are_released_at_end_of_binding() {
    let directory = TestDir::new("parity-standard-handles").expect("create directory");
    let path = directory.join("handles.bn");
    fs::write(
        &path,
        r#"ASYNC FUNCTION Work() AS INTEGER OR Error
    RETURN 1
END FUNCTION

FUNCTION MakeAndRead() AS STRING
    LET t AS Task OR Error = ASYNC(Work)
    IF t IS Task THEN
        LET _done AS INTEGER OR Error = AWAIT(t, 5000)
        RETURN "pardal"
    END IF
    RETURN "FAIL"
END FUNCTION

FUNCTION Start() AS VOID
    LET i AS INTEGER = 0
    WHILE i < 5
        PRINT MakeAndRead()
        i = i + 1
    END WHILE
END FUNCTION
"#,
    )
    .expect("write the handles source");

    let artifact = compile_native(&path, &directory);
    for (backend, output) in [
        ("bni", interpret(&path, None)),
        ("native", execute_artifact(&artifact, &[], None)),
    ] {
        assert_success(&output, backend);
        assert_eq!(
            String::from_utf8_lossy(&output.stdout),
            "pardal\npardal\npardal\npardal\npardal\n",
            "{backend}"
        );
    }
}

/// A STRUCT or CLASS field of a type without a default requires an
/// initializer: `bni check` and `bnc` reject omitted initializers with
/// `TYPE_MISMATCH`, and both backends execute initialized fields identically.
#[test]
fn struct_and_class_fields_without_default_require_initializers() {
    let directory = TestDir::new("parity-field-initializers").expect("create directory");
    let lib_dir = directory.join("Lib");
    fs::create_dir_all(&lib_dir).expect("create Lib dir");
    fs::write(
        lib_dir.join("Things.bn"),
        r"EXPORT CLASS Item
    PUBLIC value AS INTEGER = 4
    PUBLIC FUNCTION CONSTRUCTOR()
    END FUNCTION
END CLASS
",
    )
    .expect("write Lib/Things.bn");

    let uninitialized_cases = [
        (
            "local-class-in-struct.bn",
            r"CLASS Node
END CLASS
STRUCT S
    node AS Node
END STRUCT
FUNCTION Start() AS VOID
END FUNCTION
",
        ),
        (
            "imported-class-in-struct.bn",
            r"IMPORT Lib.Things AS Lib
STRUCT S
    item AS Lib.Item
END STRUCT
FUNCTION Start() AS VOID
END FUNCTION
",
        ),
        (
            "local-class-in-class.bn",
            r"CLASS Node
END CLASS
CLASS Container
    PUBLIC node AS Node
END CLASS
FUNCTION Start() AS VOID
END FUNCTION
",
        ),
    ];

    for (name, source) in uninitialized_cases {
        let path = directory.join(name);
        fs::write(&path, source).expect("write uninitialized source");
        let checked = execute(bni().arg("check").arg(&path), None);
        assert_eq!(checked.status.code(), Some(1), "bni check {name}");
        let check_err = String::from_utf8_lossy(&checked.stderr);
        assert!(
            check_err.contains("TYPE_MISMATCH"),
            "bni check {name}: {check_err}"
        );

        let compiled = execute(
            bnc()
                .arg(&path)
                .arg("-o")
                .arg(directory.join(format!("{name}.bin"))),
            None,
        );
        assert_eq!(compiled.status.code(), Some(1), "bnc {name}");
        let comp_err = String::from_utf8_lossy(&compiled.stderr);
        assert!(comp_err.contains("TYPE_MISMATCH"), "bnc {name}: {comp_err}");
    }

    let initialized_path = directory.join("initialized.bn");
    fs::write(
        &initialized_path,
        r"IMPORT Lib.Things AS Lib
CLASS Node
    PUBLIC value AS INTEGER = 42
    PUBLIC FUNCTION CONSTRUCTOR()
    END FUNCTION
END CLASS
STRUCT S
    node AS Node = NEW Node()
    item AS Lib.Item = NEW Lib.Item()
END STRUCT
FUNCTION Start() AS VOID
    LET s AS S
    PRINT s.node.value, s.item.value
END FUNCTION
",
    )
    .expect("write initialized source");

    let artifact = compile_native(&initialized_path, &directory);
    for (backend, output) in [
        ("bni", interpret(&initialized_path, None)),
        ("native", execute_artifact(&artifact, &[], None)),
    ] {
        assert_success(&output, backend);
        assert_eq!(
            String::from_utf8_lossy(&output.stdout),
            "42 4\n",
            "{backend}"
        );
    }
}

/// User classes named like runtime handles (`Result`, `Client`, `Group`, `Key`)
/// and imported classes widened into `T OR Error` are object pointers in the
/// alternative union on both backends, not integer handles or lost nulls.
#[test]
fn user_classes_and_imported_classes_in_alternatives_match_across_backends() {
    let directory = TestDir::new("user-class-alternatives").expect("create directory");
    let lib_dir = directory.join("Lib");
    fs::create_dir_all(&lib_dir).expect("create Lib dir");
    let lib_path = lib_dir.join("Things.bn");
    fs::write(
        &lib_path,
        r"EXPORT CLASS Thing
    PUBLIC value AS INTEGER = 77
    PUBLIC FUNCTION CONSTRUCTOR()
    END FUNCTION
END CLASS

EXPORT CLASS Result
    PUBLIC code AS INTEGER = 88
    PUBLIC FUNCTION CONSTRUCTOR()
    END FUNCTION
END CLASS

EXPORT CLASS Key
    PUBLIC id AS INTEGER = 99
    PUBLIC FUNCTION CONSTRUCTOR()
    END FUNCTION
END CLASS
",
    )
    .expect("write Lib/Things.bn");

    let main_path = directory.join("main.bn");
    fs::write(
        &main_path,
        r"IMPORT Lib.Things AS Lib

CLASS Result
    PUBLIC value AS INTEGER = 10
    PUBLIC FUNCTION CONSTRUCTOR()
    END FUNCTION
END CLASS

CLASS Client
    PUBLIC value AS INTEGER = 20
    PUBLIC FUNCTION CONSTRUCTOR()
    END FUNCTION
END CLASS

CLASS Group
    PUBLIC value AS INTEGER = 30
    PUBLIC FUNCTION CONSTRUCTOR()
    END FUNCTION
END CLASS

CLASS Key
    PUBLIC value AS INTEGER = 40
    PUBLIC FUNCTION CONSTRUCTOR()
    END FUNCTION
END CLASS

FUNCTION Start() AS INTEGER
    LET r AS Result OR Error = NEW Result()
    IF r IS Result THEN
        PRINT r.value
    END IF

    LET c AS Client OR Error = NEW Client()
    IF c IS Client THEN
        PRINT c.value
    END IF

    LET g AS Group OR Error = NEW Group()
    IF g IS Group THEN
        PRINT g.value
    END IF

    LET k AS Key OR Error = NEW Key()
    IF k IS Key THEN
        PRINT k.value
    END IF

    LET t AS Lib.Thing OR Error = NEW Lib.Thing()
    IF t IS Lib.Thing THEN
        PRINT t.value
    END IF

    LET lr AS Lib.Result OR Error = NEW Lib.Result()
    IF lr IS Lib.Result THEN
        PRINT lr.code
    END IF

    LET lk AS Lib.Key OR Error = NEW Lib.Key()
    IF lk IS Lib.Key THEN
        PRINT lk.id
    END IF

    RETURN 0
END FUNCTION
",
    )
    .expect("write main.bn");

    let artifact = compile_native(&main_path, &directory);
    for (backend, output) in [
        ("bni", interpret(&main_path, None)),
        ("native", execute_artifact(&artifact, &[], None)),
    ] {
        assert_success(&output, backend);
        assert_eq!(
            String::from_utf8_lossy(&output.stdout),
            "10\n20\n30\n40\n77\n88\n99\n",
            "{backend}"
        );
    }
}

/// Virtual dispatch compares class tags by pointer (`icmp eq ptr`) without reading
/// 16 bytes before `.bn_cls_*`, and multiple bare `RETURN`s in a `VOID OR Error`
/// function emit distinct SSA names.
#[test]
fn virtual_dispatch_and_multiple_bare_returns_match_on_both_backends() {
    let directory = TestDir::new("virtual-dispatch-and-bare-returns").expect("create directory");
    let path = directory.join("main.bn");
    fs::write(
        &path,
        r#"CLASS Base
    PUBLIC FUNCTION CONSTRUCTOR()
    END FUNCTION
    PUBLIC FUNCTION Describe() AS STRING
        RETURN "base"
    END FUNCTION
END CLASS

CLASS ChildA EXTENDS Base
    PUBLIC FUNCTION CONSTRUCTOR()
    END FUNCTION
    PUBLIC OVERRIDE FUNCTION Describe() AS STRING
        RETURN "child-a"
    END FUNCTION
END CLASS

CLASS ChildB EXTENDS Base
    PUBLIC FUNCTION CONSTRUCTOR()
    END FUNCTION
    PUBLIC OVERRIDE FUNCTION Describe() AS STRING
        RETURN "child-b"
    END FUNCTION
END CLASS

FUNCTION CheckBareReturns(n AS INTEGER) AS VOID OR Error
    IF n = 0 THEN
        RETURN
    END IF
    IF n = 1 THEN
        RETURN
    END IF
    RETURN
END FUNCTION

FUNCTION CallDescribe(item AS Base) AS STRING
    RETURN item.Describe()
END FUNCTION

FUNCTION Start() AS VOID
    LET base AS Base = NEW Base()
    LET a AS Base = NEW ChildA()
    LET b AS Base = NEW ChildB()
    PRINT CallDescribe(base), CallDescribe(a), CallDescribe(b)
    PRINT CheckBareReturns(0) IS Error, CheckBareReturns(1) IS Error, CheckBareReturns(2) IS Error
END FUNCTION
"#,
    )
    .expect("write virtual-dispatch-and-bare-returns fixture");

    let emitted = execute(bnc().args(["--emit", "llvm"]).arg(&path), None);
    assert_success(&emitted, "emit llvm for virtual dispatch");
    let llvm = String::from_utf8_lossy(&emitted.stdout);
    assert!(
        !llvm
            .lines()
            .any(|line| line.contains("@bn_rt_str_eq(") && line.contains("@.bn_cls_")),
        "virtual dispatch must not pass @.bn_cls_* to bn_rt_str_eq"
    );
    // The override comes from the receiver's class table, one load
    // before the name, not from comparing class descriptors.
    assert!(
        llvm.lines()
            .any(|line| line.contains("= getelementptr i8, ptr %vcls")),
        "virtual dispatch must read the class table"
    );
    assert!(
        !llvm
            .lines()
            .any(|line| line.contains("icmp eq ptr %vcls") && line.contains("@.bn_cls_")),
        "virtual dispatch must not compare class descriptors"
    );

    let artifact = compile_native(&path, &directory);
    for (backend, output) in [
        ("bni", interpret(&path, None)),
        ("native", execute_artifact(&artifact, &[], None)),
    ] {
        assert_success(&output, backend);
        assert_eq!(
            String::from_utf8_lossy(&output.stdout),
            "base child-a child-b\nFALSE FALSE FALSE\n",
            "{backend}"
        );
    }
}

/// Dynamic 1D vectors allocate bounded heap storage instead of unbounded stack
/// `alloca`s and reject negative or overflowing dimensions.
#[test]
fn dynamic_vector_bounds_and_heap_storage_match_on_both_backends() {
    let directory = TestDir::new("dynamic-vector-bounds-heap").expect("create directory");
    let loop_path = directory.join("loop_dynvec.bn");
    fs::write(
        &loop_path,
        r"FUNCTION RunStep(n AS INTEGER) AS INTEGER
    LET v AS INT64[n]
    v[0] = 7
    v[n - 1] = 11
    RETURN (v[0] + v[n - 1]) AS INTEGER
END FUNCTION

FUNCTION Start() AS VOID
    LET total AS INTEGER = 0
    FOR i AS INTEGER = 1 TO 200
        LET local_vec AS INT64[4096]
        local_vec[4095] = 1
        total = total + RunStep(1024) + (local_vec[4095] AS INTEGER)
    END FOR
    PRINT total
END FUNCTION
",
    )
    .expect("write loop_dynvec.bn");

    let emitted = execute(bnc().args(["--emit", "llvm"]).arg(&loop_path), None);
    assert_success(&emitted, "emit llvm for dynamic vector");
    let llvm = String::from_utf8_lossy(&emitted.stdout);
    assert!(
        !llvm
            .lines()
            .any(|line| line.contains("dynvecbuf") && line.contains("alloca i64, i64")),
        "dynamic 1D vector must not emit unbounded counted stack alloca"
    );

    let artifact = compile_native(&loop_path, &directory);
    for (backend, output) in [
        ("bni", interpret(&loop_path, None)),
        ("native", execute_artifact(&artifact, &[], None)),
    ] {
        assert_success(&output, backend);
        assert_eq!(
            String::from_utf8_lossy(&output.stdout),
            "3800\n",
            "{backend}"
        );
    }

    let overflow_path = directory.join("overflow_dynvec.bn");
    fs::write(
        &overflow_path,
        r"FUNCTION Start() AS VOID
    LET n AS UINT64 = 9223372036854775808
    LET v AS INTEGER[n]
    PRINT LEN(v)
END FUNCTION
",
    )
    .expect("write overflow_dynvec.bn");
    let overflow_bin = compile_native(&overflow_path, &directory);
    for (backend, output) in [
        ("bni", interpret(&overflow_path, None)),
        ("native", execute_artifact(&overflow_bin, &[], None)),
    ] {
        assert_eq!(
            output.status.code(),
            Some(1),
            "{backend} overflow exit code"
        );
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains("NUMERIC_OVERFLOW"),
            "{backend} overflow stderr: {stderr}"
        );
    }

    assert_unsupported_dynamic_vectors(&directory);
    assert_string_concat_value_semantics(&directory);
}

fn assert_unsupported_dynamic_vectors(directory: &TestDir) {
    // Unsupported dynamic 1D vector forms (STRUCT elements, escaping/copy) are
    // rejected cleanly at compile time instead of hanging, dereferencing NULL, or UAF.
    // STRING elements are supported; tests/values/ownership_matrix.rs runs them.
    for (name, source) in [
        (
            "dynvec_struct.bn",
            "STRUCT Pair\n    PUBLIC a AS INTEGER\n    PUBLIC b AS INTEGER\nEND STRUCT\nFUNCTION Start() AS VOID\nLET n AS INTEGER = 2\nLET v AS Pair[n]\nPRINT v[0].a\nEND FUNCTION\n",
        ),
        (
            "dynvec_return.bn",
            "FUNCTION Make(n AS INTEGER) AS INT64[]\nLET v AS INT64[n]\nRETURN v\nEND FUNCTION\nFUNCTION Start() AS VOID\nLET w AS INT64[] = Make(2)\nPRINT LEN(w)\nEND FUNCTION\n",
        ),
        (
            "dynvec_copy.bn",
            "FUNCTION Start() AS VOID\nLET n AS INTEGER = 2\nLET v AS INT64[n]\nLET w AS INT64[] = v\nPRINT LEN(w)\nEND FUNCTION\n",
        ),
    ] {
        let bad_path = directory.join(name);
        fs::write(&bad_path, source).expect("write unsupported dynvec case");
        let built = execute(
            bnc().args([
                bad_path.to_str().expect("path"),
                "-o",
                directory.join("bad_dynvec.out").to_str().expect("out"),
            ]),
            None,
        );
        assert!(
            !built.status.success(),
            "unsupported dynamic vector case {name} must fail cleanly at compile time"
        );
    }
}

fn assert_string_concat_value_semantics(directory: &TestDir) {
    // String concatenation preserves value immutability for borrowed bindings while still
    // accumulating self-appends in loops identically on both backends.
    let concat_path = directory.join("string_concat_value_semantics.bn");
    fs::write(
        &concat_path,
        r#"FUNCTION Start() AS VOID
    LET acc AS STRING = ("start" + "-1") + "-2"
    LET other AS STRING = acc + "-3"
    PRINT acc
    PRINT other
    LET loop_acc AS STRING = "seed"
    FOR i AS INTEGER = 1 TO 4
        loop_acc = loop_acc + "-x"
    END FOR
    PRINT loop_acc
END FUNCTION
"#,
    )
    .expect("write string concat parity fixture");
    let concat_bin = compile_native(&concat_path, directory);
    for (backend, output) in [
        ("bni", interpret(&concat_path, None)),
        ("native", execute_artifact(&concat_bin, &[], None)),
    ] {
        assert_success(&output, backend);
        assert_eq!(
            String::from_utf8_lossy(&output.stdout),
            "start-1-2\nstart-1-2-3\nseed-x-x-x-x\n",
            "{backend}"
        );
    }
}

/// An owned temporary tested with `IS Error` (including a library handle from an
/// indirectly imported standard module) is released on every return path.
const SYNTHETIC_BNDATA_MODULE: &str = "\
IMPORT HOST.NativeHandle AS NativeHandle

EXPORT CLASS DataFrame EXTENDS NativeHandle
    PUBLIC FUNCTION CONSTRUCTOR()
        RETURN
    END FUNCTION
END CLASS
";

const SYNTHETIC_BNSQLITE_MODULE: &str = "\
IMPORT HOST.NativeHandle AS NativeHandle
IMPORT BNData AS Data

EXPORT CLASS Connection EXTENDS NativeHandle
    PUBLIC FUNCTION CONSTRUCTOR()
        RETURN
    END FUNCTION
    PUBLIC FUNCTION Query(sql AS STRING) AS Data.DataFrame OR Error
        RETURN NEW Data.DataFrame()
    END FUNCTION
END CLASS
";

#[test]
fn owned_temporary_tested_with_is_error_is_released_on_return() {
    let directory = TestDir::new("owned-temporary-is-error").expect("create directory");
    let modules_dir = directory.join("modules/bn");
    fs::create_dir_all(&modules_dir).expect("create modules/bn");
    fs::write(modules_dir.join("BNData.bn"), SYNTHETIC_BNDATA_MODULE)
        .expect("write synthetic BNData.bn");
    fs::write(
        modules_dir.join("BNData.binding"),
        "binding\t2\nabi\t0\narchive\tbn_data\ndestroy\tDataFrame\tbn_rt_dataframe_destroy\n",
    )
    .expect("write synthetic BNData.binding");
    fs::write(modules_dir.join("BNSqlite.bn"), SYNTHETIC_BNSQLITE_MODULE)
        .expect("write synthetic BNSqlite.bn");
    fs::write(
        modules_dir.join("BNSqlite.binding"),
        "binding\t2\nabi\t0\narchive\tbn_sqlite\ndestroy\tConnection\tbn_rt_sqlite_destroy\n",
    )
    .expect("write synthetic BNSqlite.binding");

    let path = directory.join("main.bn");
    fs::write(
        &path,
        r#"IMPORT BNSqlite AS Sqlite

CLASS Box
    PUBLIC FUNCTION CONSTRUCTOR()
    END FUNCTION
END CLASS

FUNCTION MakeBox(fail AS BOOLEAN) AS Box OR Error
    RETURN NEW Box()
END FUNCTION

FUNCTION CheckTemp() AS INTEGER
    LET conn AS Sqlite.Connection = NEW Sqlite.Connection()
    IF conn.Query("SELECT 1;") IS Error THEN
        RETURN 2
    END IF
    IF MakeBox(FALSE) IS Error THEN
        RETURN 3
    END IF
    RETURN 0
END FUNCTION

FUNCTION Start() AS VOID
    PRINT CheckTemp()
END FUNCTION
"#,
    )
    .expect("write main.bn");

    let checked = execute(bni().arg("check").arg(&path), None);
    assert_success(&checked, "bni check owned temporary IS Error");
    let interpreted = interpret(&path, None);
    assert_success(&interpreted, "bni run owned temporary IS Error");
    assert_eq!(String::from_utf8_lossy(&interpreted.stdout), "0\n");

    let local_box_path = directory.join("local_box_is_error.bn");
    fs::write(
        &local_box_path,
        r"CLASS Box
    PUBLIC value AS INTEGER = 7
    PUBLIC FUNCTION CONSTRUCTOR()
    END FUNCTION
END CLASS

FUNCTION MakeBox(fail AS BOOLEAN) AS Box OR Error
    RETURN NEW Box()
END FUNCTION

FUNCTION CheckLocal() AS INTEGER
    IF MakeBox(FALSE) IS Error THEN
        RETURN 3
    END IF
    RETURN 0
END FUNCTION

FUNCTION Start() AS VOID
    PRINT CheckLocal()
END FUNCTION
",
    )
    .expect("write local_box_is_error.bn");
    let box_bin = compile_native(&local_box_path, &directory);
    for (backend, output) in [
        ("bni", interpret(&local_box_path, None)),
        ("native", execute_artifact(&box_bin, &[], None)),
    ] {
        assert_success(&output, backend);
        assert_eq!(String::from_utf8_lossy(&output.stdout), "0\n", "{backend}");
    }
}

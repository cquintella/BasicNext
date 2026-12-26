// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Exact tests for the emitted codes a program reaches at run time: each case
//! is the smallest program that triggers its code and asserts the full report
//! header (`error[CODE]: message`) and its `line:column`. A code the native
//! backend also reaches is asserted on `bnc` too; where `bnc` refuses the
//! program earlier (`TARGET_UNSUPPORTED_ENTRYPOINT`) only `bni` is checked.

use super::support::bni;
use super::support::{ProcessOutput, TestDir, compile_native, run};
use std::fs;
use std::path::Path;
use std::time::Duration;

const TIMEOUT: Duration = Duration::from_secs(30);

/// What a report must say: severity word, code, message, and primary span.
struct Expected {
    severity: &'static str,
    code: &'static str,
    message: &'static str,
    line: usize,
    column: usize,
}

/// Asserts that `stderr` holds the exact header line of `expected` and that
/// the location line that follows it ends with `:line:column`.
fn assert_report(stderr: &str, expected: &Expected, backend: &str) {
    let header = format!(
        "{}[{}]: {}",
        expected.severity, expected.code, expected.message
    );
    let mut lines = stderr.lines();
    let found = lines.by_ref().any(|line| line == header);
    assert!(
        found,
        "{backend}: expected header `{header}` in stderr:\n{stderr}"
    );
    let location = lines.next().expect("location line after the header");
    let suffix = format!(":{}:{}", expected.line, expected.column);
    assert!(
        location.trim_start().starts_with("--> ") && location.ends_with(&suffix),
        "{backend}: expected location ending `{suffix}`, got `{location}`"
    );
}

fn write_source(directory: &TestDir, source: &str) -> std::path::PathBuf {
    let path = directory.join("case.bn");
    fs::write(&path, source).expect("write source");
    path
}

fn interpreted(path: &Path, input: Option<&[u8]>) -> ProcessOutput {
    run(bni().arg("run").arg(path), input, TIMEOUT).expect("run bni")
}

fn compiled(directory: &TestDir, path: &Path) -> ProcessOutput {
    compiled_with_input(directory, path, None)
}

fn compiled_with_input(directory: &TestDir, path: &Path, input: Option<&[u8]>) -> ProcessOutput {
    let artifact = compile_native(path, directory);
    run(&mut std::process::Command::new(artifact), input, TIMEOUT).expect("run compiled program")
}

/// Runs `source` on `bni` and, when `native` is set, on `bnc`; both must stop
/// with `expected` and an unsuccessful status.
fn assert_stops(prefix: &str, source: &str, expected: &Expected, native: bool) {
    let directory = TestDir::new(prefix).expect("create directory");
    let path = write_source(&directory, source);
    let mut outcomes = vec![("bni", interpreted(&path, None))];
    if native {
        outcomes.push(("bnc", compiled(&directory, &path)));
    }
    for (backend, mut output) in outcomes {
        output.accept_expected_status();
        assert!(!output.status.success(), "{backend}: should stop");
        assert_report(&String::from_utf8_lossy(&output.stderr), expected, backend);
    }
}

#[test]
fn start_not_found() {
    assert_stops(
        "diag-start-not-found",
        "FUNCTION Other() AS VOID\nEND FUNCTION\n",
        &Expected {
            severity: "error",
            code: "START_NOT_FOUND",
            message: "FUNCTION Start not found: executable module requires FUNCTION Start",
            line: 1,
            column: 1,
        },
        false,
    );
}

#[test]
fn invalid_start() {
    assert_stops(
        "diag-invalid-start",
        "FUNCTION Start() AS STRING\n    RETURN \"x\"\nEND FUNCTION\n",
        &Expected {
            severity: "error",
            code: "INVALID_START",
            message: "Invalid FUNCTION Start: FUNCTION Start must return VOID, INTEGER or VOID OR Error",
            line: 1,
            column: 1,
        },
        false,
    );
}

#[test]
fn input_error() {
    let directory = TestDir::new("diag-input-error").expect("create directory");
    let path = write_source(
        &directory,
        "FUNCTION Start() AS VOID\n    LET s AS STRING OR EOF = \"\"\n    INPUT \"n\", s\n    PRINT s\nEND FUNCTION\n",
    );
    // Not valid UTF-8: the line read fails on both backends; neither takes
    // it for the end of input.
    let input: &[u8] = &[0xFF, 0xFE, b'\n'];
    let outcomes = [
        ("bni", interpreted(&path, Some(input))),
        ("bnc", compiled_with_input(&directory, &path, Some(input))),
    ];
    for (backend, mut output) in outcomes {
        output.accept_expected_status();
        assert!(!output.status.success(), "{backend}: should stop");
        assert_report(
            &String::from_utf8_lossy(&output.stderr),
            &Expected {
                severity: "error",
                code: "INPUT_ERROR",
                message: "Cannot read input: cannot read input: stream did not contain valid UTF-8",
                line: 3,
                column: 5,
            },
            backend,
        );
    }
}

#[test]
fn invalid_shift_count() {
    assert_stops(
        "diag-shift-count",
        "FUNCTION Start() AS INTEGER\n    LET n AS INTEGER = 40\n    PRINT 1 SHL n\n    RETURN 0\nEND FUNCTION\n",
        &Expected {
            severity: "error",
            code: "INVALID_SHIFT_COUNT",
            message: "Invalid shift count: shift count must be in 0..32",
            line: 3,
            column: 11,
        },
        true,
    );
}

#[test]
fn invalid_numeric_conversion() {
    assert_stops(
        "diag-numeric-conversion",
        "FUNCTION Start() AS INTEGER\n    LET zero AS FLOAT = 0.0\n    LET value AS FLOAT = zero / zero\n    PRINT value AS INTEGER\n    RETURN 0\nEND FUNCTION\n",
        &Expected {
            severity: "error",
            code: "INVALID_NUMERIC_CONVERSION",
            message: "Invalid numeric conversion: NAN and infinity cannot convert to an integer",
            line: 4,
            column: 11,
        },
        true,
    );
}

#[test]
fn allocation_size_invalid() {
    assert_stops(
        "diag-allocation-invalid",
        "FUNCTION Start() AS VOID\n    LET n AS INT64 = -1\n    LET region AS POINTER TO INT64[] = NEW INT64[n]\n    region[0] = 1\nEND FUNCTION\n",
        &Expected {
            severity: "error",
            code: "ALLOCATION_SIZE_INVALID",
            message: "Invalid allocation length: numeric NEW length cannot be negative",
            line: 3,
            column: 40,
        },
        true,
    );
}

#[test]
fn allocation_count_above_integer_is_too_large() {
    assert_stops(
        "diag-allocation-integer",
        "FUNCTION Start() AS VOID\n    LET n AS INT64 = 2147483648\n    LET region AS POINTER TO BYTE[] = NEW BYTE[n]\n    region[0] = 1\nEND FUNCTION\n",
        &Expected {
            severity: "error",
            code: "ALLOCATION_TOO_LARGE",
            message: "Allocation too large: the region length does not fit INTEGER, the type of its LEN",
            line: 3,
            column: 39,
        },
        true,
    );
}

/// The rule is the count, not its byte size: a count so large that its byte
/// size overflows the address range is still a count above `INTEGER`.
#[test]
fn allocation_count_far_above_integer_is_too_large() {
    assert_stops(
        "diag-allocation-far-above-integer",
        "FUNCTION Start() AS VOID\n    LET n AS INT64 = 9223372036854775807\n    LET region AS POINTER TO INT64[] = NEW INT64[n]\n    region[0] = 1\nEND FUNCTION\n",
        &Expected {
            severity: "error",
            code: "ALLOCATION_TOO_LARGE",
            message: "Allocation too large: the region length does not fit INTEGER, the type of its LEN",
            line: 3,
            column: 40,
        },
        true,
    );
}

#[test]
fn vector_dimension_above_integer_is_numeric_overflow() {
    assert_stops(
        "diag-vector-dimension",
        "FUNCTION Start() AS VOID\n    LET n AS INT64 = 2147483648\n    LET v AS INTEGER[n]\n    PRINT v[0]\nEND FUNCTION\n",
        &Expected {
            severity: "error",
            code: "NUMERIC_OVERFLOW",
            message: "Numeric overflow: Numeric overflow while converting a value to INTEGER.",
            line: 3,
            column: 5,
        },
        true,
    );
}

/// `bnc` does not lower a local vector of several declaration-time
/// dimensions (`TARGET_UNSUPPORTED_TYPE`), so only `bni` reaches the length.
#[test]
fn vector_length_above_integer_is_numeric_overflow() {
    assert_stops(
        "diag-vector-length",
        "FUNCTION Start() AS VOID\n    LET n AS INTEGER = 65536\n    LET v AS BYTE[n][n]\n    PRINT LEN(v)\nEND FUNCTION\n",
        &Expected {
            severity: "error",
            code: "NUMERIC_OVERFLOW",
            message: "Numeric overflow: Numeric overflow while converting a value to INTEGER.",
            line: 3,
            column: 5,
        },
        false,
    );
}

/// `VECTOR_LENGTH_MISMATCH` also ends a library member that takes two vectors,
/// which explains itself apart: an assignment keeps its own cause and help.
/// `bnc` refuses the assignment to a local vector of run-time length.
#[test]
fn a_vector_assignment_explains_the_declared_length() {
    let directory = TestDir::new("diag-vector-assignment").expect("create directory");
    let path = write_source(
        &directory,
        "FUNCTION Start() AS VOID\n    LET n AS INTEGER = 3\n    LET v AS INTEGER[n]\n    v = [1, 2]\nEND FUNCTION\n",
    );
    let output = interpreted(&path, None);
    let text = String::from_utf8_lossy(&output.stderr);
    for line in [
        "error[VECTOR_LENGTH_MISMATCH]: Vector length mismatch: assigned vector length differs from the declared length",
        "= cause: the assigned vector's length differs from the declared length",
        "= help: assign a vector of the declared length",
    ] {
        assert!(text.contains(line), "{line}\n{text}");
    }
}

#[test]
fn start_error() {
    let directory = TestDir::new("diag-start-error").expect("create directory");
    let path = write_source(
        &directory,
        "IMPORT HOST.Net AS Net\nFUNCTION Start() AS VOID OR Error\n    LET a AS Net.Address OR Error = Net.Address.Parse(\"not-an-address\")\n    IF a IS Error THEN\n        RETURN a\n    END IF\nEND FUNCTION\n",
    );
    for (backend, mut output) in [
        ("bni", interpreted(&path, None)),
        ("bnc", compiled(&directory, &path)),
    ] {
        output.accept_expected_status();
        assert_eq!(output.status.code(), Some(1), "{backend}");
        assert!(output.stdout.is_empty(), "{backend}");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_report(
            &stderr,
            &Expected {
                severity: "error",
                code: "START_ERROR",
                message: "Start returned an Error: Error 1 in HOST.Net.Address.Parse: cannot parse \"not-an-address\" as an IP address (cause: an address is IPv4 (four decimal octets, 192.0.2.1) or IPv6 (hexadecimal groups, 2001:db8::1), without a port or a name)",
                line: 2,
                column: 1,
            },
            backend,
        );
        assert!(
            stderr.contains("handle the Error before returning from Start"),
            "{stderr}"
        );
    }
}

#[test]
fn eval_start_promoted() {
    let output = run(
        bni().args(["eval", "FUNCTION Start() AS VOID\nEND FUNCTION"]),
        None,
        TIMEOUT,
    )
    .expect("run bni eval");
    assert!(
        output.status.success(),
        "a warning does not stop eval: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    let header = "warning[EVAL_START_PROMOTED]: Eval input promoted to a program: top-level FUNCTION Start was detected; evaluating as a complete program";
    assert!(stderr.lines().any(|line| line == header), "{stderr}");
    assert!(stderr.contains(" --> <eval>:1:1"), "{stderr}");
}

// Runtime trap texts (`bn_diag::trap_texts`): the program that reaches each
// one, with the code and the complete text, on `bni` and `bnc` alike.

#[test]
fn trap_exponent_too_large() {
    assert_stops(
        "trap-exponent-large",
        "FUNCTION Start() AS INTEGER\n    LET e AS INT64 = 5000000000\n    PRINT 2 ** e\n    RETURN 0\nEND FUNCTION\n",
        &Expected {
            severity: "error",
            code: "INVALID_EXPONENT",
            message: "Invalid integer exponent: integer exponent is too large",
            line: 3,
            column: 11,
        },
        true,
    );
}

#[test]
fn trap_exponent_negative() {
    assert_stops(
        "trap-exponent-negative",
        "FUNCTION Start() AS INTEGER\n    LET e AS INTEGER = -1\n    PRINT 2 ** e\n    RETURN 0\nEND FUNCTION\n",
        &Expected {
            severity: "error",
            code: "INVALID_EXPONENT",
            message: "Invalid integer exponent: integer exponent cannot be negative",
            line: 3,
            column: 11,
        },
        true,
    );
}

/// `10 ** 40` passes `i128` before the destination type is checked.
#[test]
fn trap_performing_integer_operation() {
    assert_stops(
        "trap-integer-operation",
        "FUNCTION Start() AS INTEGER\n    LET b AS INT64 = 10\n    LET e AS INTEGER = 40\n    PRINT b ** e\n    RETURN 0\nEND FUNCTION\n",
        &Expected {
            severity: "error",
            code: "NUMERIC_OVERFLOW",
            message: "Numeric overflow: Numeric overflow while performing an integer operation.",
            line: 4,
            column: 11,
        },
        true,
    );
}

#[test]
fn trap_null_pointer_index() {
    assert_stops(
        "trap-null-pointer",
        "FUNCTION Start() AS INTEGER\n    LET value AS POINTER TO INTEGER OR NULL = NULL\n    value[0] = 1\n    RETURN 0\nEND FUNCTION\n",
        &Expected {
            severity: "error",
            code: "NULL_POINTER_ACCESS",
            message: "NULL pointer access: cannot index a NULL pointer",
            line: 3,
            column: 5,
        },
        true,
    );
}

#[test]
fn trap_binding_already_released() {
    assert_stops(
        "trap-double-release",
        "FUNCTION Start() AS INTEGER\n    LET region AS POINTER TO INTEGER[] = NEW INTEGER[2]\n    RELEASE region\n    RELEASE region\n    RETURN 0\nEND FUNCTION\n",
        &Expected {
            severity: "error",
            code: "DOUBLE_RELEASE",
            message: "Value was released more than once: binding was already released",
            line: 4,
            column: 13,
        },
        true,
    );
}

// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

use crate::support;

const POINTER_VECTOR_OR_ERROR_PROGRAM: &str = r#"INTERFACE Allocator
    FUNCTION Make(n AS INTEGER) AS POINTER TO FLOAT[] OR Error
END INTERFACE

CLASS FloatPool IMPLEMENTS Allocator
    PUBLIC held AS POINTER TO FLOAT[] OR Error = NEW Error("INIT", 1, "init", "empty", "initial")

    PUBLIC FUNCTION CONSTRUCTOR()
    END FUNCTION

    PUBLIC FUNCTION Make(n AS INTEGER) AS POINTER TO FLOAT[] OR Error
        IF n <= 0 THEN
            RETURN NEW Error("BAD_SIZE", 42, "Make", "size must be positive", "non-positive")
        END IF
        LET buf AS POINTER TO FLOAT[] = NEW FLOAT[n]
        FOR i AS INTEGER = 0 TO n - 1
            buf[i] = ((i + 1) AS FLOAT) * 1.5
        END FOR
        RETURN buf
    END FUNCTION
END CLASS

FUNCTION MakeFloats(n AS INTEGER) AS POINTER TO FLOAT[] OR Error
    IF n <= 0 THEN
        RETURN NEW Error("BAD_SIZE", 7, "MakeFloats", "invalid length", "non-positive")
    END IF
    LET buf AS POINTER TO FLOAT[] = NEW FLOAT[n]
    FOR i AS INTEGER = 0 TO n - 1
        buf[i] = ((i + 1) AS FLOAT) * 2.0
    END FOR
    RETURN buf
END FUNCTION

FUNCTION MakeInts(n AS INTEGER) AS POINTER TO INTEGER[] OR Error
    IF n <= 0 THEN
        RETURN NEW Error("BAD_INTS", 9, "MakeInts", "invalid length", "non-positive")
    END IF
    LET nums AS POINTER TO INTEGER[] = NEW INTEGER[n]
    FOR i AS INTEGER = 0 TO n - 1
        nums[i] = (i + 1) * 10
    END FOR
    RETURN nums
END FUNCTION

FUNCTION PassPointerResult(value AS POINTER TO FLOAT[] OR Error) AS POINTER TO FLOAT[] OR Error
    RETURN value
END FUNCTION

FUNCTION Describe(value AS POINTER TO FLOAT[] OR Error) AS STRING
    IF value IS Error THEN
        RETURN "err:" + STR(value.Code)
    END IF
    RETURN "ok:" + STR(LEN(value)) + ":" + STR(value[0])
END FUNCTION

FUNCTION Start() AS VOID
    LET ok AS POINTER TO FLOAT[] OR Error = MakeFloats(3)
    PRINT ok IS Error, ok IS POINTER TO FLOAT[], ok IS POINTER TO FLOAT[3], ok IS POINTER TO FLOAT[2]
    IF ok IS Error THEN
        STOP 1
    END IF
    PRINT LEN(ok), ok[0], ok[1], ok[2]
    ok[1] = 9.5
    PRINT ok[1]

    LET fail AS POINTER TO FLOAT[] OR Error = MakeFloats(0)
    PRINT fail IS Error, fail IS POINTER TO FLOAT[]
    IF fail IS Error THEN
        PRINT fail.Code
    END IF

    LET pool AS FloatPool = NEW FloatPool()
    LET iface AS Allocator = pool
    LET viaIface AS POINTER TO FLOAT[] OR Error = iface.Make(3)
    PRINT Describe(viaIface)
    PRINT Describe(iface.Make(0))

    pool.held = PassPointerResult(viaIface)
    LET stored AS POINTER TO FLOAT[] OR Error = pool.held
    IF stored IS POINTER TO FLOAT[] THEN
        PRINT LEN(stored), stored[2]
    END IF
    pool.held = MakeFloats(-1)
    PRINT Describe(pool.held)

    LET nums AS POINTER TO INTEGER[] OR Error = MakeInts(2)
    IF nums IS POINTER TO INTEGER[] THEN
        PRINT LEN(nums), nums[0], nums[1]
    END IF
    LET numsErr AS POINTER TO INTEGER[] OR Error = MakeInts(0)
    IF numsErr IS Error THEN
        PRINT numsErr.Code
    END IF
END FUNCTION
"#;

#[test]
fn pointer_vector_or_error_values_and_interface_methods() {
    let label = "pointer-vector-or-error";
    let expected = "\
FALSE TRUE TRUE FALSE
3 2.0 4.0 6.0
9.5
TRUE FALSE
7
ok:3:1.5
err:42
3 4.5
err:7
2 10 20
9
";
    support::assert_all_print(label, POINTER_VECTOR_OR_ERROR_PROGRAM, expected);
    #[cfg(unix)]
    {
        use crate::support::matrix::{Cell, leak_failures};
        let failures = leak_failures(
            &[Cell {
                name: label.to_owned(),
                source: POINTER_VECTOR_OR_ERROR_PROGRAM.to_owned(),
                expected: expected.to_owned(),
            }],
            "pointer-vector-or-error-asan",
        );
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }
}

const POINTER_FIELD_STORE_PROGRAM: &str = r"CLASS Box
    PUBLIC cells AS POINTER TO INTEGER[] = NEW INTEGER[2]
    PUBLIC maybe AS POINTER TO INTEGER[] OR NULL = NEW INTEGER[2]

    PUBLIC FUNCTION CONSTRUCTOR()
        SELF.cells[0] = 1
        SELF.maybe[0] = 2
    END FUNCTION
END CLASS

CLASS Outer
    PUBLIC inner AS Box = NEW Box()

    PUBLIC FUNCTION CONSTRUCTOR()
        SELF.inner.cells[1] = 3
        SELF.inner.maybe[1] = 4
    END FUNCTION
END CLASS

FUNCTION Start() AS VOID
    LET box AS Box = NEW Box()
    box.cells[1] = 5
    box.maybe[1] = 6
    LET alias AS POINTER TO INTEGER[] = box.cells
    LET nullable AS POINTER TO INTEGER[] OR NULL = box.maybe
    alias[1] = 7
    nullable[1] = 8
    IF nullable IS POINTER TO INTEGER[] THEN
        nullable[0] = 9
    END IF
    PRINT box.cells[0], box.cells[1], box.maybe[0], box.maybe[1]

    LET outer AS Outer = NEW Outer()
    PRINT outer.inner.cells[0], outer.inner.cells[1], outer.inner.maybe[0], outer.inner.maybe[1]

    LET boxes AS Box[1] = [NEW Box()]
    boxes[0].cells[0] = 10
    boxes[0].maybe[1] = 11
    PRINT boxes[0].cells[0], boxes[0].maybe[1]
END FUNCTION
";

#[test]
fn pointer_region_field_store_matches_all_backends() {
    support::assert_all_print(
        "pointer-region-field-stores",
        POINTER_FIELD_STORE_PROGRAM,
        "\
1 7 9 8
1 3 2 4
10 11
",
    );
}

const NULLABLE_POINTER_REGION_WIDENING_PROGRAM: &str = r"FUNCTION Start() AS VOID
    LET present AS POINTER TO INTEGER[] OR NULL = NEW INTEGER[2]
    present[0] = 5
    present[1] = 6
    LET widened AS POINTER TO INTEGER[] OR NULL OR Error = present
    PRINT widened IS POINTER TO INTEGER[], widened IS POINTER TO INTEGER[2], widened IS POINTER TO INTEGER[3]
    PRINT widened IS NULL, widened IS Error
    IF widened IS POINTER TO INTEGER[] AS p THEN
        PRINT LEN(p), p[0], p[1]
    END IF

    LET missing AS POINTER TO INTEGER[] OR NULL = NULL
    LET widenedNull AS POINTER TO INTEGER[] OR NULL OR Error = missing
    PRINT widenedNull IS POINTER TO INTEGER[], widenedNull IS NULL, widenedNull IS Error

    LET three AS POINTER TO INTEGER[] OR NULL = NEW INTEGER[3]
    three[2] = 9
    LET widenedThree AS POINTER TO INTEGER[] OR NULL OR Error = three
    PRINT widenedThree IS POINTER TO INTEGER[2], widenedThree IS POINTER TO INTEGER[3]
    IF widenedThree IS POINTER TO INTEGER[] AS q THEN
        PRINT LEN(q), q[2]
    END IF
END FUNCTION
";

#[test]
fn nullable_pointer_region_widening_matches_all_backends() {
    support::assert_all_print(
        "nullable-pointer-region-widening",
        NULLABLE_POINTER_REGION_WIDENING_PROGRAM,
        "\
TRUE TRUE FALSE
FALSE FALSE
2 5 6
FALSE TRUE FALSE
FALSE TRUE
3 9
",
    );
}

const OPAQUE_POINTER_RESULT_CONVERSION_PROGRAM: &str = r#"FUNCTION MakeInts(n AS INTEGER) AS POINTER TO INTEGER[] OR Error
    IF n <= 0 THEN
        RETURN NEW Error("BAD", 9, "MakeInts", "invalid length", "non-positive")
    END IF
    LET nums AS POINTER TO INTEGER[] = NEW INTEGER[n]
    FOR i AS INTEGER = 0 TO n - 1
        nums[i] = 5 + i
    END FOR
    RETURN nums
END FUNCTION

FUNCTION Start() AS VOID
    LET typed AS POINTER TO INTEGER[] OR Error = MakeInts(2)
    LET wide AS POINTER TO VOID OR Error = typed
    PRINT wide IS POINTER TO VOID, wide IS POINTER TO INTEGER[], wide IS POINTER TO INTEGER[2], wide IS POINTER TO INTEGER[3], wide IS POINTER TO FLOAT64[], wide IS Error
    IF wide IS POINTER TO VOID AS opaque THEN
        PRINT LEN(opaque)
        LET back AS POINTER TO INTEGER[] = opaque
        PRINT LEN(back), back[0], back[1]
    END IF

    LET failed AS POINTER TO INTEGER[] OR Error = MakeInts(0)
    LET wideErr AS POINTER TO VOID OR Error = failed
    PRINT wideErr IS POINTER TO VOID, wideErr IS POINTER TO INTEGER[], wideErr IS Error
    IF wideErr IS Error AS e THEN
        PRINT e.Code, e.Message
    END IF
END FUNCTION
"#;

#[test]
fn opaque_pointer_result_conversion_matches_all_backends() {
    support::assert_all_print(
        "opaque-pointer-result-conversion",
        OPAQUE_POINTER_RESULT_CONVERSION_PROGRAM,
        "\
TRUE TRUE TRUE FALSE FALSE FALSE
2
2 5 6
FALSE FALSE TRUE
9 invalid length
",
    );
}

#[test]
fn opaque_pointer_result_conversion_traps_match_all_backends() {
    use std::{fs, process::Command, time::Duration};

    let time_limit = Duration::from_secs(60);
    for (label, code, program) in [
        (
            "opaque-alternative-type",
            "POINTER_TYPE_MISMATCH",
            r"FUNCTION Start() AS VOID
    LET typed AS POINTER TO INTEGER[] OR Error = NEW INTEGER[3]
    LET wide AS POINTER TO VOID OR Error = typed
    IF wide IS POINTER TO VOID AS opaque THEN
        LET bad AS POINTER TO FLOAT64[] = opaque
        PRINT LEN(bad)
    END IF
END FUNCTION
",
        ),
        (
            "opaque-alternative-length",
            "POINTER_LENGTH_MISMATCH",
            r"FUNCTION Start() AS VOID
    LET typed AS POINTER TO INTEGER[] OR Error = NEW INTEGER[3]
    LET wide AS POINTER TO VOID OR Error = typed
    IF wide IS POINTER TO VOID AS opaque THEN
        LET bad AS POINTER TO INTEGER[2] = opaque
        PRINT LEN(bad)
    END IF
END FUNCTION
",
        ),
    ] {
        let directory = support::TestDir::new(label).expect("create directory");
        let source = directory.join("main.bn");
        fs::write(&source, program).expect("write program");
        let interpreted = support::run(support::bni().arg("run").arg(&source), None, time_limit)
            .expect("run bni");
        assert_eq!(interpreted.status.code(), Some(1), "{label}: bni status");
        let stderr = String::from_utf8_lossy(&interpreted.stderr);
        let runtime_error = stderr
            .find("error[")
            .map_or(String::new(), |start| stderr[start..].to_owned());
        assert!(
            runtime_error.contains(code),
            "{label}: expected {code} in {runtime_error}"
        );
        for options in [&[][..], &["--dynamic-libraries"][..]] {
            let artifact = directory.join(format!("main{}", std::env::consts::EXE_SUFFIX));
            let build = support::run(
                support::bnc()
                    .args(options)
                    .arg(&source)
                    .arg("-o")
                    .arg(&artifact),
                None,
                time_limit,
            )
            .expect("run bnc");
            assert!(
                build.status.success(),
                "{label}: bnc {options:?}: {}",
                String::from_utf8_lossy(&build.stderr)
            );
            let native = support::run(&mut Command::new(&artifact), None, time_limit)
                .expect("run native binary");
            assert_eq!(
                native.status.code(),
                Some(1),
                "{label}: native {options:?} status"
            );
            assert_eq!(
                native.stdout, interpreted.stdout,
                "{label}: native {options:?} stdout"
            );
            assert_eq!(
                String::from_utf8_lossy(&native.stderr),
                runtime_error,
                "{label}: native {options:?} stderr"
            );
        }
    }
}

const ERROR_POINTER_FIELD_INDEX_PROGRAM: &str = r"CLASS Box
    PUBLIC cells AS POINTER TO INTEGER[] OR Error = NEW INTEGER[2]

    PUBLIC FUNCTION CONSTRUCTOR()
    END FUNCTION
END CLASS

FUNCTION Start() AS VOID
    LET box AS Box = NEW Box()
    IF box.cells IS POINTER TO INTEGER[] AS cells THEN
        cells[0] = 4
        cells[1] = 5
    END IF
    IF box.cells IS POINTER TO INTEGER[] AS stored THEN
        PRINT stored[0], stored[1]
    END IF
END FUNCTION
";

#[test]
fn error_pointer_field_index_matches_all_backends() {
    support::assert_all_print(
        "error-pointer-field-index",
        ERROR_POINTER_FIELD_INDEX_PROGRAM,
        "4 5\n",
    );
}

#[test]
fn static_pointer_region_null_write_matches_all_backends() {
    use std::{fs, process::Command, time::Duration};

    let time_limit = Duration::from_secs(60);
    let label = "static-pointer-region-null-write";
    let program = r"CLASS Holder
    PUBLIC STATIC shared AS POINTER TO INTEGER[] OR NULL = NULL

    PUBLIC FUNCTION CONSTRUCTOR()
    END FUNCTION
END CLASS

FUNCTION Start() AS INTEGER
    Holder.shared[0] = 3
    RETURN 0
END FUNCTION
";
    let directory = support::TestDir::new(label).expect("create directory");
    let source = directory.join("main.bn");
    fs::write(&source, program).expect("write program");
    let interpreted =
        support::run(support::bni().arg("run").arg(&source), None, time_limit).expect("run bni");
    assert_eq!(interpreted.status.code(), Some(1), "{label}: bni status");
    let stderr = String::from_utf8_lossy(&interpreted.stderr);
    let runtime_error = stderr
        .find("error[")
        .map_or(String::new(), |start| stderr[start..].to_owned());
    assert!(
        runtime_error.contains("NULL_POINTER_ACCESS"),
        "{label}: expected NULL_POINTER_ACCESS in {runtime_error}"
    );
    assert!(
        !runtime_error.contains("INDEX_OUT_OF_BOUNDS"),
        "{label}: unexpected INDEX_OUT_OF_BOUNDS in {runtime_error}"
    );
    for options in [&[][..], &["--dynamic-libraries"][..]] {
        let artifact = directory.join(format!("main{}", std::env::consts::EXE_SUFFIX));
        let build = support::run(
            support::bnc()
                .args(options)
                .arg(&source)
                .arg("-o")
                .arg(&artifact),
            None,
            time_limit,
        )
        .expect("run bnc");
        assert!(
            build.status.success(),
            "{label}: bnc {options:?}: {}",
            String::from_utf8_lossy(&build.stderr)
        );
        let native = support::run(&mut Command::new(&artifact), None, time_limit)
            .expect("run native binary");
        assert_eq!(
            native.status.code(),
            Some(1),
            "{label}: native {options:?} status"
        );
        assert_eq!(
            native.stdout, interpreted.stdout,
            "{label}: native {options:?} stdout"
        );
        assert_eq!(
            String::from_utf8_lossy(&native.stderr),
            runtime_error,
            "{label}: native {options:?} stderr"
        );
    }
}

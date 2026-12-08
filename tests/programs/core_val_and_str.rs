// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Built-in global `VAL(text AS STRING) AS FLOAT` and `STR(numeric) AS STRING`
//! parity and rejection tests across `bni` and `bnc`.

use super::support::{ProcessOutput, TestDir, bnc, bni, run};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

const TIMEOUT: Duration = Duration::from_secs(60);

const VAL_PROGRAM: &str = "FUNCTION Start() AS VOID
    PRINT VAL(\"  12abc\")
    PRINT VAL(\"3.14\")
    PRINT VAL(\"3,14\")
    PRINT VAL(\"-2.5\")
    PRINT VAL(\"+2\")
    PRINT VAL(\"1e10\")
    PRINT VAL(\"0x10\")
    PRINT VAL(\"INF\")
    PRINT VAL(\"NAN\")
    PRINT VAL(\"-\")
    PRINT VAL(\"0.0.1\")
    PRINT VAL(\"\")
    PRINT VAL(\"3.9\") AS INTEGER
    PRINT VAL(\"10\") + 2.5
END FUNCTION
";

const VAL_EXPECTED: &str =
    "12.0\n3.14\n3.0\n-2.5\n2.0\n1.0\n0.0\n0.0\n0.0\n0.0\n0.0\n0.0\n3\n12.5\n";

const STR_PROGRAM: &str = "FUNCTION Start() AS VOID
    LET b AS BYTE = 7
    LET i8 AS INT8 = -8
    LET i16 AS INT16 = -16
    LET i32 AS INTEGER = -42
    LET i64 AS INT64 = 3000000000
    LET u16 AS UINT16 = 65000
    LET u32 AS UINT32 = 4000000000
    LET u64 AS UINT64 = 18000000000000000000
    LET f32 AS FLOAT32 = 1.5
    LET f64 AS FLOAT = 2.0
    LET ts AS TIMESTAMP = 1700000000000
    PRINT STR(b), STR(i8), STR(i16), STR(i32)
    PRINT STR(i64), STR(u16), STR(u32), STR(u64)
    PRINT STR(f32), STR(f64), STR(ts)
    PRINT STR(42), STR(-5), STR(0.25)
    PRINT STR(NAN), STR(INF), STR(-INF)
    PRINT \"count=\" + STR(3)
END FUNCTION
";

const STR_EXPECTED: &str = "\
7 -8 -16 -42
3000000000 65000 4000000000 18000000000000000000
1.5 2.0 1700000000000
42 -5 0.25
NAN INF -INF
count=3
";

fn compile(directory: &TestDir, path: &Path, name: &str) -> PathBuf {
    let artifact = directory.join(format!("{name}{}", std::env::consts::EXE_SUFFIX));
    let built = bnc()
        .arg(path)
        .arg("-o")
        .arg(&artifact)
        .output()
        .expect("run bnc");
    assert!(
        built.status.success(),
        "bnc failed: {}",
        String::from_utf8_lossy(&built.stderr)
    );
    artifact
}

fn assert_parity(label: &str, program: &str, expected: &str) {
    let directory = TestDir::new(label).expect("test directory");
    let source = directory.join("main.bn");
    fs::write(&source, program).expect("write source");
    let artifact = compile(&directory, &source, label);

    let mut interpreted = bni();
    interpreted.arg("run").arg(&source);
    let compiled = Command::new(&artifact);

    for (backend, mut command) in [("bni", interpreted), ("bnc", compiled)] {
        let output: ProcessOutput = run(&mut command, None, TIMEOUT).expect("run backend");
        assert!(
            output.status.success(),
            "{backend} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&output.stdout),
            expected,
            "{backend} stdout"
        );
        assert!(output.stderr.is_empty(), "{backend} stderr must be empty");
    }
}

fn assert_rejected(label: &str, program: &str, expected_code: &str) {
    let directory = TestDir::new(label).expect("test directory");
    let source = directory.join("main.bn");
    fs::write(&source, program).expect("write source");
    let checked = bni()
        .arg("check")
        .arg(&source)
        .output()
        .expect("run bni check");
    assert!(
        !checked.status.success(),
        "{label}: expected rejection, got ok"
    );
    let stderr = String::from_utf8_lossy(&checked.stderr);
    assert!(
        stderr.contains(expected_code),
        "{label}: expected {expected_code}, got:\n{stderr}"
    );
}

#[test]
fn core_val_matches_classic_basic_rule_on_both_backends() {
    assert_parity("core-val-parity", VAL_PROGRAM, VAL_EXPECTED);
}

#[test]
fn core_str_formats_all_numeric_types_on_both_backends() {
    assert_parity("core-str-parity", STR_PROGRAM, STR_EXPECTED);
}

#[test]
fn core_val_and_str_reject_invalid_argument_types() {
    assert_rejected(
        "val-rejects-int",
        "FUNCTION Start() AS VOID\n    PRINT VAL(10)\nEND FUNCTION\n",
        "TYPE_MISMATCH",
    );
    assert_rejected(
        "str-rejects-string",
        "FUNCTION Start() AS VOID\n    PRINT STR(\"abc\")\nEND FUNCTION\n",
        "TYPE_MISMATCH",
    );
    assert_rejected(
        "str-rejects-boolean",
        "FUNCTION Start() AS VOID\n    PRINT STR(TRUE)\nEND FUNCTION\n",
        "TYPE_MISMATCH",
    );
    assert_rejected(
        "str-rejects-alternative",
        "FUNCTION Start() AS VOID\n    LET x AS INTEGER OR NULL = 1\n    PRINT STR(x)\nEND FUNCTION\n",
        "TYPE_MISMATCH",
    );
}

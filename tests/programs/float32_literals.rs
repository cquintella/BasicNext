// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! A floating-point literal beside a `FLOAT32` operand takes `FLOAT32`
//! (0.6.md, "Floating-point literals out of range"): one past the `FLOAT32`
//! range is a compile-time `TYPE_MISMATCH` on both backends, and a negated
//! literal is a literal too.

use super::support::{TestDir, bnc, bni, run};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

const TIMEOUT: Duration = Duration::from_secs(120);

/// 1e39, past the largest `FLOAT32` (about 3.4e38); BN has no exponent syntax.
fn past_float32() -> String {
    format!("1{}.0", "0".repeat(39))
}

fn program(expression: &str) -> String {
    format!(
        "FUNCTION Start() AS VOID\n    LET z AS FLOAT32 = 1.0\n    PRINT {expression}\nEND FUNCTION\n"
    )
}

fn write(directory: &TestDir, name: &str, text: &str) -> PathBuf {
    let path = directory.join(name);
    fs::write(&path, text).expect("write program");
    path
}

fn assert_type_mismatch(directory: &TestDir, path: &Path, what: &str) {
    let mut checked = run(bni().arg("check").arg(path), None, TIMEOUT).expect("bni check");
    checked.accept_expected_status();
    let stderr = String::from_utf8_lossy(&checked.stderr);
    assert!(
        stderr.contains("TYPE_MISMATCH"),
        "bni check {what}: {stderr}"
    );
    let artifact = directory.join("program");
    let mut built = run(bnc().arg(path).arg("-o").arg(&artifact), None, TIMEOUT).expect("bnc");
    built.accept_expected_status();
    let stderr = String::from_utf8_lossy(&built.stderr);
    assert!(stderr.contains("TYPE_MISMATCH"), "bnc {what}: {stderr}");
}

#[test]
fn a_float_literal_past_float32_beside_a_float32_operand_is_type_mismatch() {
    let directory = TestDir::new("float32-literal-range").expect("directory");
    let large = past_float32();
    for (index, expression) in [
        format!("z + {large}"),
        format!("z < -{large}"),
        format!("z - -{large}"),
        format!("{large} * z"),
    ]
    .iter()
    .enumerate()
    {
        let path = write(&directory, &format!("case{index}.bn"), &program(expression));
        assert_type_mismatch(&directory, &path, expression);
    }
}

#[test]
fn a_negated_float_literal_beside_float32_stays_float32_on_both_backends() {
    let directory = TestDir::new("float32-negated-literal").expect("directory");
    let source = "FUNCTION Start() AS VOID\n    LET z AS FLOAT32 = 1.0\n    LET r AS FLOAT32 = z - -1.5\n    PRINT r\nEND FUNCTION\n";
    let path = write(&directory, "negated.bn", source);
    let interpreted = run(bni().arg("run").arg(&path), None, TIMEOUT).expect("bni run");
    assert!(
        interpreted.status.success(),
        "bni: {}",
        String::from_utf8_lossy(&interpreted.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&interpreted.stdout), "2.5\n");
    let artifact = directory.join("negated");
    let built = run(bnc().arg(&path).arg("-o").arg(&artifact), None, TIMEOUT).expect("bnc");
    assert!(
        built.status.success(),
        "bnc: {}",
        String::from_utf8_lossy(&built.stderr)
    );
    let compiled = run(&mut Command::new(&artifact), None, TIMEOUT).expect("run artifact");
    assert_eq!(String::from_utf8_lossy(&compiled.stdout), "2.5\n");
}

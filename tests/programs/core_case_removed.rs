// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Case mapping is not a core built-in: `TOLOWER` and `TOUPPER` are unknown
//! names in every execution mode; case conversion is `BNString.ToLower` and
//! `BNString.ToUpper`.

use super::support::{TestDir, bnc, bni};
use std::fs;
use std::process::Output;

const EXPECTED_CODE: &str = "NAME_NOT_FOUND";

fn program(name: &str) -> String {
    format!("FUNCTION Start() AS VOID\n    PRINT {name}(\"Abc\")\nEND FUNCTION\n")
}

fn assert_unknown(label: &str, mode: &str, output: &Output) {
    assert!(
        !output.status.success(),
        "{label} {mode}: expected rejection, got success"
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains(EXPECTED_CODE),
        "{label} {mode}: expected {EXPECTED_CODE}, got:\n{stderr}"
    );
}

#[test]
fn str_case_2_core_case_builtins_are_unknown_in_every_mode() {
    for name in ["TOLOWER", "TOUPPER"] {
        let label = format!("core-case-removed-{}", name.to_ascii_lowercase());
        let directory = TestDir::new(&label).expect("test directory");
        let source = directory.join("main.bn");
        fs::write(&source, program(name)).expect("write source");

        let checked = bni().arg("check").arg(&source).output().expect("bni check");
        assert_unknown(name, "bni check", &checked);

        let ran = bni().arg("run").arg(&source).output().expect("bni run");
        assert_unknown(name, "bni run", &ran);

        let artifact = directory.join(format!("case{}", std::env::consts::EXE_SUFFIX));
        let built = bnc()
            .arg(&source)
            .arg("-o")
            .arg(&artifact)
            .output()
            .expect("bnc");
        assert_unknown(name, "bnc", &built);
        assert!(!artifact.exists(), "{name} bnc: no artifact on rejection");
    }
}

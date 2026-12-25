// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! `HOST.Exec.Run` starts a program also where the system does not tell a
//! process which descriptors it has. Apple systems only: `sandbox-exec`
//! withholds it.

#![cfg(target_vendor = "apple")]

use super::support::{TestDir, bni, compile_native};
use std::process::Command;

const PROGRAM: &str = r#"IMPORT HOST.Exec AS Exec
FUNCTION Start() AS VOID
    LET arguments AS STRING[1] = ["hi"]
    LET result AS Exec.Result OR Error = Exec.Run("/bin/echo", arguments)
    IF result IS Error THEN
        PRINT result.Message, result.Cause
    ELSE
        PRINT "ran"
    END IF
END FUNCTION
"#;
const WITHHELD: &str = "(version 1)(allow default)(deny process-info*)";

#[test]
fn a_program_starts_another_where_its_descriptors_are_withheld() {
    let folder = TestDir::new("exec-sandbox").expect("a folder");
    let source = folder.join("program.bn");
    std::fs::write(&source, PROGRAM).expect("write the program");
    let compiled = compile_native(&source, &folder);
    let mut interpreted = Command::new("/usr/bin/sandbox-exec");
    interpreted
        .args(["-p", WITHHELD])
        .arg(bni().get_program())
        .arg("run")
        .arg(&source);
    let mut native = Command::new("/usr/bin/sandbox-exec");
    native.args(["-p", WITHHELD]).arg(&compiled);
    for mut command in [interpreted, native] {
        let output = command.output().expect("run sandbox-exec");
        let printed = String::from_utf8_lossy(&output.stdout);
        assert_eq!(printed, "ran\n", "{command:?}: {output:?}");
    }
}

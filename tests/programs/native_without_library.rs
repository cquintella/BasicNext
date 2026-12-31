// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! A class that `EXTENDS HOST.NativeHandle` in a module without a binding
//! descriptor: its empty-body members are native and no library serves them
//! (0.7.md, "Shared-object resolution and refusals"). `bni check` accepts the
//! declaration; `bni run` and `bnc` refuse the program before `Start`.

use std::fs;
use std::time::Duration;

use super::support::{TestDir, bnc, bni, run};

const TIMEOUT: Duration = Duration::from_secs(60);
const REFUSED: i32 = 2;
const START: &str = "FUNCTION Start() AS VOID\n    PRINT \"started\"\nEND FUNCTION\n";

fn native_class(body: &str) -> String {
    format!("CLASS Counter EXTENDS HOST.NativeHandle\n{body}END CLASS\n")
}

/// The status and the output of `bni check`, `bni run` and `bnc` on main.bn.
fn outcomes(files: &[(&str, &str)]) -> [(Option<i32>, String, String); 3] {
    let directory = TestDir::new("native-without-library").expect("create a test directory");
    for (name, source) in files {
        fs::write(directory.join(name), source).expect("write a module");
    }
    let mut check = bni();
    check.args(["check", "main.bn"]);
    let mut execute = bni();
    execute.args(["run", "main.bn"]);
    let mut compile = bnc();
    compile.args(["main.bn", "-o", "program"]);
    [check, execute, compile].map(|mut command| {
        let mut output = run(command.current_dir(directory.path()), None, TIMEOUT)
            .unwrap_or_else(|error| panic!("run the tool: {error}"));
        output.accept_expected_status();
        (
            output.status.code(),
            String::from_utf8_lossy(&output.stdout).into_owned(),
            String::from_utf8_lossy(&output.stderr).into_owned(),
        )
    })
}

fn assert_refused_naming(member: &str, files: &[(&str, &str)]) {
    let [check, execute, compile] = outcomes(files);
    assert_eq!(check.0, Some(0), "{member}: bni check: {}", check.2);
    let line = format!(
        "error[LIBRARY_LOAD_REFUSED]: Native library load refused: \
         native member '{member}' has no library: its module has no binding descriptor"
    );
    for (tool, (status, stdout, stderr)) in [("bni run", execute), ("bnc", compile)] {
        assert_eq!(status, Some(REFUSED), "{member}: {tool}: {stderr}");
        assert_eq!(stdout, "", "{member}: {tool} ran nothing");
        assert_eq!(stderr.lines().next(), Some(line.as_str()), "{tool}");
    }
}

#[test]
fn every_kind_of_native_member_is_checked_and_refused_before_start() {
    for (member, body) in [
        (
            "Counter.Value",
            "    PUBLIC FUNCTION Value() AS INT64\n    END FUNCTION\n",
        ),
        (
            "Counter.Reset",
            "    PUBLIC FUNCTION Reset() AS VOID\n    END FUNCTION\n",
        ),
        (
            "Counter.Read",
            "    PUBLIC FUNCTION Read() AS STRING OR Error\n    END FUNCTION\n",
        ),
        (
            "Counter.Many",
            "    PUBLIC STATIC FUNCTION Many() AS INT64\n    END FUNCTION\n",
        ),
        (
            "Counter.CONSTRUCTOR",
            "    PUBLIC FUNCTION CONSTRUCTOR(start AS INT64)\n    END FUNCTION\n",
        ),
    ] {
        let source = native_class(body) + START;
        assert_refused_naming(member, &[("main.bn", &source)]);
    }
}

#[test]
fn a_call_of_a_native_member_without_library_never_runs() {
    let source = native_class(
        "    PUBLIC FUNCTION CONSTRUCTOR(start AS INT64)
    END FUNCTION
    PUBLIC FUNCTION Value() AS INT64
    END FUNCTION
    PUBLIC FUNCTION Doubled() AS INT64
        RETURN SELF.Value() * 2
    END FUNCTION
",
    ) + "FUNCTION Start() AS VOID
    PRINT \"started\"
    LET counter AS Counter = NEW Counter(1)
    PRINT counter.Doubled()
END FUNCTION
";
    assert_refused_naming("Counter.CONSTRUCTOR", &[("main.bn", &source)]);
}

#[test]
fn a_native_member_of_an_imported_module_is_refused_too() {
    let module = format!(
        "EXPORT {}",
        native_class("    PUBLIC FUNCTION Value() AS INT64\n    END FUNCTION\n")
    );
    let main = "IMPORT Meter AS M

FUNCTION Start() AS VOID
    LET counter AS M.Counter OR NULL = NULL
    PRINT counter IS NULL
END FUNCTION
";
    let named = "Meter.Counter.Value";
    assert_refused_naming(named, &[("Meter.bn", &module), ("main.bn", main)]);
}

#[test]
fn a_native_handle_class_with_bodies_only_runs() {
    let source = native_class(
        "    PUBLIC STATIC FUNCTION Many() AS INT64\n        RETURN 3\n    END FUNCTION\n",
    ) + "FUNCTION Start() AS VOID\n    PRINT Counter.Many()\nEND FUNCTION\n";
    let [check, execute, compile] = outcomes(&[("main.bn", &source)]);
    assert_eq!(check.0, Some(0), "{}", check.2);
    assert_eq!((execute.0, execute.1.as_str()), (Some(0), "3\n"));
    assert_eq!(compile.0, Some(0), "{}", compile.2);
}

/// Outside a native class the empty body keeps its meaning.
#[test]
fn an_empty_body_outside_a_native_class_is_not_native() {
    let source = "FUNCTION Value() AS INT64\nEND FUNCTION\n".to_owned() + START;
    for (status, _, stderr) in outcomes(&[("main.bn", &source)]) {
        assert_ne!(status, Some(0));
        assert!(stderr.starts_with("error[MISSING_RETURN]"), "{stderr}");
    }
}

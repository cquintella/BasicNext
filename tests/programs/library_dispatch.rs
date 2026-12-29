// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! A call through an `INTERFACE` a library declares reaches the method of
//! the receiver's runtime class: a library class's member written in BN runs
//! its body, and a native (bodyless) member still goes to the provider, on
//! both backends (0.7.md, "Native members and `HOST.NativeHandle`": a
//! library class may hold BN-bodied methods and `IMPLEMENTS` an interface).
//!
//! Each test builds its own standard library: a `modules/bn` directory above
//! the entry file, the first root the module search finds.

use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::time::Duration;

use super::support::{TestDir, bnc, bni, run, workspace_root};

const TOOL_TIMEOUT: Duration = Duration::from_secs(60);

/// A library whose class implements its own interface with BN bodies.
const PROBE_MODULE: &str = "\
EXPORT INTERFACE Divider
    FUNCTION Divide(n AS INTEGER) AS INTEGER
END INTERFACE

EXPORT CLASS Halver IMPLEMENTS Divider
    PUBLIC FUNCTION CONSTRUCTOR()
        RETURN
    END FUNCTION
    PUBLIC FUNCTION Divide(n AS INTEGER) AS INTEGER
        RETURN 8 DIV n
    END FUNCTION
END CLASS
";

const PROBE_BINDING: &str = "binding\t2\narchive\tbn_probe\n";

fn probe_program(label: &str, divisor: i64) -> TestDir {
    let directory = TestDir::new(label).expect("create a test directory");
    let library = directory.join("modules/bn");
    fs::create_dir_all(&library).expect("create the library directory");
    fs::write(library.join("BNProbe.bn"), PROBE_MODULE).expect("write BNProbe.bn");
    fs::write(library.join("BNProbe.binding"), PROBE_BINDING).expect("write BNProbe.binding");
    let program = format!(
        "\
IMPORT BNProbe AS P

FUNCTION Start() AS VOID
    LET d AS P.Divider = NEW P.Halver()
    PRINT d.Divide({divisor})
END FUNCTION
"
    );
    fs::write(directory.join("main.bn"), program).expect("write the program");
    directory
}

/// Status, standard output and standard error of `main.bn` on `backend`.
fn outcome(directory: &TestDir, backend: &str) -> (Option<i32>, String, String) {
    let mut command = if backend == "bni" {
        let mut command = bni();
        command.arg("run").arg("main.bn");
        command
    } else {
        let artifact: PathBuf = directory.join(format!("program{}", std::env::consts::EXE_SUFFIX));
        let mut compile = bnc();
        compile.arg("main.bn").arg("-o").arg(&artifact);
        let compiled = run(compile.current_dir(directory.path()), None, TOOL_TIMEOUT)
            .unwrap_or_else(|error| panic!("run bnc: {error}"));
        assert!(
            compiled.status.success(),
            "bnc:\n{}",
            String::from_utf8_lossy(&compiled.stderr)
        );
        Command::new(artifact)
    };
    let mut output = run(command.current_dir(directory.path()), None, TOOL_TIMEOUT)
        .unwrap_or_else(|error| panic!("run {backend}: {error}"));
    output.accept_expected_status();
    assert!(!output.timed_out, "{backend} did not end");
    (
        output.status.code(),
        String::from_utf8_lossy(&output.stdout).into_owned(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    )
}

#[test]
fn library_dispatch_an_interface_call_runs_the_library_class_body() {
    let directory = probe_program("library-dispatch-body", 4);
    for backend in ["bni", "bnc"] {
        assert_eq!(
            outcome(&directory, backend),
            (Some(0), "2\n".to_owned(), String::new()),
            "{backend}"
        );
    }
}

#[test]
fn library_dispatch_a_trap_in_the_body_reached_by_interface_is_the_same_on_both_backends() {
    let directory = probe_program("library-dispatch-trap", 0);
    let interpreted = outcome(&directory, "bni");
    let compiled = outcome(&directory, "bnc");
    assert_eq!(interpreted.0, Some(1), "bni:\n{}", interpreted.2);
    assert!(
        interpreted.2.starts_with("error[DIVISION_BY_ZERO]"),
        "bni:\n{}",
        interpreted.2
    );
    assert!(
        interpreted.2.contains("main.bn:5:11") && interpreted.2.contains("^ zero divisor"),
        "bni reports the program's call:\n{}",
        interpreted.2
    );
    assert_eq!(compiled, interpreted, "bnc and bni differ");
}

#[test]
fn library_dispatch_a_native_member_reached_by_interface_goes_to_the_provider() {
    let directory = TestDir::new("library-dispatch-native").expect("create a test directory");
    let library = directory.join("modules/bn");
    fs::create_dir_all(&library).expect("create the library directory");
    let fixtures = workspace_root().join("libraries/bn_distribution/fixtures");
    let module =
        fs::read_to_string(fixtures.join("BNAbiShapes.bn")).expect("read the shapes module");
    let declaration = "EXPORT CLASS Counter EXTENDS NativeHandle\n";
    assert!(
        module.contains(declaration),
        "the shapes module declares Counter"
    );
    let module = module.replacen(
        declaration,
        "EXPORT INTERFACE Valued\n    FUNCTION Value() AS INT64\n    FUNCTION Doubled() AS INT64\nEND INTERFACE\n\nEXPORT CLASS Counter EXTENDS NativeHandle IMPLEMENTS Valued\n",
        1,
    );
    fs::write(library.join("BNAbiShapes.bn"), module).expect("write the shapes module");
    fs::copy(
        fixtures.join("abi_shapes.binding"),
        library.join("BNAbiShapes.binding"),
    )
    .expect("copy the shapes descriptor");
    let program = "\
IMPORT BNAbiShapes AS S

FUNCTION Start() AS VOID
    LET v AS S.Valued = NEW S.Counter(21)
    PRINT v.Value(), v.Doubled()
END FUNCTION
";
    fs::write(directory.join("main.bn"), program).expect("write the program");
    for backend in ["bni", "bnc"] {
        assert_eq!(
            outcome(&directory, backend),
            (Some(0), "21 42\n".to_owned(), String::new()),
            "{backend}"
        );
    }
}

/// A program's own function hides no library member and is hidden by none:
/// an imported member is only reached through its alias (0.7.md, "Modules").
#[test]
fn library_dispatch_a_program_function_named_as_a_native_member_is_the_one_called() {
    let directory = TestDir::new("library-dispatch-same-name").expect("create a test directory");
    let library = directory.join("modules/bn");
    fs::create_dir_all(&library).expect("create the library directory");
    let fixtures = workspace_root().join("libraries/bn_distribution/fixtures");
    for (from, to) in [
        ("BNAbiShapes.bn", "BNAbiShapes.bn"),
        ("abi_shapes.binding", "BNAbiShapes.binding"),
    ] {
        fs::copy(fixtures.join(from), library.join(to)).expect("copy the shapes library");
    }
    let program = "\
IMPORT BNAbiShapes AS S

CLASS Counter
    PRIVATE start AS INT64 = 0
    PUBLIC FUNCTION CONSTRUCTOR(start AS INT64)
        SELF.start = start
    END FUNCTION
    PUBLIC FUNCTION Doubled() AS INT64
        RETURN SELF.start + 1000
    END FUNCTION
END CLASS

FUNCTION Start() AS VOID
    LET own AS Counter = NEW Counter(21)
    LET theirs AS S.Counter = NEW S.Counter(21)
    PRINT own.Doubled(), theirs.Doubled()
END FUNCTION
";
    fs::write(directory.join("main.bn"), program).expect("write the program");
    for backend in ["bni", "bnc"] {
        assert_eq!(
            outcome(&directory, backend),
            (Some(0), "1021 42\n".to_owned(), String::new()),
            "{backend}"
        );
    }
}

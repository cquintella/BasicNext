// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Parity tests for `HOST.NativeHandle` classes reached through `INTERFACE`:
//! mixed native + BN class dispatch, ARC / `RELEASE` destruction count, handle
//! identity (`=` / `<>`), `WEAK` references, `IS` checks on alternatives, and
//! a library body calling an interface implemented by a program class, on both
//! `bni` and `bnc`.

use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::time::Duration;

use super::support::{TestDir, bnc, bni, run, workspace_root};

const TOOL_TIMEOUT: Duration = Duration::from_secs(60);

fn shapes_interface_dir(label: &str, program: &str) -> TestDir {
    let directory = TestDir::new(label).expect("create a test directory");
    let library = directory.join("modules/bn");
    fs::create_dir_all(&library).expect("create the library directory");
    let fixtures = workspace_root().join("libraries/bn_distribution/fixtures");
    let module =
        fs::read_to_string(fixtures.join("BNAbiShapes.bn")).expect("read the shapes module");
    let counter_decl = "EXPORT CLASS Counter EXTENDS NativeHandle\n";
    let box_decl = "EXPORT CLASS ArcHandleBox EXTENDS NativeHandle\n";
    assert!(module.contains(counter_decl), "shapes declares Counter");
    assert!(module.contains(box_decl), "shapes declares ArcHandleBox");
    let module = module
        .replacen(
            counter_decl,
            "\
EXPORT INTERFACE Valued
    FUNCTION Value() AS INT64
END INTERFACE

EXPORT CLASS Counter EXTENDS NativeHandle IMPLEMENTS Valued
",
            1,
        )
        .replacen(
            box_decl,
            "EXPORT CLASS ArcHandleBox EXTENDS NativeHandle IMPLEMENTS Valued\n",
            1,
        );
    fs::write(library.join("BNAbiShapes.bn"), module).expect("write BNAbiShapes.bn");
    fs::copy(
        fixtures.join("abi_shapes.binding"),
        library.join("BNAbiShapes.binding"),
    )
    .expect("copy BNAbiShapes.binding");
    fs::write(directory.join("main.bn"), program).expect("write main.bn");
    directory
}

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
fn native_handle_interface_mixed_dispatch_identity_and_release() {
    let program = "\
IMPORT BNAbiShapes AS S

CLASS LocalValued IMPLEMENTS S.Valued
    PRIVATE n AS INT64
    PUBLIC FUNCTION CONSTRUCTOR(v AS INT64)
        SELF.n = v
    END FUNCTION
    PUBLIC FUNCTION Value() AS INT64
        RETURN SELF.n
    END FUNCTION
END CLASS

FUNCTION ReadValue(v AS S.Valued) AS INT64
    RETURN v.Value()
END FUNCTION

FUNCTION Start() AS VOID
    LET c AS S.Counter = NEW S.Counter(10)
    LET b AS S.ArcHandleBox = NEW S.ArcHandleBox(20)
    LET l AS LocalValued = NEW LocalValued(30)
    LET vc1 AS S.Valued = c
    LET vc2 AS S.Valued = c
    LET vb AS S.Valued = b
    LET vl AS S.Valued = l
    PRINT ReadValue(vc1), ReadValue(vb), ReadValue(vl)
    PRINT vc1 = vc2, vc1 = vb, vc1 <> vb
    PRINT S.Shapes.LiveCounters(), S.ArcHandleBox.Live()
    RELEASE vc1
    RELEASE vc2
    PRINT S.Shapes.LiveCounters()
    RELEASE c
    PRINT S.Shapes.LiveCounters()
    RELEASE vb
    RELEASE b
    PRINT S.ArcHandleBox.Live(), S.ArcHandleBox.Destructions()
END FUNCTION
";
    let directory = shapes_interface_dir("native-handle-mixed", program);
    let expected = "10 20 30\nTRUE FALSE TRUE\n1 1\n1\n0\n0 1\n".to_owned();
    for backend in ["bni", "bnc"] {
        assert_eq!(
            outcome(&directory, backend),
            (Some(0), expected.clone(), String::new()),
            "{backend}"
        );
    }
}

#[test]
fn native_handle_interface_weak_and_is_alternatives() {
    let program = "\
IMPORT BNAbiShapes AS S

FUNCTION Start() AS VOID
    LET c AS S.Counter = NEW S.Counter(7)
    LET w AS WEAK S.Counter OR NULL = c
    LET v AS S.Valued OR NULL = c
    LET wi AS WEAK S.Valued OR NULL = v
    LET mixed AS S.Valued OR INTEGER = c
    PRINT w IS NULL, wi IS NULL
    PRINT v IS S.Valued, v IS NULL
    PRINT mixed IS S.Valued, mixed IS INTEGER
    RELEASE v
    RELEASE mixed
    PRINT w IS NULL, wi IS NULL, S.Shapes.LiveCounters()
    RELEASE c
    PRINT w IS NULL, wi IS NULL, S.Shapes.LiveCounters()
END FUNCTION
";
    let directory = shapes_interface_dir("native-handle-weak-is", program);
    let expected = "\
FALSE FALSE
TRUE FALSE
TRUE FALSE
FALSE FALSE 1
TRUE TRUE 0
"
    .to_owned();
    for backend in ["bni", "bnc"] {
        assert_eq!(
            outcome(&directory, backend),
            (Some(0), expected.clone(), String::new()),
            "{backend}"
        );
    }
}

#[test]
fn native_handle_interface_library_body_calls_program_interface_impl() {
    let directory = TestDir::new("library-body-calls-interface").expect("create a test directory");
    let library = directory.join("modules/bn");
    fs::create_dir_all(&library).expect("create the library directory");
    let module = "\
EXPORT INTERFACE Source
    FUNCTION At(index AS INTEGER) AS INTEGER
END INTERFACE

EXPORT FUNCTION Apply(f AS Source) AS INTEGER
    RETURN 8 DIV f.At(0)
END FUNCTION
";
    fs::write(library.join("BNProbe.bn"), module).expect("write BNProbe.bn");
    fs::write(
        library.join("BNProbe.binding"),
        "binding\t2\narchive\tbn_probe\n",
    )
    .expect("write BNProbe.binding");
    let program = "\
IMPORT BNProbe AS P

CLASS Four IMPLEMENTS P.Source
    PUBLIC FUNCTION CONSTRUCTOR()
    END FUNCTION
    PUBLIC FUNCTION At(index AS INTEGER) AS INTEGER
        RETURN 4
    END FUNCTION
END CLASS

FUNCTION Start() AS VOID
    PRINT P.Apply(NEW Four())
END FUNCTION
";
    fs::write(directory.join("main.bn"), program).expect("write main.bn");
    for backend in ["bni", "bnc"] {
        assert_eq!(
            outcome(&directory, backend),
            (Some(0), "2\n".to_owned(), String::new()),
            "{backend}"
        );
    }
}

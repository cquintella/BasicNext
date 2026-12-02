// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Library objects in the core ARC, end-of-program live-object
//! reporting on both backends, and interpreter ownership fixes.

#![allow(
    clippy::uninlined_format_args,
    clippy::panic,
    clippy::expect_used,
    unreachable_pub,
    reason = "integration test"
)]

#[path = "support/mod.rs"]
mod support;

use std::fs;
use std::process::Command;
use std::time::Duration;

use support::{TestDir, bnc, bni, run, workspace_root};

const TOOL_TIMEOUT: Duration = Duration::from_secs(60);

fn setup_shapes_program(name: &str, program: &str) -> TestDir {
    let directory = TestDir::new(name).expect("create test directory");
    let library = directory.join("modules/bn");
    fs::create_dir_all(&library).expect("create modules/bn");
    let fixtures = workspace_root().join("libraries/bn_distribution/fixtures");
    fs::copy(
        fixtures.join("BNAbiShapes.bn"),
        library.join("BNAbiShapes.bn"),
    )
    .expect("copy BNAbiShapes.bn");
    fs::copy(
        fixtures.join("abi_shapes.binding"),
        library.join("BNAbiShapes.binding"),
    )
    .expect("copy BNAbiShapes.binding");
    fs::write(directory.join("main.bn"), program).expect("write main.bn");
    directory
}

fn run_on_backend(directory: &TestDir, backend: &str) -> support::ProcessOutput {
    let entry = directory.join("main.bn");
    let mut command = if backend == "bni" {
        let mut command = bni();
        command.arg("run").arg(&entry);
        command
    } else {
        let artifact = directory.join(format!("program{}", std::env::consts::EXE_SUFFIX));
        let mut compile = bnc();
        compile
            .arg(&entry)
            .arg("-o")
            .arg(&artifact)
            .current_dir(directory.path());
        let compiled = run(&mut compile, None, TOOL_TIMEOUT).expect("run bnc");
        assert!(
            compiled.status.success(),
            "bnc failed: {}",
            String::from_utf8_lossy(&compiled.stderr)
        );
        Command::new(artifact)
    };
    command.current_dir(directory.path());
    run(&mut command, None, TOOL_TIMEOUT).expect("run program")
}

#[test]
fn library_object_lifecycle_and_class_check_match_on_both_backends() {
    let program = "\
IMPORT BNAbiShapes AS S

FUNCTION Start() AS VOID
    LET h AS INT64 = S.Shapes.ArcBoxNew(42)
    PRINT S.Shapes.ArcBoxRead(h)
    PRINT S.Shapes.ArcBoxRetain(h)
    PRINT S.Shapes.ArcBoxRelease(h)
    PRINT S.Shapes.ArcBoxRead(h)
    PRINT S.Shapes.ArcBoxDestructions()
    PRINT S.Shapes.ArcBoxRelease(h)
    PRINT S.Shapes.ArcBoxDestructions()
    PRINT S.Shapes.ArcBoxRead(h)
    LET other AS INT64 = S.Shapes.ArcOtherNew(99)
    PRINT S.Shapes.ArcBoxRead(other)
    PRINT S.Shapes.ArcBoxRelease(other)
END FUNCTION
";
    let directory = setup_shapes_program("arc-lib-lifecycle", program);
    let expected = "42\n0\n0\n42\n0\n0\n1\n-1\n-1\n0\n";

    let interpreted = run_on_backend(&directory, "bni");
    assert!(
        interpreted.status.success(),
        "bni failed: {}",
        String::from_utf8_lossy(&interpreted.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&interpreted.stdout), expected);

    let compiled = run_on_backend(&directory, "bnc");
    assert!(
        compiled.status.success(),
        "bnc failed: {}",
        String::from_utf8_lossy(&compiled.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&compiled.stdout), expected);
}

#[test]
fn live_library_object_at_program_end_is_reported_on_both_backends() {
    let program = "\
IMPORT BNAbiShapes AS S

FUNCTION Start() AS VOID
    LET leaked AS INT64 = S.Shapes.ArcBoxNew(7)
    PRINT S.Shapes.ArcBoxRead(leaked)
END FUNCTION
";
    let directory = setup_shapes_program("arc-lib-leak", program);

    for backend in ["bni", "bnc"] {
        let out = run_on_backend(&directory, backend);
        assert!(
            !out.status.success(),
            "{backend} must fail when a library object is still live at program end"
        );
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(
            stderr.contains("INVALID_IR") && stderr.contains("BNAbiShapes.ArcBox"),
            "{backend} stderr did not report live library object: {stderr}"
        );
    }
}

/// The end-of-program check exits without running the remaining exit
/// handlers, so it must flush buffered output first: with stdout a pipe
/// (fully buffered), a line printed before the leak is still delivered.
#[test]
fn live_library_object_at_program_end_keeps_earlier_output_on_both_backends() {
    let program = "\
IMPORT BNAbiShapes AS S

FUNCTION Start() AS VOID
    LET leaked AS INT64 = S.Shapes.ArcBoxNew(7)
    PRINT S.Shapes.ArcBoxRead(leaked)
END FUNCTION
";
    let directory = setup_shapes_program("arc-lib-leak-output", program);

    for backend in ["bni", "bnc"] {
        let out = run_on_backend(&directory, backend);
        assert!(
            !out.status.success(),
            "{backend} must fail when a library object is still live at program end"
        );
        assert_eq!(
            String::from_utf8_lossy(&out.stdout),
            "7\n",
            "{backend} lost output printed before the live-object report"
        );
    }
}

#[test]
fn store_integer_fast_path_clears_released_symbol_on_both_backends() {
    let program = "\
FUNCTION Start() AS VOID
    LET x AS INTEGER = 10
    RELEASE x
    x = 20
    PRINT x
END FUNCTION
";
    let directory = TestDir::new("arc-store-fastpath").expect("create test directory");
    fs::write(directory.join("main.bn"), program).expect("write main.bn");

    for backend in ["bni", "bnc"] {
        let out = run_on_backend(&directory, backend);
        assert!(
            out.status.success(),
            "{backend} failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert_eq!(String::from_utf8_lossy(&out.stdout), "20\n", "{backend}");
    }
}

#[test]
fn nested_library_handles_in_struct_and_vector_release_on_both_backends() {
    let program = "\
IMPORT BNAbiShapes AS S

STRUCT Pair
    c AS S.Counter OR NULL = NULL
END STRUCT

FUNCTION UseNested() AS VOID
    LET p AS Pair
    p.c = NEW S.Counter(11)
    LET items AS S.Counter[1] = [NEW S.Counter(22)]
    LET c AS S.Counter OR NULL = p.c
    IF c IS S.Counter THEN
        PRINT c.Value()
    END IF
    PRINT items[0].Value()
END FUNCTION

FUNCTION Start() AS VOID
    UseNested()
    PRINT S.Shapes.LiveCounters()
END FUNCTION
";
    let directory = setup_shapes_program("arc-nested-release", program);
    let expected = "11\n22\n0\n";

    for backend in ["bni", "bnc"] {
        let out = run_on_backend(&directory, backend);
        assert!(
            out.status.success(),
            "{backend} failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert_eq!(String::from_utf8_lossy(&out.stdout), expected, "{backend}");
    }
}

// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! ARC-LIB-2: descriptor `handle <Type> <destructor>` lowered by `bnc` and
//! run by `bni` with ARC retain/release; legacy `retain`/`release` still works.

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

use bn_ir::binding::{BindingTable, HandleBinding};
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
fn descriptor_parses_three_field_arc_handle_record() {
    let descriptor = "\
binding\t1
archive\tprobe
handle\tBox\tbn_probe_box_destroy
handle\tLegacy\tbn_probe_retain\tbn_probe_release
";
    let table = BindingTable::parse(descriptor).expect("valid descriptor");
    assert_eq!(
        table.handle("Box"),
        Some(&HandleBinding::Arc {
            destructor: "bn_probe_box_destroy".to_owned(),
        })
    );
    assert_eq!(
        table.handle("Legacy"),
        Some(&HandleBinding::Hooks {
            retain: "bn_probe_retain".to_owned(),
            release: "bn_probe_release".to_owned(),
        })
    );
}

#[test]
fn arc_handle_descriptor_counts_and_destroys_at_zero_on_both_backends() {
    let program = "\
IMPORT BNAbiShapes AS S

STRUCT Holder
    item AS S.ArcHandleBox OR NULL = NULL
END STRUCT

FUNCTION MakeBox(v AS INT64) AS S.ArcHandleBox
    RETURN NEW S.ArcHandleBox(v)
END FUNCTION

FUNCTION UseHandles() AS VOID
    LET a AS S.ArcHandleBox = NEW S.ArcHandleBox(10)
    LET alias AS S.ArcHandleBox = a
    PRINT alias.Value()
    RELEASE a
    PRINT S.ArcHandleBox.Live()
    PRINT alias.Value()
    RELEASE alias
    PRINT S.ArcHandleBox.Live()

    LET h AS Holder
    h.item = MakeBox(20)
    LET list AS S.ArcHandleBox[1] = [NEW S.ArcHandleBox(30)]
    LET item AS S.ArcHandleBox OR NULL = h.item
    IF item IS S.ArcHandleBox THEN
        PRINT item.Value()
    END IF
    PRINT list[0].Value()
    PRINT S.ArcHandleBox.Live()
END FUNCTION

FUNCTION Start() AS VOID
    UseHandles()
    PRINT S.ArcHandleBox.Live()
END FUNCTION
";
    let directory = setup_shapes_program("arc-handle-descriptor", program);
    let expected = "10\n1\n10\n0\n20\n30\n2\n0\n";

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

#[test]
fn legacy_retain_release_handle_form_still_works_on_both_backends() {
    let program = "\
IMPORT BNAbiShapes AS S

FUNCTION UseCounter() AS VOID
    LET c AS S.Counter = NEW S.Counter(55)
    LET d AS S.Counter = c
    PRINT d.Value()
    RELEASE c
    PRINT S.Shapes.LiveCounters()
END FUNCTION

FUNCTION Start() AS VOID
    UseCounter()
    PRINT S.Shapes.LiveCounters()
END FUNCTION
";
    let directory = setup_shapes_program("arc-handle-legacy", program);
    let expected = "55\n1\n0\n";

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

// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! A provider linked into `bni` is held to the interface of the module the
//! program imports, as a shared object is (0.7.md, "Refusals"): a descriptor
//! that is not its own is refused before `Start`. The provider finds a member
//! by its place in the descriptor, so with another one it would run another
//! member.

#![allow(
    clippy::expect_used,
    clippy::panic,
    unreachable_pub,
    reason = "integration test suite"
)]

#[path = "support/mod.rs"]
mod support;

use std::fs;
use std::time::Duration;

use support::{ProcessOutput, TestDir, bni, run, workspace_root};

const TOOL_TIMEOUT: Duration = Duration::from_secs(60);
const PROGRAM: &str = "\
IMPORT BNAbiShapes AS S

FUNCTION Start() AS VOID
    PRINT S.Shapes.AddInt32(2, 3)
END FUNCTION
";

/// A program beside the shapes library, with `member` and its `record` added.
fn program(member: &str, record: &str) -> TestDir {
    let directory = TestDir::new("embedded-descriptor").expect("create a test directory");
    let library = directory.join("modules/bn");
    fs::create_dir_all(&library).expect("create the library folder");
    let fixtures = workspace_root().join("libraries/bn_distribution/fixtures");
    for (from, to, added) in [
        ("BNAbiShapes.bn", "BNAbiShapes.bn", member),
        ("abi_shapes.binding", "BNAbiShapes.binding", record),
    ] {
        let text = fs::read_to_string(fixtures.join(from)).expect("read the shapes library");
        fs::write(library.join(to), text + added).expect("write the shapes library");
    }
    fs::write(directory.join("main.bn"), PROGRAM).expect("write the program");
    directory
}

fn run_program(directory: &TestDir) -> ProcessOutput {
    let mut command = bni();
    command
        .args(["run", "main.bn"])
        .current_dir(directory.path());
    run(&mut command, None, TOOL_TIMEOUT).expect("run bni")
}

#[test]
fn a_descriptor_that_is_not_the_providers_is_refused_before_start() {
    // `Aardvark` comes first in the descriptor and moves every other member.
    let directory = program(
        "\nEXPORT CLASS Aardvark\n    PUBLIC STATIC FUNCTION Half(x AS FLOAT) AS FLOAT\n    END FUNCTION\nEND CLASS\n",
        "symbol\tAardvark.Half\tbn_abi_shapes_half\n",
    );
    let output = run_program(&directory);
    let report = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(2), "{report}");
    assert!(output.stdout.is_empty(), "the program ran");
    assert!(
        report.contains("error[LIBRARY_LOAD_REFUSED]") && report.contains("interface hash"),
        "{report}"
    );
}

#[test]
fn a_comment_does_not_make_another_descriptor() {
    let output = run_program(&program("\n// A note.\n", "# A note.\n"));
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&output.stdout).replace("\r\n", "\n"),
        "5\n"
    );
}

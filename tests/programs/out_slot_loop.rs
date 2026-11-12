// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! `bnc` reserves the out-parameter slot of a library call once, at function
//! entry. A slot allocated where the call is grew the stack on every loop
//! iteration until the program crashed (three million calls overflow the
//! default 8 MiB stack). `bni` keeps no native stack per call; the program
//! runs on `bnc` only.

use super::support::{TestDir, compile_native, run, workspace_root};
use std::process::Command;
use std::time::Duration;

const PROGRAM: &str = "tests/host/out_slot_loop.bn";
const PROCESS_TIMEOUT: Duration = Duration::from_secs(120);
const EXPECTED: &str = "FALSE\n3000000\n";

#[test]
fn out_slot_loop_does_not_grow_the_stack() {
    let source = workspace_root().join(PROGRAM);
    let directory = TestDir::new("out-slot-loop").expect("directory");
    let artifact = compile_native(&source, &directory);
    let compiled = run(&mut Command::new(&artifact), None, PROCESS_TIMEOUT).expect("run artifact");
    assert_eq!(compiled.status.code(), Some(0), "bnc exit status");
    assert_eq!(String::from_utf8_lossy(&compiled.stdout), EXPECTED, "bnc");
}

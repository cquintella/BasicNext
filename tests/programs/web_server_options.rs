// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! `BNWeb.ServerOptions` on `bni` and `bnc` (bnweb.md, "Server options"): `NEW` stores
//! any values; `New` and `StartWithOptions` return `Web.INVALID_ARGUMENT` for
//! a value outside the bounds, and the program goes on.

use super::support::{TestDir, bni, compile_native, run, workspace_root};
use std::process::Command;
use std::time::Duration;

const PROGRAM: &str = "tests/host/web_server_options.bn";
const PROCESS_TIMEOUT: Duration = Duration::from_secs(60);
const EXPECTED: &str = "stored\nnew TRUE\nvalid FALSE\nstart TRUE\n";

#[test]
fn web_server_options_return_their_error_on_bnc() {
    let source = workspace_root().join(PROGRAM);
    let directory = TestDir::new("web-server-options").expect("directory");
    let artifact = compile_native(&source, &directory);
    let compiled = run(&mut Command::new(&artifact), None, PROCESS_TIMEOUT).expect("run artifact");
    assert_eq!(String::from_utf8_lossy(&compiled.stdout), EXPECTED, "bnc");
    assert_eq!(compiled.status.code(), Some(0), "bnc exit");
}

#[test]
fn web_server_options_return_their_error_on_bni() {
    let source = workspace_root().join(PROGRAM);
    let interpreted = run(bni().arg("run").arg(&source), None, PROCESS_TIMEOUT).expect("run bni");
    assert_eq!(
        String::from_utf8_lossy(&interpreted.stdout),
        EXPECTED,
        "bni: {}",
        String::from_utf8_lossy(&interpreted.stderr)
    );
    assert_eq!(interpreted.status.code(), Some(0), "bni exit");
}

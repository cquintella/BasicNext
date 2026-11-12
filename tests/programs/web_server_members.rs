// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! `BNWeb` server members that no other fixture compiles with `bnc`:
//! `ACL.Allow`, `Server.UseSessions`, `Server.StartTLS` and
//! `Server.StartTLSWithOptions` give the same output on both backends.

use super::support::{TestDir, bni, compile_native, run, workspace_root};
use std::process::Command;
use std::time::Duration;

const PROGRAM: &str = "tests/host/web_server_members.bn";
const CERTIFICATE: &str = "tests/fixtures/tls/server.pem";
const KEY: &str = "tests/fixtures/tls/server-key.pem";
const PROCESS_TIMEOUT: Duration = Duration::from_secs(60);
const EXPECTED: &str = "allow FALSE TRUE\nsessions TRUE FALSE\ntls FALSE\ntls-options FALSE\n";

#[test]
fn web_server_members_run_alike_on_both_backends() {
    let root = workspace_root();
    let source = root.join(PROGRAM);
    let certificate = root.join(CERTIFICATE);
    let key = root.join(KEY);
    let interpreted = run(
        bni()
            .arg("run")
            .arg(&source)
            .arg("--")
            .arg(&certificate)
            .arg(&key),
        None,
        PROCESS_TIMEOUT,
    )
    .expect("run bni");
    assert_eq!(
        String::from_utf8_lossy(&interpreted.stdout),
        EXPECTED,
        "bni"
    );
    assert_eq!(interpreted.status.code(), Some(0), "bni exit");
    let directory = TestDir::new("web-server-members").expect("directory");
    let artifact = compile_native(&source, &directory);
    let compiled = run(
        Command::new(&artifact).arg(&certificate).arg(&key),
        None,
        PROCESS_TIMEOUT,
    )
    .expect("run artifact");
    assert_eq!(String::from_utf8_lossy(&compiled.stdout), EXPECTED, "bnc");
    assert_eq!(compiled.status.code(), Some(0), "bnc exit");
}

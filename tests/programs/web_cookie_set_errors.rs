// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! A negative cookie age is `INVALID_ARGUMENT` in `CookieJar.Set` and
//! `CookieJar.SetWithPolicy`, and an error names the member called, the
//! `WithPolicy` members included, on both backends. `bnc` once stored the
//! cookie with age zero and named every failure after the plain member.

use super::support::{TestDir, bni, compile_native, run, workspace_root};
use std::process::Command;
use std::time::Duration;

const PROGRAM: &str = "tests/host/web_negative_cookie_age.bn";
const PROCESS_TIMEOUT: Duration = Duration::from_secs(60);
const EXPECTED: &str = "TRUE BNWeb.CookieJar.Set\n\
TRUE BNWeb.CookieJar.SetWithPolicy\n\
cookies 0\n\
TRUE BNWeb.Response.SetCookieWithPolicy\n";

#[test]
fn cookie_set_errors_alike_on_both_backends() {
    let source = workspace_root().join(PROGRAM);
    let interpreted = run(bni().arg("run").arg(&source), None, PROCESS_TIMEOUT).expect("run bni");
    assert_eq!(
        String::from_utf8_lossy(&interpreted.stdout),
        EXPECTED,
        "bni"
    );
    let directory = TestDir::new("web-cookie-set-errors").expect("directory");
    let artifact = compile_native(&source, &directory);
    let compiled = run(&mut Command::new(&artifact), None, PROCESS_TIMEOUT).expect("run artifact");
    assert_eq!(String::from_utf8_lossy(&compiled.stdout), EXPECTED, "bnc");
}

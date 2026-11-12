// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! A `BNWeb` member that returns `STRING OR Error` gives its text on success
//! and its typed error on failure on both backends. On `bnc` the export
//! returns the status and writes the text through its last parameter; no
//! other test runs these members in a compiled program. A `BOOLEAN` crosses
//! as `i32`: `SameSite=None` is refused without `secure` and kept with it,
//! `HttpOnly` shows in the `Set-Cookie` header, and a cleartext response
//! refuses a secure cookie.

use super::support::{TestDir, bni, compile_native, run, workspace_root};
use std::process::Command;
use std::time::Duration;

const PROGRAM: &str = "tests/host/web_string_results.bn";
const PROCESS_TIMEOUT: Duration = Duration::from_secs(60);
const EXPECTED: &str = "set header FALSE\n\
response header abi\n\
response header missing BNWeb.Response.Header\n\
request param missing BNWeb.Request.Param\n\
request cookie missing BNWeb.Request.Cookie\n\
request body 0\n\
request body refused BNWeb.Request.Body\n\
set cookie FALSE\n\
cookie 123\n\
cookie missing BNWeb.CookieJar.Get\n\
jar none insecure TRUE\n\
jar none secure FALSE\n\
response http only FALSE\n\
a=1; Path=/; Domain=example.com; Max-Age=60; HttpOnly; SameSite=Lax\n\
response secure on cleartext TRUE\n\
scraper hello\n\
scraper missing BNWeb.Scraper.Text\n";

#[test]
fn string_results_cross_the_c_abi_alike_on_both_backends() {
    let source = workspace_root().join(PROGRAM);
    let interpreted = run(bni().arg("run").arg(&source), None, PROCESS_TIMEOUT).expect("run bni");
    assert_eq!(
        String::from_utf8_lossy(&interpreted.stdout),
        EXPECTED,
        "bni"
    );
    let directory = TestDir::new("web-string-results").expect("directory");
    let artifact = compile_native(&source, &directory);
    let compiled = run(&mut Command::new(&artifact), None, PROCESS_TIMEOUT).expect("run artifact");
    assert_eq!(String::from_utf8_lossy(&compiled.stdout), EXPECTED, "bnc");
}

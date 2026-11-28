// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! A descriptor names the ABI version it needs. Version 0 is what this host
//! serves. A newer one is `BINDING_INVALID` on both backends, and the text
//! does not call version 0 stable.

use std::fs;
use std::time::Duration;

use super::support::{TestDir, bnc, bni, run};

const PROGRAM: &str = "IMPORT BNWeb AS Web\nFUNCTION Start() AS VOID\nEND FUNCTION\n";
const TOOL_TIMEOUT: Duration = Duration::from_secs(60);

fn program_with_abi(label: &str, abi: u32) -> TestDir {
    let directory = TestDir::new(label).expect("create a test directory");
    let library = directory.join("modules/bn");
    fs::create_dir_all(&library).expect("create the library directory");
    for entry in fs::read_dir("modules/bn").expect("read modules/bn") {
        let path = entry.expect("library entry").path();
        if path.extension().is_some_and(|extension| extension == "bn") {
            let name = path.file_name().expect("a module file name");
            fs::copy(&path, library.join(name)).expect("copy a library module");
        }
    }
    fs::write(library.join("BNWeb.bn"), "EXPORT CLASS Web\nEND CLASS\n")
        .expect("write mock BNWeb.bn");
    fs::write(directory.join("main.bn"), PROGRAM).expect("write the program");
    fs::write(
        library.join("BNWeb.binding"),
        format!("binding\t1\nabi\t{abi}\narchive\tbn_web\n"),
    )
    .expect("write the descriptor");
    directory
}

fn stderr_of(directory: &TestDir, backend: &str) -> (i32, String) {
    let entry = directory.join("main.bn");
    let mut command = if backend == "bni" {
        let mut command = bni();
        command.arg("check").arg(&entry);
        command
    } else {
        let mut command = bnc();
        command.arg(&entry).arg("-o").arg(directory.join("program"));
        command
    };
    let mut output = run(command.current_dir(directory.path()), None, TOOL_TIMEOUT)
        .unwrap_or_else(|error| panic!("run {backend}: {error}"));
    output.accept_expected_status();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    let code = output.status.code().unwrap_or(-1);
    (code, stderr)
}

#[test]
fn bnlog_binding_states_abi_0() {
    let text = fs::read_to_string("libraries/bn_distribution/fixtures/abi_c.binding")
        .expect("read abi_c.binding");
    assert!(
        text.lines().any(|line| line == "abi\t0"),
        "abi_c.binding has no abi 0 record"
    );
}

#[test]
fn a_newer_abi_is_refused_on_both_backends_without_calling_0_stable() {
    let directory = program_with_abi("abi-newer", 1);
    for backend in ["bni", "bnc"] {
        let (code, stderr) = stderr_of(&directory, backend);
        assert_eq!(code, 1, "{backend}: {stderr}");
        assert!(stderr.contains("BINDING_INVALID"), "{backend}: {stderr}");
        assert!(
            stderr.contains('1') && stderr.contains('0'),
            "{backend} should name both versions: {stderr}"
        );
        assert!(
            !stderr.to_ascii_lowercase().contains("stable"),
            "{backend} calls version 0 stable: {stderr}"
        );
    }
}

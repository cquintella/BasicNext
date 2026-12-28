// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Programs that stop inside a library written in Basic Next, `BNProbe`: a
//! `modules/bn` folder beside the program holds it, the first root the module
//! search finds. The interpreter and both builds of the compiler give the same
//! report.

#![allow(
    clippy::panic,
    reason = "failed prerequisites and commands fail an integration test"
)]

use std::fs;
use std::process::Command;
use std::time::Duration;

use crate::support::{TestDir, bnc, bni, run};

const TOOL_TIMEOUT: Duration = Duration::from_secs(60);
const BINDING: &str = "binding\t2\narchive\tbn_probe\n";

/// The text of the library `BNProbe`.
pub struct Library(pub &'static str);

/// What the report of a stop says.
pub struct Stop<'a> {
    pub diagnostic: &'a str,
    /// `main.bn:<line>:<column>`.
    pub place: &'a str,
    /// The text after the caret.
    pub label: &'a str,
}

impl Library {
    /// Runs `program` in the three modes. Each prints `before`, stops with
    /// status 1 and reports `stop`, without a word about the library's file; the
    /// reports are equal.
    pub fn assert_stop(&self, name: &str, program: &str, stop: &Stop<'_>) {
        self.assert_report(name, program, stop, 1, "before\n");
    }

    /// Checks diagnostics from a program that can continue after the stop.
    pub fn assert_report(
        &self,
        name: &str,
        program: &str,
        stop: &Stop<'_>,
        status: i32,
        expected_stdout: &str,
    ) {
        let directory = TestDir::new(name).expect("create a test directory");
        let library = directory.join("modules/bn");
        fs::create_dir_all(&library).expect("create the library folder");
        fs::write(library.join("BNProbe.bn"), self.0).expect("write the library");
        fs::write(library.join("BNProbe.binding"), BINDING).expect("write the binding");
        fs::write(directory.join("main.bn"), program).expect("write the program");

        let mut on_bni = bni();
        on_bni.args(["run", "main.bn"]);
        let build = |name: &str, options: &[&str]| {
            let artifact = directory.join(format!("{name}{}", std::env::consts::EXE_SUFFIX));
            let mut compiler = bnc();
            compiler
                .args(options)
                .args(["main.bn", "-o"])
                .arg(&artifact)
                .current_dir(directory.path());
            let built = run(&mut compiler, None, TOOL_TIMEOUT).expect("run bnc");
            assert!(
                built.status.success(),
                "bnc {name}: {}",
                String::from_utf8_lossy(&built.stderr)
            );
            Command::new(artifact)
        };
        let modes = [
            ("bni", on_bni),
            ("bnc static", build("static", &[])),
            ("bnc dynamic", build("dynamic", &["--dynamic-libraries"])),
        ];
        let Stop {
            diagnostic,
            place,
            label,
        } = stop;
        let reports = modes.map(|(mode, mut command)| {
            let mut output = run(command.current_dir(directory.path()), None, TOOL_TIMEOUT)
                .unwrap_or_else(|error| panic!("run {mode}: {error}"));
            output.accept_expected_status();
            let report = String::from_utf8_lossy(&output.stderr).into_owned();
            assert_eq!(output.status.code(), Some(status), "{mode}: {report}");
            let stdout = String::from_utf8_lossy(&output.stdout).replace("\r\n", "\n");
            assert_eq!(stdout, expected_stdout, "{mode}");
            assert!(
                report.starts_with(&format!("error[{diagnostic}]")),
                "{mode}: {report}"
            );
            assert!(report.contains(place), "{mode}, not at {place}: {report}");
            assert!(report.contains(label), "{mode}, not {label:?}: {report}");
            assert!(!report.contains("BNProbe.bn"), "{mode}: {report}");
            (mode, report)
        });
        let [(_, interpreted), compiled @ ..] = reports;
        for (mode, report) in compiled {
            assert_eq!(report, interpreted, "{mode} and bni");
        }
    }
}

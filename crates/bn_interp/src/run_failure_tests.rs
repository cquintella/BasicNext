// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

use super::RunFailures;
use crate::runtime_error;
use crate::task_output::TaskOutput;
use bn_diag::DiagId;

/// What `output` holds, as one text.
fn written(output: &TaskOutput) -> String {
    output
        .take()
        .parts
        .into_iter()
        .map(|(_, bytes)| String::from_utf8_lossy(&bytes).into_owned())
        .collect()
}

#[test]
fn a_diagnostic_of_the_program_ends_the_run_only() {
    let failures = RunFailures::default();
    let output = TaskOutput::default();
    let diagnostic = runtime_error(
        DiagId::INVALID_DATE,
        "x is not a valid DATE",
        bn_source::Span::unknown(),
    );
    let cause = failures.end_run(diagnostic, &output);
    assert_eq!(cause, "INVALID_DATE: Invalid date: x is not a valid DATE");
    assert_eq!(
        written(&output),
        format!("error[{}\n", cause.replacen(": ", "]: ", 1))
    );
    assert!(failures.check_program().is_ok());
}

#[test]
fn a_failure_of_the_runtime_ends_the_program_once() {
    let failures = RunFailures::default();
    let output = TaskOutput::default();
    let shared = failures.clone();
    for detail in ["first", "second"] {
        let broken = runtime_error(
            DiagId::LIBRARY_CONTRACT_BROKEN,
            detail,
            bn_source::Span::unknown(),
        );
        let cause = shared.end_run(broken, &output);
        assert!(cause.starts_with("LIBRARY_CONTRACT_BROKEN: "), "{cause}");
    }
    assert_eq!(written(&output), "", "the program reports it");
    let ended = failures.check_program().expect_err("the program ends");
    assert_eq!(&*ended.message, "first");
    assert!(failures.check_program().is_ok(), "reported once");
}

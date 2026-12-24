//! What a program sees when the body of a `HOST.Net` entry panics.

use super::{OnPanic, failed, guarded};
use crate::net::error::{Failure, NetError};

#[test]
fn a_panic_is_an_error_of_the_operation_and_not_the_one_before_it() {
    failed(&NetError::new("HOST.Net.Ping", "ping", Failure::Closed));
    let status = guarded(OnPanic::Fail("member.addresses.count", -2), || {
        panic!("a defect of the runtime")
    });
    assert_eq!(status, -2, "the failure status of the entry");
    let (code, operation, message, cause) = crate::take_error_report();
    assert_eq!(code, bn_types::error_codes::net::UNAVAILABLE);
    assert_eq!(operation, "HOST.Net.Addresses.Count");
    assert!(message.contains("finish the operation"), "{message}");
    assert!(
        cause.contains("the runtime failed inside the operation"),
        "{cause}"
    );
    assert!(!cause.contains("defect"), "the panic text stays out");
}

#[test]
fn an_entry_that_cannot_fail_ends_the_program_with_a_diagnostic() {
    const CHILD: &str = "BN_NET_PANIC_CHILD";
    if std::env::var_os(CHILD).is_some() {
        let answer = guarded(OnPanic::End, || panic!("a defect of the runtime"));
        unreachable!("answered {answer}");
    }
    let output = std::process::Command::new(std::env::current_exe().expect("test executable"))
        .arg("--exact")
        .arg("net_abi::panic_tests::an_entry_that_cannot_fail_ends_the_program_with_a_diagnostic")
        .env(CHILD, "1")
        .output()
        .expect("spawn child");
    assert_eq!(output.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("the runtime failed inside HOST.Net"),
        "{stderr}"
    );
}

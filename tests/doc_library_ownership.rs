//! Active core specification clauses leave network policy and column copies to their modules.

#![allow(
    clippy::panic,
    reason = "a test reports an unreadable document by panicking"
)]

use std::fs;

#[allow(
    clippy::expect_used,
    clippy::panic,
    clippy::let_underscore_must_use,
    clippy::string_slice,
    unreachable_pub,
    reason = "shared integration-test support uses these lints' test exceptions"
)]
mod support;

const SPEC: &str = "language/0.7/0.7.md";
const HOST_NET: &str = "language/0.7/host-net.md";

/// A document of the tree the gate reads (see `support::gate_root`).
fn document(path: &str) -> String {
    fs::read_to_string(support::gate_root().join(path))
        .unwrap_or_else(|error| panic!("read {path}: {error}"))
}

#[test]
fn active_core_text_leaves_web_admission_policy_to_the_module() {
    let spec = document(SPEC);
    let host_net = document(HOST_NET);
    let (current, _) = spec
        .split_once("\n## History\n")
        .expect("the specification separates active rules from history");
    for (path, text) in [(SPEC, current), (HOST_NET, host_net.as_str())] {
        for (index, line) in text.lines().enumerate() {
            for policy in [
                "EgressPolicy",
                "RequestWithPolicy",
                "trusted-proxy provenance",
                "filtering, ACL",
            ] {
                assert!(
                    !line.contains(policy),
                    "gate rule DOC-WEB-ADMISSION: {path}:{}: web module admission policy in core text: {line}",
                    index + 1
                );
            }
        }
    }
}

#[test]
fn core_text_does_not_define_bndata_column_copy_signatures() {
    assert!(
        !document(SPEC).contains("Regions that `BNData` hands to the caller"),
        "gate rule DOC-BNDATA-SIGNATURES: {SPEC}: the caller supplies the destination of a column copy"
    );
}

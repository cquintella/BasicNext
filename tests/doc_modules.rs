//! The core checkout documents module discovery independently of provider shipments.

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

const MODULES: &str = "modules/README.md";
const SPEC: &str = "language/0.7/0.7.md";

/// A document of the tree the gate reads (see `support::gate_root`).
fn document(path: &str) -> String {
    fs::read_to_string(support::gate_root().join(path))
        .unwrap_or_else(|error| panic!("read {path}: {error}"))
}

#[test]
fn core_module_instructions_describe_separate_distribution() {
    let modules = document(MODULES);
    for obsolete in ["still shipped by this", "source-only", "source `.bn` only"] {
        assert!(
            !modules.contains(obsolete),
            "gate rule DOC-MODULE-DISTRIBUTION: {MODULES}: obsolete module distribution claim: {obsolete}"
        );
    }
    for required in ["BN_HOME", "share/bn/modules/bn", ".binding", "provider"] {
        assert!(
            modules.contains(required),
            "gate rule DOC-MODULE-DISTRIBUTION: {MODULES}: missing module discovery or provider detail: {required}"
        );
    }
}

#[test]
fn current_spec_leaves_module_discovery_to_its_dedicated_section() {
    let spec = document(SPEC);
    assert!(
        !spec.contains("working directory is not a standard-module overlay"),
        "gate rule DOC-MODULE-DISCOVERY: {SPEC}: standard-module discovery can use the working directory"
    );
    assert!(
        spec.contains("Module names and files (0.6.5)"),
        "gate rule DOC-MODULE-DISCOVERY: {SPEC}: missing module import order"
    );
}

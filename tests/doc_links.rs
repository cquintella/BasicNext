//! Checks local references in the ABI contract without fetching external URLs.

use std::path::Path;

#[path = "documentation/links.rs"]
mod links;

const ABI_CONTRACT: &str = "language/0.7/value-memory-abi.md";

#[test]
fn abi_contract_links_resolve_inside_the_core_checkout() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let missing =
        links::broken_links(root, Path::new(ABI_CONTRACT)).expect("read the core ABI contract");

    assert!(
        missing.is_empty(),
        "missing or external local link targets:\n{}",
        missing.join("\n")
    );
}

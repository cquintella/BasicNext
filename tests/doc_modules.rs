//! The core checkout documents module discovery independently of provider shipments.

const MODULES: &str = include_str!("../modules/README.md");
const SPEC: &str = include_str!("../language/0.7/0.7.md");

#[test]
fn core_module_instructions_describe_separate_distribution() {
    for obsolete in ["still shipped by this", "source-only", "source `.bn` only"] {
        assert!(
            !MODULES.contains(obsolete),
            "modules/README.md: obsolete module distribution claim: {obsolete}"
        );
    }
    for required in ["BN_HOME", "share/bn/modules/bn", ".binding", "provider"] {
        assert!(
            MODULES.contains(required),
            "modules/README.md: missing module discovery or provider detail: {required}"
        );
    }
}

#[test]
fn current_spec_leaves_module_discovery_to_its_dedicated_section() {
    assert!(
        !SPEC.contains("working directory is not a standard-module overlay"),
        "language/0.7/0.7.md: standard-module discovery can use the working directory"
    );
    assert!(
        SPEC.contains("Module names and files (0.6.5)"),
        "language/0.7/0.7.md: missing module import order"
    );
}

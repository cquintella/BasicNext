//! Active core specification clauses leave network policy and column copies to their modules.

const SPEC: &str = include_str!("../language/0.7/0.7.md");
const HOST_NET: &str = include_str!("../language/0.7/host-net.md");

#[test]
fn active_core_text_leaves_web_admission_policy_to_the_module() {
    let (current, _) = SPEC
        .split_once("\n## History\n")
        .expect("the specification separates active rules from history");
    for (path, text) in [
        ("language/0.7/0.7.md", current),
        ("language/0.7/host-net.md", HOST_NET),
    ] {
        for (index, line) in text.lines().enumerate() {
            for policy in [
                "EgressPolicy",
                "RequestWithPolicy",
                "trusted-proxy provenance",
                "filtering, ACL",
            ] {
                assert!(
                    !line.contains(policy),
                    "{path}:{}: web module admission policy in core text: {line}",
                    index + 1
                );
            }
        }
    }
}

#[test]
fn core_text_does_not_define_bndata_column_copy_signatures() {
    assert!(
        !SPEC.contains("Regions that `BNData` hands to the caller"),
        "language/0.7/0.7.md: the caller supplies the destination of a column copy"
    );
}

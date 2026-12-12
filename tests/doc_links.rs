//! Checks local references in the ABI contract without fetching external URLs.

use std::path::Path;

const CONTRACT_PATH: &str = "language/0.7/value-memory-abi.md";
const CONTRACT: &str = include_str!("../language/0.7/value-memory-abi.md");

#[test]
fn abi_contract_links_resolve_inside_the_core_checkout() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .canonicalize()
        .expect("canonical core checkout");
    let directory = root
        .join(CONTRACT_PATH)
        .parent()
        .expect("ABI contract directory")
        .to_path_buf();
    let mut missing = Vec::new();

    for (index, line) in CONTRACT.lines().enumerate() {
        for link in line.split("](").skip(1) {
            let (target, _) = link.split_once(')').expect("closing link delimiter");
            let file = target.split('#').next().expect("link destination");
            if file.is_empty() || file.starts_with("https://") || file.starts_with("http://") {
                continue;
            }
            if !directory
                .join(file)
                .canonicalize()
                .is_ok_and(|path| path.starts_with(&root) && path.is_file())
            {
                missing.push(format!("{CONTRACT_PATH}:{}: {target}", index + 1));
            }
        }
    }

    assert!(
        missing.is_empty(),
        "missing or external local link targets:\n{}",
        missing.join("\n")
    );
}

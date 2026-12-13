//! Checks a copy containing only public core documentation and its targets.

use std::{fs, io, path::Path};

#[path = "documentation/links.rs"]
mod links;
#[allow(
    clippy::expect_used,
    clippy::panic,
    clippy::let_underscore_must_use,
    clippy::string_slice,
    unreachable_pub,
    reason = "shared integration-test support uses these lints' test exceptions"
)]
mod support;

const CONTRACTS: &str = "language/0.7";
const INDEX: &str = "language/0.7/README.md";
const REQUIRED_TARGET: &str = "language/0.7/host-exec.md";

fn copy_file(from: &Path, to: &Path, path: &Path) -> io::Result<()> {
    if let Some(directory) = path.parent() {
        fs::create_dir_all(to.join(directory))?;
    }
    fs::copy(from.join(path), to.join(path))?;
    Ok(())
}

fn core_copy(to: &Path) -> io::Result<()> {
    let from = &support::gate_root();
    for entry in fs::read_dir(from.join(CONTRACTS))? {
        let entry = entry?;
        let name = Path::new(CONTRACTS).join(entry.file_name());
        copy_file(from, to, &name)?;
    }
    for path in [
        "crates/bn_ir/src/lib.rs",
        "modules/README.md",
        "tests/INDEX.md",
        "tests/codegen/compiler_capabilities.rs",
        "tests/compiler-capabilities.json",
    ] {
        copy_file(from, to, Path::new(path))?;
    }
    Ok(())
}

fn inspect_core(root: &Path) -> io::Result<Vec<String>> {
    let mut findings = links::broken_links(root, Path::new(INDEX))?;
    let mut contracts = Vec::new();
    for entry in fs::read_dir(root.join(CONTRACTS))? {
        let entry = entry?;
        let source = Path::new(CONTRACTS).join(entry.file_name());
        if source != Path::new(INDEX) && source.extension().is_some_and(|ext| ext == "md") {
            contracts.push(source);
        }
    }
    contracts.sort();
    for source in contracts {
        findings.extend(links::broken_links(root, &source)?);
    }
    Ok(findings)
}

#[test]
fn real_core_contracts_resolve_without_siblings() -> io::Result<()> {
    let core = support::TestDir::new("isolated-documentation")?;
    core_copy(core.path())?;

    let findings = inspect_core(core.path())?;
    assert!(
        findings.is_empty(),
        "gate rule DOC-ISOLATION: {}",
        findings.join("\n")
    );
    Ok(())
}

#[test]
fn a_sibling_cannot_supply_a_missing_core_contract() -> io::Result<()> {
    let scratch = support::TestDir::new("documentation-with-sibling")?;
    let core = scratch.join("core");
    let sibling = scratch.join("sibling");
    core_copy(&core)?;
    copy_file(&core, &sibling, Path::new(REQUIRED_TARGET))?;
    fs::remove_file(core.join(REQUIRED_TARGET))?;

    let findings = inspect_core(&core)?;
    assert!(
        findings.iter().any(|finding| {
            finding.starts_with("language/0.7/README.md:") && finding.ends_with(": host-exec.md")
        }),
        "expected its source and missing target, got {findings:?}"
    );
    Ok(())
}

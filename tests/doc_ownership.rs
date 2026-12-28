//! Mandatory checks for the ownership boundary of the public core documents.

use std::{
    fs, io,
    path::{Path, PathBuf},
};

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
const SPEC: &str = "language/0.7/0.7.md";
const TEMPORAL: &str = "language/0.7/temporal.md";
const ERROR: &str = "language/0.7/error.md";
const MODULES: &str = "modules/README.md";

/// Words of the CSV, conversion, column and inheritance rules of `BNData`, which
/// its own contract states.
const DATA_RULES: [&str; 8] = [
    "CSV",
    "ConvertToInteger",
    "ConvertToFloat",
    "AddIntegerColumn",
    "AddFloatColumn",
    "Add*Column",
    "NEW Data.DataFrame",
    "`EXTENDS Data.DataFrame`",
];

fn read_document(root: &Path, source: &Path) -> io::Result<String> {
    fs::read_to_string(root.join(source))
        .map_err(|error| io::Error::new(error.kind(), format!("{}: {error}", source.display())))
}

fn document_findings(source: &str, text: &str) -> Vec<String> {
    let mut findings = Vec::new();
    let mut historical = false;
    let mut example = false;

    for (index, line) in text.lines().enumerate() {
        let text = line.trim_start();
        let lowercase = text.to_ascii_lowercase();
        let reason = if [
            "bnstd/",
            "bnstd\\",
            "bnstandardlibs/",
            "bnstandardlibs\\",
            "github.com/cquintella/bnstd",
            "github.com/cquintella/bnstandardlibs",
        ]
        .iter()
        .any(|path| lowercase.contains(path))
        {
            Some("reference to a separate library checkout")
        } else if text.starts_with("```") {
            example = !example;
            None
        } else if example || historical {
            None
        } else if text == "## History" {
            historical = true;
            None
        } else {
            let duplicate = match source {
                TEMPORAL => text.contains("BNMath."),
                ERROR => [
                    "BNCrypto",
                    "BNData",
                    "BNDispatch",
                    "BNJson",
                    "BNLog",
                    "BNMath",
                    "BNSqlite",
                    "BNString",
                    "BNWeb",
                    "error_codes.rs",
                    "CSV",
                ]
                .iter()
                .any(|name| text.contains(name)),
                SPEC => {
                    text.contains("BNMath.VAL")
                        || text.starts_with("0.2 adds `VAL`")
                        || DATA_RULES.iter().any(|rule| text.contains(rule))
                }
                _ => false,
            };
            duplicate.then_some("library API rule in the active core contract")
        };
        if let Some(reason) = reason {
            findings.push(format!("{source}:{}: {reason}: {line}", index + 1));
        }
    }
    findings
}

fn core_documents(root: &Path) -> io::Result<Vec<PathBuf>> {
    let mut paths = vec![
        PathBuf::from("README.md"),
        PathBuf::from("language/0.7/README.md"),
        PathBuf::from(SPEC),
        PathBuf::from(TEMPORAL),
        PathBuf::from(ERROR),
        PathBuf::from(MODULES),
        PathBuf::from("man/bni.1"),
        PathBuf::from("man/bnc.1"),
        PathBuf::from("man/bnr.1"),
    ];
    for entry in fs::read_dir(root.join(CONTRACTS))? {
        let entry = entry?;
        if entry.file_type()?.is_file() {
            paths.push(Path::new(CONTRACTS).join(entry.file_name()));
        }
    }
    paths.sort();
    paths.dedup();
    Ok(paths)
}

fn gate_findings(root: &Path) -> io::Result<Vec<String>> {
    let mut findings = Vec::new();
    for path in core_documents(root)? {
        let source = path.to_string_lossy().replace('\\', "/");
        findings.extend(document_findings(&source, &read_document(root, &path)?));
    }
    Ok(findings)
}

#[test]
fn current_core_documentation_respects_its_ownership_boundary() -> io::Result<()> {
    let findings = gate_findings(&support::gate_root())?;
    assert!(
        findings.is_empty(),
        "gate rule DOC-OWNERSHIP: {}",
        findings.join("\n")
    );
    Ok(())
}

#[test]
fn history_and_examples_are_allowed() -> io::Result<()> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let spec = read_document(root, Path::new(SPEC))?;
    let document = format!(
        "```basic\nIMPORT BNMath AS Math\nPRINT BNMath.VAL(\"1\")\n```\n{spec}\nBNMath.VAL was the old spelling.\n"
    );
    let findings = document_findings(SPEC, &document);

    assert!(
        findings
            .iter()
            .all(|finding| !finding.contains("BNMath.VAL")),
        "{findings:?}"
    );
    Ok(())
}

#[test]
fn restored_library_rule_reports_its_source_line() -> io::Result<()> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let temporal = read_document(root, Path::new(TEMPORAL))?;
    let document = format!(
        "{temporal}\n| `BNMath.TODATE(timestamp)` | UTC `DATE`. Outside the years 0001 through 9999: `FORMAT_OUT_OF_RANGE`. |\n"
    );
    let findings = document_findings(TEMPORAL, &document);
    let line = document.lines().count();

    assert_eq!(findings.len(), 1, "{findings:?}");
    assert!(
        findings
            .first()
            .is_some_and(|finding| finding.starts_with(&format!("{TEMPORAL}:{line}:"))),
        "{findings:?}"
    );
    Ok(())
}

#[test]
fn a_restored_data_rule_is_reported() -> io::Result<()> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let spec = read_document(root, Path::new(SPEC))?;
    for rule in DATA_RULES {
        let document = format!("{rule} is a rule.\n{spec}");
        let findings = document_findings(SPEC, &document);
        assert_eq!(findings.len(), 1, "{rule}: {findings:?}");
        assert!(
            findings
                .first()
                .is_some_and(|finding| finding.starts_with(&format!("{SPEC}:1:"))),
            "{findings:?}"
        );
    }
    Ok(())
}

#[test]
fn sibling_reference_is_reported() -> io::Result<()> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let modules = read_document(root, Path::new(MODULES))?;
    let document = format!("{modules}\nSee ../../{}/modules/bn.\n", "bnstd");
    let findings = document_findings(MODULES, &document);
    let line = document.lines().count();

    assert_eq!(findings.len(), 1, "{findings:?}");
    assert!(
        findings
            .first()
            .is_some_and(|finding| finding.starts_with(&format!("{MODULES}:{line}:"))),
        "{findings:?}"
    );
    Ok(())
}

#[test]
fn absent_input_fails_closed() -> io::Result<()> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let scratch = support::TestDir::new("core-ownership-missing-document")?;
    for path in core_documents(root)? {
        if let Some(directory) = path.parent() {
            fs::create_dir_all(scratch.join(directory))?;
        }
        fs::copy(root.join(&path), scratch.join(&path))?;
    }
    fs::remove_file(scratch.join(TEMPORAL))?;

    let error = gate_findings(scratch.path()).expect_err("fail for a missing required document");
    assert_eq!(error.kind(), io::ErrorKind::NotFound);
    assert!(error.to_string().contains(TEMPORAL), "{error}");
    Ok(())
}

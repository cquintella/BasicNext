//! Validation of the C1–C6 evidence bindings of the gate inventory.
//!
//! Each finding starts with `<RULE-ID> <CASE>: `. A named test file that does
//! not exist is a binding that matches zero tests (a finding); a file that
//! exists but cannot be read is a checker failure (an error), never a pass.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs, io,
    path::Path,
};

use crate::{
    gate_discovery::test_functions,
    gate_inventory::{Binding, CASE_IDS, GateRow, RuleSite},
};

/// Whether a case with no binding is a finding.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Completeness {
    /// Every row needs all six cases.
    Required,
    /// Only the bindings present are checked; missing cases are reported elsewhere.
    Reported,
}

/// Checks evidence bindings against the `#[test]` functions of one tree.
pub struct EvidenceCheck<'root> {
    root: &'root Path,
    completeness: Completeness,
    /// File → its test functions; `None` when the file does not exist.
    tests: BTreeMap<String, Option<Vec<String>>>,
}

impl<'root> EvidenceCheck<'root> {
    pub fn new(root: &'root Path, completeness: Completeness) -> Self {
        Self {
            root,
            completeness,
            tests: BTreeMap::new(),
        }
    }

    pub fn findings(mut self, rows: &[GateRow]) -> io::Result<Vec<String>> {
        let mut findings = Vec::new();
        for row in rows
            .iter()
            .filter(|row| !matches!(row.site, RuleSite::Harness))
        {
            let mut bound = BTreeSet::new();
            for (case, binding) in row.evidence {
                if !bound.insert(*case) {
                    findings.push(format!("{} {case:?}: mapped more than once", row.id));
                }
                if let Some(problem) = self.problem(row, *binding)? {
                    findings.push(format!("{} {case:?}: {problem}", row.id));
                }
            }
            if self.completeness == Completeness::Required {
                for case in CASE_IDS.iter().filter(|case| !bound.contains(*case)) {
                    findings.push(format!("{} {case:?}: missing", row.id));
                }
            }
        }
        Ok(findings)
    }

    fn problem(&mut self, row: &GateRow, binding: Binding) -> io::Result<Option<String>> {
        let (file, test) = match (binding, row.site) {
            (Binding::RuleTest, RuleSite::RustTest(test)) => (row.owner, test),
            (Binding::RuleTest, _) => return Ok(Some("no rule test on this row".to_owned())),
            (Binding::Test { file, test }, _) => (file, test),
        };
        let matches = self
            .tests_of(file)?
            .is_some_and(|tests| tests.iter().any(|name| name == test));
        Ok((!matches).then(|| format!("matches zero tests: {file}::{test}")))
    }

    fn tests_of(&mut self, file: &str) -> io::Result<Option<&Vec<String>>> {
        if !self.tests.contains_key(file) {
            let path = self.root.join(file);
            let tests = if path.is_file() {
                let text = fs::read_to_string(&path)
                    .map_err(|error| io::Error::new(error.kind(), format!("{file}: {error}")))?;
                Some(test_functions(&text))
            } else {
                None
            };
            self.tests.insert(file.to_owned(), tests);
        }
        Ok(self.tests.get(file).and_then(Option::as_ref))
    }
}

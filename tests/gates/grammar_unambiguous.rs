// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Zero-ambiguity grammar gate: reads `language/0.7/0.7.ebnf` directly,
//! verifies zero nullable `{...}` repetitions, verifies targeted expressions,
//! and verifies every file in `tests/grammar/valid/` derives uniquely.

use std::{
    fs,
    path::{Path, PathBuf},
};

use bn_frontend::{lexer::lex, source::SourceFile};

use crate::grammar_checker::{
    cfg::{Cfg, Terminal},
    check_snippet,
    earley::{ParseCount, parse_count},
    ebnf::EbnfGrammar,
    load_normative_cfg, map_tokens,
};

const GRAMMAR_PATH: &str = "language/0.7/0.7.ebnf";

fn bn_files(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for entry in fs::read_dir(dir).expect("read grammar fixture directory") {
        let path = entry.expect("grammar fixture entry").path();
        if path.is_dir() {
            out.extend(bn_files(&path));
        } else if path.extension().is_some_and(|e| e == "bn") {
            out.push(path);
        }
    }
    out.sort();
    out
}

#[test]
fn every_valid_fixture_derives_uniquely_under_the_normative_grammar() {
    let root = crate::support::gate_root();
    let ebnf_path = root.join(GRAMMAR_PATH);
    assert!(
        ebnf_path.is_file(),
        "missing normative grammar input: {}",
        ebnf_path.display()
    );
    let (_, cfg) = load_normative_cfg(&root).unwrap_or_else(|error| {
        panic!("gate rule GRAMMAR-UNAMBIGUOUS: {GRAMMAR_PATH} failed to load: {error}")
    });
    assert!(
        cfg.nullable_repetitions.is_empty(),
        "gate rule GRAMMAR-UNAMBIGUOUS: {GRAMMAR_PATH} has nullable {{...}} repetitions: {:?}",
        cfg.nullable_repetitions
    );

    let mut findings = Vec::new();
    for (rule, snippet) in [
        ("expression", "NEW INTEGER[2]"),
        ("expression", "NEW INTEGER[2][0]"),
        ("expression", "NEW INTEGER"),
        ("expression", "(NEW INTEGER)[2]"),
        ("expression", "AWAIT(t, 1)"),
        ("expression", "AWAIT(t(1), 2)"),
        ("expression", "AWAIT(t, 1)(2)"),
        ("expression", "AWAIT(t, 1) + f(2)"),
        ("expression", "AWAIT(t, 1) AS BOOLEAN OR flag"),
        ("statement", "AWAIT(t, 1)\n"),
        ("expression", "ASYNC(f)"),
        ("expression", "ASYNC(f, 1) + ASYNC(g, 2)"),
        ("expression", "x IS INTEGER = TRUE"),
        ("expression", "TRUE = x IS INTEGER"),
    ] {
        match check_snippet(&cfg, rule, snippet) {
            Ok(ParseCount::Unique) => {}
            Ok(other) => findings.push(format!("{GRAMMAR_PATH} `{snippet}` ({rule}): {other:?}")),
            Err(error) => findings.push(format!("{GRAMMAR_PATH} `{snippet}` ({rule}): {error}")),
        }
    }

    let source_file = cfg.nt_ids["source-file"];
    let valid_dir = root.join("tests/grammar/valid");
    let files = bn_files(&valid_dir);
    assert!(
        !files.is_empty(),
        "missing valid grammar fixtures under {}",
        valid_dir.display()
    );
    for path in files {
        let rel = path
            .strip_prefix(&root)
            .expect("strip root")
            .to_string_lossy()
            .replace('\\', "/");
        let source = fs::read_to_string(&path).expect("read valid fixture");
        let file = SourceFile::new(&rel, &source);
        let tokens = lex(&file).expect("valid fixture lexes");
        match map_tokens(&cfg, &tokens) {
            Err(error) => findings.push(format!("{GRAMMAR_PATH} vs {rel}: {error}")),
            Ok(mapped) => match parse_count(&cfg, source_file, &mapped) {
                ParseCount::Unique => {}
                ParseCount::Ambiguous { witness } => {
                    findings.push(format!("{GRAMMAR_PATH} ambiguous on {rel}: {witness}"));
                }
                ParseCount::Rejected { furthest_token } => {
                    findings.push(format!(
                        "{GRAMMAR_PATH} rejected valid fixture {rel} near token {furthest_token}"
                    ));
                }
            },
        }
    }

    assert!(
        findings.is_empty(),
        "gate rule GRAMMAR-UNAMBIGUOUS: {GRAMMAR_PATH} failed uniqueness/conformance:\n{}",
        findings.join("\n")
    );
}

#[test]
fn a_planted_ambiguity_is_rejected_with_a_witness() {
    let grammar = EbnfGrammar::parse(
        r#"
        start = expr ;
        expr  = expr "+" expr | "a" ;
        "#,
    )
    .expect("parse synthetic ambiguous EBNF");
    let cfg = Cfg::from_ebnf(&grammar, "start", &[], &[]).expect("compile synthetic CFG");
    let a = cfg.term_ids[&Terminal::Literal("a".to_owned())];
    let plus = cfg.term_ids[&Terminal::Literal("+".to_owned())];
    let start = cfg.nt_ids["start"];
    let verdict = parse_count(&cfg, start, &[a, plus, a, plus, a]);
    assert!(
        matches!(verdict, ParseCount::Ambiguous { .. }),
        "planted ambiguity must report >= 2 derivations, got {verdict:?}"
    );
}

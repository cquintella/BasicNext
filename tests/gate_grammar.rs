// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Direct ISO 14977 EBNF parser, LALR(1) conflict analyzer, and Earley/SPPF
//! ambiguity checker for `basicnext/language/0.7/0.7.ebnf`.

#![allow(
    clippy::expect_used,
    clippy::panic,
    clippy::string_slice,
    clippy::let_underscore_must_use,
    unreachable_pub,
    reason = "integration tests and grammar analysis helpers"
)]

mod support;

#[path = "support/grammar_checker/mod.rs"]
mod grammar_checker;

use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Write as _,
    fs,
    path::{Path, PathBuf},
};

use bn_frontend::{lexer::lex, parser::parse, source::SourceFile};
use grammar_checker::{
    cfg::{Cfg, Terminal},
    check_snippet,
    earley::ParseCount,
    ebnf::EbnfGrammar,
    load_normative_cfg,
    lr::{ConflictKind, analyze_lalr1, search_conflict_witnesses},
    map_tokens,
};
use support::workspace_root;

#[test]
fn parses_normative_ebnf_and_computes_first_follow_and_lalr1() {
    let (ebnf, cfg) = load_normative_cfg(&workspace_root()).expect("load 0.7.ebnf");
    assert!(
        ebnf.rules.len() >= 80,
        "expected >= 80 rules in 0.7.ebnf, got {}",
        ebnf.rules.len()
    );
    assert!(
        cfg.nullable_repetitions.is_empty(),
        "unexpected nullable {{...}} repetitions: {:?}",
        cfg.nullable_repetitions
    );
    let source_file = cfg.nt_ids["source-file"];
    let expr = cfg.nt_ids["expression"];
    assert!(
        !cfg.first[expr].is_empty(),
        "FIRST(expression) must be non-empty"
    );
    assert!(
        !cfg.follow[expr].is_empty(),
        "FOLLOW(expression) must be non-empty"
    );
    let analysis = analyze_lalr1(&cfg, source_file);
    assert!(
        analysis.state_count > 100,
        "expected substantial LR(0) automaton, got {} states",
        analysis.state_count
    );
    assert!(
        !analysis.conflicts.is_empty(),
        "current 0.7.ebnf has known ambiguities and must report LALR(1) conflicts"
    );
}

#[test]
fn earley_checker_detects_planted_ambiguity_and_verifies_unambiguous_controls() {
    // Minimal synthetic EBNF verifying both ambiguous and unambiguous verdicts.
    let ambig = EbnfGrammar::parse(
        r#"
        start = expr ;
        expr  = expr "+" expr | "a" ;
        "#,
    )
    .expect("parse ambiguous EBNF");
    let ambig_cfg = Cfg::from_ebnf(&ambig, "start", &[], &[]).expect("compile ambiguous CFG");
    let a = ambig_cfg.term_ids[&Terminal::Literal("a".to_owned())];
    let plus = ambig_cfg.term_ids[&Terminal::Literal("+".to_owned())];
    let start = ambig_cfg.nt_ids["start"];
    assert_eq!(
        grammar_checker::earley::parse_count(&ambig_cfg, start, &[a, plus, a]),
        ParseCount::Unique,
        "a + a has one tree"
    );
    assert!(
        matches!(
            grammar_checker::earley::parse_count(&ambig_cfg, start, &[a, plus, a, plus, a]),
            ParseCount::Ambiguous { .. }
        ),
        "a + a + a must be ambiguous"
    );

    let unambig = EbnfGrammar::parse(
        r#"
        start = expr ;
        expr  = term { "+" term } ;
        term  = "a" ;
        "#,
    )
    .expect("parse unambiguous EBNF");
    let unambig_cfg = Cfg::from_ebnf(&unambig, "start", &[], &[]).expect("compile unambiguous CFG");
    let ua = unambig_cfg.term_ids[&Terminal::Literal("a".to_owned())];
    let uplus = unambig_cfg.term_ids[&Terminal::Literal("+".to_owned())];
    let ustart = unambig_cfg.nt_ids["start"];
    assert_eq!(
        grammar_checker::earley::parse_count(&unambig_cfg, ustart, &[ua, uplus, ua, uplus, ua]),
        ParseCount::Unique,
        "factored a + a + a must be unique"
    );
    let analysis = analyze_lalr1(&unambig_cfg, ustart);
    assert!(
        analysis.conflicts.is_empty(),
        "LL(1)/LALR(1) grammar must have 0 conflicts, got {:?}",
        analysis.conflicts
    );
}

#[test]
fn reproduces_known_ambiguity_witnesses_in_current_ebnf() {
    let (_, cfg) = load_normative_cfg(&workspace_root()).expect("load 0.7.ebnf");

    for (rule, snippet) in [
        ("expression", "NEW INTEGER[2]"),
        ("expression", "NEW INTEGER[2][0]"),
        ("expression", "NEW INTEGER"),
        ("expression", "NEW Box()"),
        ("expression", "(NEW INTEGER)[2]"),
        ("expression", "AWAIT(t, 1)"),
        ("expression", "AWAIT(t(1), 2)"),
        ("expression", "AWAIT(t, 1)(2)"),
        ("expression", "AWAIT(t, 1) + f(2)"),
        ("expression", "AWAIT(t, 1)[0](2)"),
        ("expression", "AWAIT(t, 1) AS INTEGER"),
        ("expression", "AWAIT(t, 1) AS BOOLEAN OR flag"),
        ("statement", "AWAIT(t, 1)\n"),
        ("expression", "ASYNC(f)"),
        ("expression", "ASYNC(f, 1)"),
        ("expression", "ASYNC(f, 1) + ASYNC(g, 2)"),
        ("expression", "x IS INTEGER = TRUE"),
        ("expression", "TRUE = x IS INTEGER"),
        ("expression", "x IS INTEGER <> FALSE"),
        ("expression", "(x IS INTEGER) AS STRING"),
        ("expression", "f IS (FUNCTION(INTEGER) AS INTEGER)"),
        ("expression", "f IS (FUNCTION(INTEGER) AS INTEGER) AS cb"),
        ("statement", "LET x AS INTEGER = 1\n"),
        ("statement", "LET r AS VOID OR Error = F()\n"),
        ("statement", "MakeBox().p = p\n"),
        (
            "source-file",
            "IMPORT HOST.Keyboard AS KB\nIMPORT HOST.NumProcs AS NP\nFUNCTION Start() AS VOID OR Error\nEND FUNCTION\n",
        ),
        (
            "statement",
            "LET f AS (FUNCTION(INTEGER) AS INTEGER) OR NULL = NULL\n",
        ),
        (
            "source-file",
            "FUNCTION Check(r AS VOID OR Error) AS VOID OR Error\n    RETURN r\nEND FUNCTION\n",
        ),
        (
            "source-file",
            "CLASS Child EXTENDS Base\n    PUBLIC FUNCTION CONSTRUCTOR()\n        SUPER()\n    END FUNCTION\n    PUBLIC FUNCTION DESTRUCTOR()\n    END FUNCTION\n    PUBLIC OVERRIDE FUNCTION Speak() AS STRING\n        RETURN SUPER.Speak()\n    END FUNCTION\nEND CLASS\n",
        ),
        (
            "source-file",
            "FUNCTION Combine(\n    a AS INTEGER,\n    // comment\n    b AS INTEGER\n) AS INTEGER\n    LET m AS INTEGER[2][2] = [\n        [1, 2],\n        /* row 2 */\n        [3, 4]\n    ]\n    RETURN (\n        a + b\n        + m[0][1]\n    )\nEND FUNCTION\n",
        ),
        (
            "source-file",
            "EXPORT CONST LIMIT AS INTEGER = 64 * 1024\nCONST DOUBLE AS INTEGER = LIMIT * 2\nFUNCTION Start() AS VOID\n    PRINT DOUBLE\nEND FUNCTION\n",
        ),
    ] {
        let count = check_snippet(&cfg, rule, snippet).expect("check snippet");
        assert_eq!(
            count,
            ParseCount::Unique,
            "expected `{snippet}` under `{rule}` to derive uniquely"
        );
    }

    for (rule, snippet) in [
        ("expression", "NEW INTEGER()"),
        ("expression", "AWAIT t(1)"),
        ("expression", "ASYNC f(1)"),
        ("expression", "ASYNC f(1) + ASYNC g(2) h(3)"),
        ("expression", "x IS INTEGER AS STRING"),
        ("expression", "x IS INTEGER IS BOOLEAN"),
        ("expression", "x IS NOT INTEGER AS n"),
        ("expression", "x IS WEAK Box"),
        ("expression", "(x)++"),
        ("expression", "++(x)"),
        ("expression", "x++.y"),
        ("expression", "SUPER"),
        ("expression", "SUPER + 1"),
        ("expression", "SUPER.Speak"),
        ("statement", "LET x AS INTEGER OR VOID = 1\n"),
        ("statement", "LET x AS VOID OR VOID = 1\n"),
        (
            "source-file",
            "CLASS Bad\n    PUBLIC r AS VOID OR Error\nEND CLASS\n",
        ),
    ] {
        let rejected = check_snippet(&cfg, rule, snippet).expect("check snippet");
        assert!(
            matches!(rejected, ParseCount::Rejected { .. }),
            "`{snippet}` under `{rule}` must be rejected by 0.7.ebnf, got {rejected:?}"
        );
    }
}

struct CorpusSweep {
    valid_unique: usize,
    valid_ambiguous: Vec<(String, String)>,
    valid_ebnf_rejected: Vec<(String, String)>,
    valid_parser_rejected: Vec<String>,
    invalid_parser_accepts_ebnf_rejects: Vec<String>,
    invalid_ebnf_accepts_parser_rejects: Vec<String>,
    invalid_ebnf_ambiguous: Vec<(String, String)>,
}

fn sweep_corpus(root: &Path, cfg: &Cfg, source_file: usize) -> CorpusSweep {
    let mut sweep = CorpusSweep {
        valid_unique: 0,
        valid_ambiguous: Vec::new(),
        valid_ebnf_rejected: Vec::new(),
        valid_parser_rejected: Vec::new(),
        invalid_parser_accepts_ebnf_rejects: Vec::new(),
        invalid_ebnf_accepts_parser_rejects: Vec::new(),
        invalid_ebnf_ambiguous: Vec::new(),
    };
    for path in bn_files(&root.join("tests/grammar/valid")) {
        let rel = path
            .strip_prefix(root)
            .expect("strip root")
            .to_string_lossy()
            .replace('\\', "/");
        let src = fs::read_to_string(&path).expect("read valid fixture");
        let sf = SourceFile::new(&rel, &src);
        let tokens = lex(&sf).expect("valid fixture lexes");
        if parse(&tokens).is_err() {
            sweep.valid_parser_rejected.push(rel.clone());
        }
        match map_tokens(cfg, &tokens) {
            Err(err) => sweep.valid_ebnf_rejected.push((rel, err)),
            Ok(mapped) => match grammar_checker::earley::parse_count(cfg, source_file, &mapped) {
                ParseCount::Unique => sweep.valid_unique += 1,
                ParseCount::Ambiguous { witness } => sweep.valid_ambiguous.push((rel, witness)),
                ParseCount::Rejected { furthest_token } => {
                    let at = tokens.get(furthest_token).map_or_else(
                        || "EOF".to_owned(),
                        |t| format!("{:?}@{:?}", t.kind, t.span),
                    );
                    sweep
                        .valid_ebnf_rejected
                        .push((rel, format!("rejected near token {furthest_token}: {at}")));
                }
            },
        }
    }
    for path in bn_files(&root.join("tests/grammar/invalid")) {
        let rel = path
            .strip_prefix(root)
            .expect("strip root")
            .to_string_lossy()
            .replace('\\', "/");
        let src = fs::read_to_string(&path).expect("read invalid fixture");
        let sf = SourceFile::new(&rel, &src);
        let Ok(tokens) = lex(&sf) else { continue };
        let parser_ok = parse(&tokens).is_ok();
        let ebnf_res = map_tokens(cfg, &tokens)
            .ok()
            .map(|mapped| grammar_checker::earley::parse_count(cfg, source_file, &mapped));
        match (parser_ok, ebnf_res) {
            (true, Some(ParseCount::Rejected { .. }) | None) => {
                sweep.invalid_parser_accepts_ebnf_rejects.push(rel);
            }
            (false, Some(ParseCount::Unique)) => {
                sweep.invalid_ebnf_accepts_parser_rejects.push(rel);
            }
            (false, Some(ParseCount::Ambiguous { witness })) => {
                sweep
                    .invalid_ebnf_accepts_parser_rejects
                    .push(format!("{rel} (ambiguous: {witness})"));
            }
            (true, Some(ParseCount::Ambiguous { witness })) => {
                sweep.invalid_ebnf_ambiguous.push((rel, witness));
            }
            _ => {}
        }
    }
    sweep
}

fn format_report(
    cfg: &Cfg,
    analysis: &grammar_checker::lr::LrAnalysis,
    auto_witnesses: &[grammar_checker::lr::AmbiguityWitness],
    sweep: &CorpusSweep,
) -> String {
    let mut by_family: BTreeMap<Vec<String>, BTreeSet<String>> = BTreeMap::new();
    let mut sr_count = 0usize;
    let mut rr_count = 0usize;
    for conflict in &analysis.conflicts {
        match conflict.kind {
            ConflictKind::ShiftReduce { .. } => sr_count += 1,
            ConflictKind::ReduceReduce { .. } => rr_count += 1,
        }
        let key: Vec<String> = conflict.origin_rules.iter().cloned().collect();
        by_family
            .entry(key)
            .or_default()
            .insert(cfg.term_label(conflict.lookahead));
    }
    let mut report = String::new();
    let _ = writeln!(report, "# Automated 0.7.ebnf Inventory Report\n");
    let _ = writeln!(
        report,
        "- LR(0) states: {}\n- LALR(1) conflicts: {} ({} shift/reduce, {} reduce/reduce)\n- Conflict families: {}\n",
        analysis.state_count,
        analysis.conflicts.len(),
        sr_count,
        rr_count,
        by_family.len()
    );
    let _ = writeln!(report, "## LALR(1) conflict families\n");
    for (rules, lookaheads) in &by_family {
        let la: Vec<&str> = lookaheads.iter().map(String::as_str).collect();
        let _ = writeln!(report, "- `{}` on [{}]", rules.join(", "), la.join(", "));
    }
    let _ = writeln!(
        report,
        "\n## Automated conflict-guided witnesses ({})\n",
        auto_witnesses.len()
    );
    for w in auto_witnesses {
        let rules: Vec<&str> = w.origin_rules.iter().map(String::as_str).collect();
        let _ = writeln!(report, "- `{}`: {}", rules.join(", "), w.detail);
    }
    let _ = writeln!(
        report,
        "\n## Valid corpus sweep (`tests/grammar/valid`)\n- Unique: {}\n- Ambiguous: {}\n- EBNF-rejected: {}\n- Parser-rejected: {}\n",
        sweep.valid_unique,
        sweep.valid_ambiguous.len(),
        sweep.valid_ebnf_rejected.len(),
        sweep.valid_parser_rejected.len()
    );
    for (file, detail) in &sweep.valid_ambiguous {
        let _ = writeln!(report, "- AMBIGUOUS `{file}`: {detail}");
    }
    for (file, detail) in &sweep.valid_ebnf_rejected {
        let _ = writeln!(report, "- EBNF-REJECTED `{file}`: {detail}");
    }
    for file in &sweep.valid_parser_rejected {
        let _ = writeln!(report, "- PARSER-REJECTED `{file}`");
    }
    let _ = writeln!(
        report,
        "\n## Invalid corpus EBNF-vs-parser divergences (`tests/grammar/invalid`)\n"
    );
    for file in &sweep.invalid_parser_accepts_ebnf_rejects {
        let _ = writeln!(report, "- PARSER-ACCEPTS / EBNF-REJECTS `{file}`");
    }
    for file in &sweep.invalid_ebnf_accepts_parser_rejects {
        let _ = writeln!(report, "- EBNF-ACCEPTS / PARSER-REJECTS `{file}`");
    }
    for (file, detail) in &sweep.invalid_ebnf_ambiguous {
        let _ = writeln!(report, "- BOTH-ACCEPT / EBNF-AMBIGUOUS `{file}`: {detail}");
    }
    report
}

#[test]
fn grammar_inventory_report() {
    let root = workspace_root();
    let (_, cfg) = load_normative_cfg(&root).expect("load 0.7.ebnf");
    let source_file = cfg.nt_ids["source-file"];
    let analysis = analyze_lalr1(&cfg, source_file);
    let auto_witnesses = search_conflict_witnesses(&cfg, source_file, &analysis);
    let sweep = sweep_corpus(&root, &cfg, source_file);

    if let Ok(out_path) = std::env::var("BN_GRAMMAR_REPORT") {
        let mut report = format_report(&cfg, &analysis, &auto_witnesses, &sweep);
        if let Ok(extra) = std::env::var("BN_GRAMMAR_EXTRA_DIRS") {
            let _ = writeln!(report, "\n## Extra directory sweep\n");
            for dir in extra.split(':').filter(|s| !s.is_empty()) {
                let mut ok = 0usize;
                let mut ambig = Vec::new();
                let mut rej = Vec::new();
                for path in bn_files(Path::new(dir)) {
                    let label = path.to_string_lossy().replace('\\', "/");
                    let src = fs::read_to_string(&path).expect("read extra bn");
                    let sf = SourceFile::new(&label, &src);
                    let Ok(tokens) = lex(&sf) else { continue };
                    if parse(&tokens).is_err() {
                        continue;
                    }
                    match map_tokens(&cfg, &tokens) {
                        Err(err) => rej.push((label, err)),
                        Ok(mapped) => {
                            match grammar_checker::earley::parse_count(&cfg, source_file, &mapped) {
                                ParseCount::Unique => ok += 1,
                                ParseCount::Ambiguous { witness } => ambig.push((label, witness)),
                                ParseCount::Rejected { furthest_token } => {
                                    let at = tokens.get(furthest_token).map_or_else(
                                        || "EOF".to_owned(),
                                        |t| format!("{:?}@{:?}", t.kind, t.span),
                                    );
                                    rej.push((
                                        label,
                                        format!("rejected near token {furthest_token}: {at}"),
                                    ));
                                }
                            }
                        }
                    }
                }
                let _ = writeln!(
                    report,
                    "### `{dir}`: unique={ok}, ambiguous={}, rejected={}",
                    ambig.len(),
                    rej.len()
                );
                for (f, w) in ambig {
                    let _ = writeln!(report, "- AMBIGUOUS `{f}`: {w}");
                }
                for (f, r) in rej {
                    let _ = writeln!(report, "- EBNF-REJECTED `{f}`: {r}");
                }
            }
        }
        fs::write(&out_path, report).expect("write BN_GRAMMAR_REPORT");
    }

    assert!(
        sweep.valid_ambiguous.is_empty(),
        "valid corpus files still ambiguous under 0.7.ebnf: {:?}",
        sweep.valid_ambiguous
    );
    assert!(
        sweep.valid_ebnf_rejected.is_empty(),
        "valid corpus files rejected by 0.7.ebnf: {:?}",
        sweep.valid_ebnf_rejected
    );
    assert!(
        sweep.valid_unique >= 240,
        "expected >= 240 valid corpus files to derive uniquely, got {}",
        sweep.valid_unique
    );
    assert!(
        sweep.valid_parser_rejected.is_empty(),
        "valid corpus files rejected by parser: {:?}",
        sweep.valid_parser_rejected
    );
}

fn bn_files(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let Ok(entries) = fs::read_dir(dir) else {
        return out;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            out.extend(bn_files(&path));
        } else if path.extension().is_some_and(|e| e == "bn") {
            out.push(path);
        }
    }
    out.sort();
    out
}

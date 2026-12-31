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
    fs,
};

use bn_frontend::{lexer::lex, parser::parse, source::SourceFile};
use grammar_checker::{
    cfg::{Cfg, Terminal},
    check_snippet, earley,
    earley::ParseCount,
    ebnf::{EbnfExpr, EbnfGrammar},
    load_normative_cfg,
    lr::{WitnessSearch, analyze_lalr1, search_conflict_witnesses},
    map_tokens,
    sentences::{bn_files, sentence_of_each_production, source_of},
};
use support::{bni, workspace_root};

const INVALID: &str = "tests/grammar/invalid";
const VALID: &str = "tests/grammar/valid";

/// Rules of the lexical grammar that no syntax rule names.
const LEXICAL_ROOTS: [&str; 4] = ["reserved-word", "line-comment", "block-comment", "newline"];

/// Token names that the lexer gives and the EBNF does not define as rules.
const TOKENS: [&str; 2] = ["EOF", "NEWLINE"];

/// Files of `INVALID` that only one of the two refuses as syntax. Semantic
/// analysis refuses the first two, and explains them better.
const PARSER_ACCEPTS: [&str; 2] = ["host-args-index-assignment.bn", "variable-length-vector.bn"];
/// The capital letter of a HOST capability is a rule of host.md.
const EBNF_ACCEPTS: [&str; 1] = ["host-capability-lowercase.bn"];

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
        "0.7.ebnf needs more than one token of lookahead in places, so the analyzer must \
         report LALR(1) conflicts; a conflict is not an ambiguity"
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
fn snippets_derive_uniquely_or_are_rejected_by_the_normative_ebnf() {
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

/// The witness search on a small grammar, all of whose conflicts it must try.
fn searched(source: &str) -> WitnessSearch {
    let grammar = EbnfGrammar::parse(source).expect("parse a small EBNF");
    let cfg = Cfg::from_ebnf(&grammar, "start", &[], &[]).expect("compile a small CFG");
    let start = cfg.nt_ids["start"];
    let analysis = analyze_lalr1(&cfg, start);
    let search = search_conflict_witnesses(&cfg, start, &analysis);
    assert!(!search.tried.is_empty(), "no conflict in {source}");
    assert!(search.tried.iter().all(|&tried| tried > 0), "{source}");
    search
}

#[test]
fn the_witness_search_finds_planted_ambiguities_and_clears_other_conflicts() {
    for ambiguous in [
        r#"start = expr EOF ; expr = expr "+" expr | "a" ;"#,
        r#"start = expr ; expr = expr "+" expr | "a" ;"#,
        r#"start = ( one | two ) EOF ; one = "a" ; two = "a" ;"#,
        r#"start = stmt EOF ; stmt = "if" stmt | "if" stmt "else" stmt | "s" ;"#,
        r#"start = "b" { stmt } "e" EOF ; stmt = "p" expr ";" ; expr = expr "-" expr | "n" ;"#,
    ] {
        assert!(!searched(ambiguous).witnesses.is_empty(), "{ambiguous}");
    }
    let two_tokens = r#"start = one "x" "y" EOF | two "x" "z" EOF ; one = "a" ; two = "a" ;"#;
    assert!(searched(two_tokens).witnesses.is_empty());
}

#[test]
fn no_conflict_of_the_normative_ebnf_is_an_ambiguity() {
    let (_, cfg) = load_normative_cfg(&workspace_root()).expect("load 0.7.ebnf");
    let start = cfg.nt_ids["source-file"];
    let analysis = analyze_lalr1(&cfg, start);
    let search = search_conflict_witnesses(&cfg, start, &analysis);
    for (conflict, tried) in analysis.conflicts.iter().zip(&search.tried) {
        assert!(*tried > 0, "no sentence reaches {conflict:?}");
    }
    let found: Vec<String> = search
        .witnesses
        .iter()
        .map(|w| format!("{:?}: {}", w.origin_rules, w.detail))
        .collect();
    assert!(found.is_empty(), "ambiguous: {found:#?}");
}

fn names(expression: &EbnfExpr, found: &mut BTreeSet<String>) {
    match expression {
        EbnfExpr::Alt(items) | EbnfExpr::Seq(items) => {
            for item in items {
                names(item, found);
            }
        }
        EbnfExpr::Opt(inner) | EbnfExpr::Rep(inner) => names(inner, found),
        EbnfExpr::Nonterminal(name) => {
            found.insert(name.clone());
        }
        EbnfExpr::Terminal(_) | EbnfExpr::Range(..) | EbnfExpr::Special(_) => {}
    }
}

#[test]
fn every_rule_of_the_normative_ebnf_is_reached_and_defined() {
    let (ebnf, _) = load_normative_cfg(&workspace_root()).expect("load 0.7.ebnf");
    let mut reached = BTreeSet::new();
    let mut undefined = BTreeSet::new();
    let mut pending: Vec<String> = ["source-file"]
        .iter()
        .chain(&LEXICAL_ROOTS)
        .map(|&name| name.to_owned())
        .collect();
    while let Some(name) = pending.pop() {
        let Some(&rule) = ebnf.by_name.get(&name) else {
            undefined.insert(name);
            continue;
        };
        if reached.insert(name) {
            let mut named = BTreeSet::new();
            names(&ebnf.rules[rule].expr, &mut named);
            pending.extend(named);
        }
    }
    assert_eq!(undefined, TOKENS.map(str::to_owned).into(), "undefined");
    let orphans: Vec<&String> = ebnf
        .by_name
        .keys()
        .filter(|&n| !reached.contains(n))
        .collect();
    assert!(orphans.is_empty(), "no rule names {orphans:?}");
}

/// A production without the numbers of its helper rules, which change with
/// every edit of the grammar.
fn stable_name(cfg: &Cfg, rule: usize) -> String {
    let mut name = String::new();
    let mut helper = false;
    for character in cfg.format_rule(rule).chars() {
        helper = character == '$' || (helper && character.is_ascii_alphanumeric());
        if !(helper && character.is_ascii_digit()) {
            name.push(character);
        }
    }
    name
}

/// Refusals of the parser that the EBNF does not state: rule and message.
const PARSER_REFUSES: &[(&str, &str)] = &[
    // ASYNC FUNCTION is to leave the language; no class has ever had one.
    ("async-method-declaration", "expected punctuation"),
    ("class-member", "expected punctuation"),
    // What a CONST without AS may infer.
    ("const-declaration", CONST_INFERENCE),
    ("simple-statement", CONST_INFERENCE),
    ("literal", CONST_LITERAL),
    ("special-float-literal", CONST_LITERAL),
    (
        "let-declaration",
        "initializer count must match binding count",
    ),
];
const CONST_INFERENCE: &str =
    "CONST inference supports only BOOLEAN, INTEGER, FLOAT, and STRING literals";
const CONST_LITERAL: &str = "CONST inference does not support this literal; use AS TYPE";

#[test]
fn the_parser_and_the_ebnf_agree_on_a_sentence_of_each_production() {
    let (_, cfg) = load_normative_cfg(&workspace_root()).expect("load 0.7.ebnf");
    let start = cfg.nt_ids["source-file"];
    let mut refused = BTreeSet::new();
    for (rule, sentence) in sentence_of_each_production(&cfg, start).iter().enumerate() {
        let name = cfg.format_rule(rule);
        let sentence = sentence
            .as_ref()
            .unwrap_or_else(|| panic!("no sentence uses {name}"));
        let source = source_of(&cfg, sentence);
        assert_eq!(
            earley::parse_count(&cfg, start, sentence),
            ParseCount::Unique,
            "{name}: {source}"
        );
        let tokens = lex(&SourceFile::new("sentence.bn", &source)).expect("a sentence lexes");
        let read = map_tokens(&cfg, &tokens).expect("terminals of the EBNF");
        assert_eq!(&read, sentence, "{name}: {source}");
        if let Err(diagnostic) = parse(&tokens) {
            refused.insert((
                cfg.rules[rule].origin.clone(),
                diagnostic.message.into_string(),
            ));
        }
    }
    let known: BTreeSet<(String, String)> = PARSER_REFUSES
        .iter()
        .map(|&(rule, message)| (rule.to_owned(), message.to_owned()))
        .collect();
    assert_eq!(refused, known, "the parser refuses what the EBNF derives");
}

/// Productions that no file of `VALID` uses, by reason.
const NOT_IN_VALID: &[(&str, &[&str])] = &[
    (
        "ASYNC FUNCTION in a class: the parser refuses it",
        &[
            "async-method-declaration -> \"ASYNC\" \"FUNCTION\" function-signature-body",
            "class-member$grp -> async-method-declaration",
        ],
    ),
    (
        "a fixture is one file, and these need a module of the program",
        &[
            "import-declaration$opt -> \"EXPORT\"",
            "module-import-path$item -> \".\" identifier",
            "module-import-path$rep -> module-import-path$rep module-import-path$item",
        ],
    ),
    (
        "a class of a native library",
        &["base-class-type -> host-capability-expression"],
    ),
    (
        "no HOST capability has a second name",
        &[
            "host-import-path$item -> \".\" identifier",
            "host-import-path$rep -> host-import-path$rep host-import-path$item",
        ],
    ),
    (
        "suffixes of NEW of a number, and a cast before a call: no program of use is known",
        &[
            "bare-new-first-suffix -> cast-suffix",
            "bare-new-first-suffix -> member-suffix",
            "call-expression -> bare-new-expression bare-new-first-suffix call-expression$rep call-suffix call-expression$rep",
            "call-expression$item -> cast-suffix",
            "call-expression$item -> index-suffix",
            "call-expression$item -> member-suffix",
            "call-expression$item -> postfix-suffix",
            "call-expression$rep -> call-expression$rep call-expression$item",
            "call-expression$rep -> ε",
            "postfix-expression$item -> postfix-suffix",
            "postfix-expression$opt -> bare-new-first-suffix postfix-expression$rep",
            "postfix-expression$rep -> postfix-expression$rep postfix-expression$item",
            "postfix-expression$rep -> ε",
        ],
    ),
];

#[test]
fn the_valid_fixtures_use_every_production() {
    let root = workspace_root();
    let (_, cfg) = load_normative_cfg(&root).expect("load 0.7.ebnf");
    let start = cfg.nt_ids["source-file"];
    let mut used = BTreeSet::new();
    for path in bn_files(&root.join(VALID)) {
        let source = fs::read_to_string(&path).expect("read a valid fixture");
        let tokens = lex(&SourceFile::new("valid.bn", &source)).expect("a valid fixture lexes");
        let read = map_tokens(&cfg, &tokens).expect("terminals of the EBNF");
        used.extend(earley::parse(&cfg, start, &read).1);
    }
    let unused: BTreeSet<String> = (0..cfg.rules.len())
        .filter(|rule| !used.contains(rule))
        .map(|rule| stable_name(&cfg, rule))
        .collect();
    let known: BTreeSet<String> = NOT_IN_VALID
        .iter()
        .flat_map(|(_, rules)| rules.iter().map(|&rule| rule.to_owned()))
        .collect();
    assert_eq!(unused, known, "productions without a valid fixture");
}

#[test]
fn the_parser_and_the_ebnf_refuse_the_same_invalid_fixtures() {
    let root = workspace_root();
    let (_, cfg) = load_normative_cfg(&root).expect("load 0.7.ebnf");
    let start = cfg.nt_ids["source-file"];
    let mut parser_accepts = BTreeSet::new();
    let mut ebnf_accepts = BTreeSet::new();
    for path in bn_files(&root.join(INVALID)) {
        let name = path.file_name().expect("file name").to_string_lossy();
        let source = fs::read_to_string(&path).expect("read an invalid fixture");
        // What the lexer refuses has no tokens to compare; its code is checked
        // with the others.
        let Ok(tokens) = lex(&SourceFile::new(&*name, &source)) else {
            continue;
        };
        let verdict = map_tokens(&cfg, &tokens)
            .map_or(ParseCount::Rejected { furthest_token: 0 }, |read| {
                earley::parse_count(&cfg, start, &read)
            });
        let derived = match verdict {
            ParseCount::Unique => true,
            ParseCount::Rejected { .. } => false,
            ParseCount::Ambiguous { witness } => panic!("{name} is ambiguous: {witness}"),
        };
        match (parse(&tokens).is_ok(), derived) {
            (true, false) => parser_accepts.insert(name.into_owned()),
            (false, true) => ebnf_accepts.insert(name.into_owned()),
            _ => continue,
        };
    }
    assert_eq!(parser_accepts, PARSER_ACCEPTS.map(str::to_owned).into());
    assert_eq!(ebnf_accepts, EBNF_ACCEPTS.map(str::to_owned).into());
}

#[test]
fn every_invalid_fixture_is_refused_with_its_code() {
    let directory = workspace_root().join(INVALID);
    let listed = fs::read_to_string(directory.join("codes.tsv")).expect("read the codes");
    let expected: BTreeMap<String, String> = listed
        .lines()
        .filter(|line| !line.starts_with('#'))
        .map(|line| line.split_once('\t').expect("file<TAB>code"))
        .map(|(file, code)| (file.to_owned(), code.to_owned()))
        .collect();
    let mut actual = BTreeMap::new();
    for path in bn_files(&directory) {
        let output = bni()
            .arg("check")
            .arg(&path)
            .output()
            .expect("run bni check");
        let report = String::from_utf8_lossy(&output.stderr).into_owned();
        let code = report
            .split_once("error[")
            .and_then(|(_, rest)| rest.split_once(']'))
            .filter(|_| !output.status.success())
            .map_or("accepted", |(code, _)| code);
        let name = path.file_name().expect("file name").to_string_lossy();
        actual.insert(name.into_owned(), code.to_owned());
    }
    assert_eq!(actual, expected, "refusals of {INVALID}");
}

// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! The help of an assignment to a parameter, which is constant (0.7.md,
//! "Parameter immutability and place mutation"), says what to write instead.

use bn_frontend::lexer::lex;
use bn_frontend::parser::parse;
use bn_frontend::semantic::analyze;
use bn_source::SourceFile;

const PAIR: &str = "STRUCT Pair\n    a AS INTEGER = 1\nEND STRUCT\n\n";

fn help(parameter: &str, statement: &str) -> (&'static str, String) {
    let text = format!(
        "{PAIR}FUNCTION F({parameter}) AS VOID\n    {statement}\nEND FUNCTION\n\n\
         FUNCTION Start() AS VOID\nEND FUNCTION\n"
    );
    let source = SourceFile::new("parameter-help.bn", &text);
    let program = parse(&lex(&source).expect("tokens")).expect("a program");
    let refused = analyze(&program).expect_err("a parameter is constant");
    let rendered = bn_diag::Catalog::embedded_global()
        .render(&refused.spec().expect("a structured diagnostic"))
        .expect("the text");
    (refused.code, rendered.help.expect("a help"))
}

#[test]
fn an_assignment_to_a_parameter_says_how_to_copy_it() {
    for (parameter, statement, copy) in [
        ("n AS INTEGER", "n = n + 1", "LET copy AS INT32 = n"),
        ("n AS INTEGER", "n += 1", "LET copy AS INT32 = n"),
        ("p AS Pair", "p.a = 2", "LET copy AS Pair = p"),
        ("v AS INTEGER[2]", "v[0] = 2", "LET copy AS INT32[2] = v"),
    ] {
        let (code, help) = help(parameter, statement);
        assert_eq!(code, "TYPE_MISMATCH", "{statement}");
        assert_eq!(
            help,
            format!("copy the parameter into a local and change the copy: {copy}"),
            "{statement}"
        );
        // What the help says to write is a program.
        let text = format!(
            "{PAIR}FUNCTION F({parameter}) AS VOID\n    {copy}\nEND FUNCTION\n\n\
             FUNCTION Start() AS VOID\nEND FUNCTION\n"
        );
        let tokens = lex(&SourceFile::new("copy.bn", &text)).expect("tokens");
        analyze(&parse(&tokens).expect("a program")).expect(copy);
    }
}

/// No local has an open length: the help shows no declaration.
#[test]
fn an_assignment_to_an_open_parameter_does_not_suggest_an_open_local() {
    let (code, help) = help("v AS INTEGER[]", "v[0] = 2");
    assert_eq!(code, "TYPE_MISMATCH");
    assert!(
        help.contains("local vector") && !help.contains("LET"),
        "{help}"
    );
}

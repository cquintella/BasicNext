// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Numeric `NEW` disambiguation: AST shape, unique EBNF derivation, and
//! three-mode parity across `bni`, static `bnc`, and dynamic `bnc`.

use std::{fs, time::Duration};

use bn_frontend::{
    ast::{Expression, ExpressionKind},
    lexer::lex,
    parser::parse_expression,
    source::SourceFile,
};

use crate::support::{TestDir, assert_all_print, bnc, bni, run};

const TIMEOUT: Duration = Duration::from_secs(60);

fn parse_expr(source: &str) -> Result<Expression, String> {
    let file = SourceFile::new("<new-disambiguation>", source);
    let tokens = lex(&file).map_err(|d| d.message.into_string())?;
    parse_expression(&tokens).map_err(|d| d.message.into_string())
}

#[test]
fn new_disambiguation_ast_and_three_mode_parity() {
    let alloc = parse_expr("NEW INTEGER[2]").expect("NEW INTEGER[2] parses");
    assert!(
        matches!(
            &alloc.kind,
            ExpressionKind::New { type_name, arguments }
            if type_name == "INTEGER" && arguments.len() == 1
        ),
        "expected New(INTEGER, [2]), got {:?}",
        alloc.kind
    );

    let indexed = parse_expr("NEW INTEGER[2][0]").expect("NEW INTEGER[2][0] parses");
    assert!(
        matches!(
            &indexed.kind,
            ExpressionKind::Index { object, .. }
            if matches!(
                &object.kind,
                ExpressionKind::New { type_name, arguments }
                if type_name == "INTEGER" && arguments.len() == 1
            )
        ),
        "expected Index(New(INTEGER, [2]), 0), got {:?}",
        indexed.kind
    );

    let grouped = parse_expr("(NEW INTEGER)[2]").expect("(NEW INTEGER)[2] parses");
    assert!(
        matches!(
            &grouped.kind,
            ExpressionKind::Index { object, .. }
            if matches!(
                &object.kind,
                ExpressionKind::New { type_name, arguments }
                if type_name == "INTEGER" && arguments.is_empty()
            )
        ),
        "expected Index(New(INTEGER, []), 2), got {:?}",
        grouped.kind
    );

    let ctor = parse_expr("NEW Box()").expect("NEW Box() parses");
    assert!(
        matches!(
            &ctor.kind,
            ExpressionKind::New { type_name, arguments }
            if type_name == "Box" && arguments.is_empty()
        ),
        "expected New(Box, []), got {:?}",
        ctor.kind
    );

    assert!(
        parse_expr("NEW INTEGER()").is_err(),
        "NEW INTEGER() must be rejected by the parser"
    );
    assert!(
        parse_expr("NEW Box[2]").is_err(),
        "NEW Box[2] must be rejected by the parser"
    );

    let program = r"
CLASS Box
    PUBLIC value AS INTEGER = 0
    PUBLIC FUNCTION CONSTRUCTOR(v AS INTEGER)
        SELF.value = v
    END FUNCTION
END CLASS

FUNCTION Start() AS VOID
    LET region AS POINTER TO INTEGER[2] = NEW INTEGER[2]
    region[0] = 11
    region[1] = 22
    PRINT region[0] + region[1]
    LET single AS POINTER TO INTEGER = NEW INTEGER
    single[0] = 7
    PRINT single[0]
    PRINT NEW INTEGER[2][0]
    LET b AS Box = NEW Box(42)
    PRINT b.value
END FUNCTION
";
    assert_all_print("new-disambiguation-ok", program, "33\n7\n0\n42\n");
    assert_rejected_new_parity();
}

fn assert_rejected_new_parity() {
    let reject_cases = [
        (
            "numeric-new-parens",
            "FUNCTION Start() AS VOID\n    LET p AS POINTER TO INTEGER = NEW INTEGER()\nEND FUNCTION\n",
            "E0101",
            "parentheses",
        ),
        (
            "class-new-brackets",
            "CLASS Box\nEND CLASS\nFUNCTION Start() AS VOID\n    LET b AS Box = NEW Box[2]\nEND FUNCTION\n",
            "E0101",
            "parentheses",
        ),
    ];
    for (label, src, code, detail) in reject_cases {
        let dir = TestDir::new(&format!("new-disambig-{label}")).expect("dir");
        let main = dir.join("main.bn");
        fs::write(&main, src).expect("write");

        let check = run(bni().arg("check").arg(&main), None, TIMEOUT).expect("bni check");
        assert!(
            !check.status.success(),
            "case {label}: bni check accepted invalid NEW"
        );
        let check_out = format!(
            "{}{}",
            String::from_utf8_lossy(&check.stdout),
            String::from_utf8_lossy(&check.stderr)
        )
        .replace("\r\n", "\n");
        assert!(
            check_out.contains(code) && check_out.contains(detail),
            "case {label}: expected {code} + `{detail}`, got:\n{check_out}"
        );

        let run_out = run(bni().arg("run").arg(&main), None, TIMEOUT).expect("bni run");
        assert!(
            !run_out.status.success(),
            "case {label}: bni run accepted invalid NEW"
        );
        let run_err = format!(
            "{}{}",
            String::from_utf8_lossy(&run_out.stdout),
            String::from_utf8_lossy(&run_out.stderr)
        )
        .replace("\r\n", "\n");
        assert_eq!(run_err, check_out, "case {label}: bni run vs bni check");

        let bin = dir.join(format!("out_{label}{}", std::env::consts::EXE_SUFFIX));
        let compile = run(bnc().arg(&main).arg("-o").arg(&bin), None, TIMEOUT).expect("bnc");
        assert!(
            !compile.status.success(),
            "case {label}: bnc accepted invalid NEW"
        );
        let compile_err = format!(
            "{}{}",
            String::from_utf8_lossy(&compile.stdout),
            String::from_utf8_lossy(&compile.stderr)
        )
        .replace("\r\n", "\n");
        assert_eq!(compile_err, check_out, "case {label}: bnc vs bni check");
    }
}

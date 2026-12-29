// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Functional `ASYNC(Fn[, args...])` disambiguation: AST shape, three-mode
//! runtime parity, and rejection of legacy `ASYNC Fn(...)` / `ASYNC queue Fn(...)`.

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
    let file = SourceFile::new("<async-disambiguation>", source);
    let tokens = lex(&file).map_err(|d| d.message.into_string())?;
    parse_expression(&tokens).map_err(|d| d.message.into_string())
}

#[test]
fn async_disambiguation_ast_and_three_mode_parity() {
    let zero_arg = parse_expr("ASYNC(Work)").expect("ASYNC(Work) parses");
    assert!(
        matches!(
            &zero_arg.kind,
            ExpressionKind::AsyncCoreSubmit { target, arguments }
            if matches!(&target.kind, ExpressionKind::Name { name } if name == "Work")
                && arguments.is_empty()
        ),
        "expected AsyncCoreSubmit(Work, []), got {:?}",
        zero_arg.kind
    );

    let multi_arg = parse_expr("ASYNC(Work, 1 + 2, f(3))").expect("ASYNC(Work, ...) parses");
    assert!(
        matches!(
            &multi_arg.kind,
            ExpressionKind::AsyncCoreSubmit { target, arguments }
            if matches!(&target.kind, ExpressionKind::Name { name } if name == "Work")
                && arguments.len() == 2
        ),
        "expected AsyncCoreSubmit(Work, [_, _]), got {:?}",
        multi_arg.kind
    );

    assert!(
        parse_expr("ASYNC Work()").is_err(),
        "legacy ASYNC Work() must fail"
    );
    assert!(
        parse_expr("ASYNC q Work(1)").is_err(),
        "legacy ASYNC q Work(1) must fail"
    );
    assert!(parse_expr("ASYNC()").is_err(), "empty ASYNC() must fail");
    assert!(
        parse_expr("ASYNC(Work,)").is_err(),
        "trailing comma in ASYNC must fail"
    );
    assert!(
        parse_expr("ASYNC(1)").is_err(),
        "non-named target in ASYNC(1) must fail"
    );
    assert!(
        parse_expr("ASYNC(a.b)").is_err(),
        "member target in ASYNC(a.b) must fail"
    );
    assert!(
        parse_expr("ASYNC((Work))").is_err(),
        "parenthesized target in ASYNC((Work)) must fail"
    );

    let program = r#"
ASYNC FUNCTION Zero() AS INTEGER OR Error
    RETURN 10
END FUNCTION

ASYNC FUNCTION Combine(a AS INTEGER, b AS INTEGER, label AS STRING) AS STRING OR Error
    RETURN label + ":" + ((a + b) AS STRING)
END FUNCTION

FUNCTION Start() AS VOID OR Error
    LET t1 AS Task OR Error = ASYNC(Zero)
    IF t1 IS Error THEN
        RETURN t1
    END IF
    LET t2 AS Task OR Error = ASYNC(Combine, 15, 27, "sum")
    IF t2 IS Error THEN
        RETURN t2
    END IF
    PRINT AWAIT(t1, 5000) AS INTEGER
    PRINT AWAIT(t2, 5000) AS STRING
END FUNCTION
"#;
    assert_all_print("async-disambiguation-ok", program, "10\nsum:42\n");
    assert_rejected_async_parity();
}

fn assert_rejected_async_parity() {
    let cases = [
        (
            "legacy-core-async",
            "ASYNC FUNCTION Work() AS INTEGER OR Error\n    RETURN 1\nEND FUNCTION\nFUNCTION Start() AS VOID\n    LET t AS Task OR Error = ASYNC Work()\nEND FUNCTION\n",
            "E0100",
        ),
        (
            "legacy-queued-async",
            "ASYNC FUNCTION Work(x AS INTEGER) AS INTEGER OR Error\n    RETURN x\nEND FUNCTION\nFUNCTION Start() AS VOID\n    LET q AS INTEGER = 1\n    LET t AS Task OR Error = ASYNC q Work(1)\nEND FUNCTION\n",
            "E0100",
        ),
        (
            "non-named-target",
            "FUNCTION Start() AS VOID\n    LET t AS Task OR Error = ASYNC(1)\nEND FUNCTION\n",
            "ASYNC_TARGET",
        ),
        (
            "parenthesized-target",
            "ASYNC FUNCTION Work() AS INTEGER OR Error\n    RETURN 1\nEND FUNCTION\nFUNCTION Start() AS VOID\n    LET t AS Task OR Error = ASYNC((Work))\nEND FUNCTION\n",
            "ASYNC_TARGET",
        ),
    ];
    for (label, src, code) in cases {
        let dir = TestDir::new(&format!("async-disambig-{label}")).expect("dir");
        let main = dir.join("main.bn");
        fs::write(&main, src).expect("write");

        let check = run(bni().arg("check").arg(&main), None, TIMEOUT).expect("bni check");
        assert!(
            !check.status.success(),
            "case {label}: bni check accepted invalid ASYNC"
        );
        let check_out = format!(
            "{}{}",
            String::from_utf8_lossy(&check.stdout),
            String::from_utf8_lossy(&check.stderr)
        )
        .replace("\r\n", "\n");
        assert!(
            check_out.contains(code),
            "case {label}: expected {code}, got:\n{check_out}"
        );

        let run_out = run(bni().arg("run").arg(&main), None, TIMEOUT).expect("bni run");
        assert!(
            !run_out.status.success(),
            "case {label}: bni run accepted invalid ASYNC"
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
            "case {label}: bnc accepted invalid ASYNC"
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

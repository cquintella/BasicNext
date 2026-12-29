// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Functional `AWAIT(handle, timeout)` disambiguation: AST shape, compound
//! handles, `AS T` + infix continuations, standalone statement, three-mode
//! runtime parity, and rejection of the legacy `AWAIT handle(timeout)` form.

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
    let file = SourceFile::new("<await-disambiguation>", source);
    let tokens = lex(&file).map_err(|d| d.message.into_string())?;
    parse_expression(&tokens).map_err(|d| d.message.into_string())
}

#[test]
fn await_disambiguation_ast_and_three_mode_parity() {
    let basic = parse_expr("AWAIT(t, 1000)").expect("AWAIT(t, 1000) parses");
    assert!(
        matches!(&basic.kind, ExpressionKind::Await { .. }),
        "expected Await, got {:?}",
        basic.kind
    );

    let compound_call = parse_expr("AWAIT(t(1), 2)").expect("AWAIT(t(1), 2) parses");
    assert!(
        matches!(
            &compound_call.kind,
            ExpressionKind::Await { handle, .. }
            if matches!(handle.kind, ExpressionKind::Call { .. })
        ),
        "expected Await(Call(t, [1]), 2), got {:?}",
        compound_call.kind
    );

    let postfix_call = parse_expr("AWAIT(t, 1)(2)").expect("AWAIT(t, 1)(2) parses");
    assert!(
        matches!(
            &postfix_call.kind,
            ExpressionKind::Call { callee, arguments }
            if matches!(callee.kind, ExpressionKind::Await { .. }) && arguments.len() == 1
        ),
        "expected Call(Await(t, 1), [2]), got {:?}",
        postfix_call.kind
    );

    let infix = parse_expr("AWAIT(t, 1) + f(2)").expect("AWAIT(t, 1) + f(2) parses");
    assert!(
        matches!(
            &infix.kind,
            ExpressionKind::Binary { operator, left, right }
            if operator == "Plus"
                && matches!(left.kind, ExpressionKind::Await { .. })
                && matches!(right.kind, ExpressionKind::Call { .. })
        ),
        "expected Binary(+, Await, Call), got {:?}",
        infix.kind
    );

    let typed_or = parse_expr("AWAIT(t, 1) AS BOOLEAN OR flag")
        .expect("AWAIT(t, 1) AS BOOLEAN OR flag parses");
    assert!(
        matches!(
            &typed_or.kind,
            ExpressionKind::Binary { operator, left, .. }
            if operator == "OR" && matches!(left.kind, ExpressionKind::Cast { .. })
        ),
        "expected Binary(OR, Cast(Await, BOOLEAN), flag), got {:?}",
        typed_or.kind
    );

    assert!(
        parse_expr("AWAIT t(1)").is_err(),
        "legacy AWAIT t(1) must be rejected"
    );
    assert!(
        parse_expr("AWAIT(t)").is_err(),
        "AWAIT(t) without timeout must be rejected"
    );
    assert!(
        parse_expr("AWAIT(t, 1, 2)").is_err(),
        "AWAIT with three arguments must be rejected"
    );

    let program = r"
ASYNC FUNCTION Make(v AS INTEGER) AS INTEGER OR Error
    RETURN v * 3
END FUNCTION

FUNCTION Identity(t AS Task) AS Task
    RETURN t
END FUNCTION

FUNCTION Start() AS VOID OR Error
    LET t1 AS Task OR Error = ASYNC(Make, 7)
    IF t1 IS Error THEN
        RETURN t1
    END IF
    LET t2 AS Task OR Error = ASYNC(Make, 14)
    IF t2 IS Error THEN
        RETURN t2
    END IF
    LET r1 AS INTEGER OR Error = AWAIT(t1, 5000)
    IF r1 IS Error THEN
        RETURN r1
    END IF
    PRINT r1
    PRINT AWAIT(Identity(t2), 5000) AS INTEGER
    AWAIT(t1, 5000)
    PRINT 99
END FUNCTION
";
    assert_all_print("await-disambiguation-ok", program, "21\n42\n99\n");
    assert_rejected_await_parity();
}

fn assert_rejected_await_parity() {
    let cases = [
        (
            "legacy-await",
            "ASYNC FUNCTION Work() AS INTEGER OR Error\n    RETURN 1\nEND FUNCTION\nFUNCTION Start() AS VOID\n    LET t AS Task OR Error = ASYNC(Work)\n    IF t IS Error THEN\n        RETURN\n    END IF\n    LET r AS INTEGER OR Error = AWAIT t(1000)\n    PRINT r\nEND FUNCTION\n",
            "E0100",
        ),
        (
            "missing-timeout",
            "FUNCTION Start() AS VOID\n    LET x AS INTEGER = 1\n    LET r AS INTEGER OR Error = AWAIT(x)\n    PRINT r\nEND FUNCTION\n",
            "E0100",
        ),
        (
            "extra-argument",
            "FUNCTION Start() AS VOID\n    LET x AS INTEGER = 1\n    LET r AS INTEGER OR Error = AWAIT(x, 1000, 2000)\n    PRINT r\nEND FUNCTION\n",
            "E0100",
        ),
    ];
    for (label, src, code) in cases {
        let dir = TestDir::new(&format!("await-disambig-{label}")).expect("dir");
        let main = dir.join("main.bn");
        fs::write(&main, src).expect("write");

        let check = run(bni().arg("check").arg(&main), None, TIMEOUT).expect("bni check");
        assert!(
            !check.status.success(),
            "case {label}: bni check accepted invalid AWAIT"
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
            "case {label}: bni run accepted invalid AWAIT"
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
            "case {label}: bnc accepted invalid AWAIT"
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

// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Grammar/parser conformance: `IS` vs `=`/`<>` precedence, parenthesized cast
//! on `IS`, no postfix after `x++`, `VOID OR Error`, call-prefix assignment
//! target, `HOST.Keyboard`/`HOST.NumProcs`, and exact-case reserved words.

use std::{fs, time::Duration};

use bn_frontend::{
    ast::{Expression, ExpressionKind},
    lexer::lex,
    parser::parse_expression,
    source::SourceFile,
};

use crate::support::{TestDir, assert_all_print, bnc, bni, run};

const TIMEOUT: Duration = Duration::from_secs(60);

const PARITY_PROGRAM: &str = r"
STRUCT Cell
    n AS INTEGER = 0
END STRUCT

CLASS Holder
    PUBLIC c AS Cell
    PUBLIC FUNCTION CONSTRUCTOR()
    END FUNCTION
END CLASS

FUNCTION MakeHolder() AS Holder
    RETURN NEW Holder()
END FUNCTION

FUNCTION Done() AS VOID OR Error
    RETURN
END FUNCTION

FUNCTION PARALLEL(v AS INTEGER) AS INTEGER
    RETURN v * 2
END FUNCTION

CLASS SYSTEM
    PUBLIC id AS INTEGER = 0
    PUBLIC FUNCTION CONSTRUCTOR(id AS INTEGER)
        SELF.id = id
    END FUNCTION
END CLASS

FUNCTION Inc(v AS INTEGER) AS INTEGER
    RETURN v + 1
END FUNCTION

FUNCTION Flag(b AS BOOLEAN) AS INTEGER
    IF b THEN
        RETURN 1
    END IF
    RETURN 0
END FUNCTION

FUNCTION Start() AS VOID
    LET x AS INTEGER OR NULL = 42
    PRINT x IS INTEGER = TRUE
    PRINT TRUE = x IS INTEGER
    PRINT x IS NULL <> TRUE
    PRINT (x IS INTEGER) AS STRING
    LET For AS INTEGER = 7
    PRINT For
    LET sys AS SYSTEM = NEW SYSTEM(PARALLEL(5))
    PRINT sys.id
    LET fnOpt AS (FUNCTION(INTEGER) AS INTEGER) OR NULL = Inc
    IF fnOpt IS (FUNCTION(INTEGER) AS INTEGER) AS cb THEN
        PRINT cb(41)
    END IF
    LET fnNull AS (FUNCTION(INTEGER) AS INTEGER) OR NULL = NULL
    PRINT fnNull IS (FUNCTION(INTEGER) AS INTEGER), fnNull IS NOT (FUNCTION(INTEGER) AS INTEGER)
    LET fnMulti AS (FUNCTION(INTEGER) AS INTEGER) OR (FUNCTION(BOOLEAN) AS INTEGER) OR NULL = Inc
    PRINT fnMulti IS (FUNCTION(INTEGER) AS INTEGER), fnMulti IS (FUNCTION(BOOLEAN) AS INTEGER)
    fnMulti = Flag
    PRINT fnMulti IS (FUNCTION(INTEGER) AS INTEGER)
    IF fnMulti IS (FUNCTION(BOOLEAN) AS INTEGER) AS f2 THEN
        PRINT f2(TRUE)
    END IF
    LET c AS Cell
    c.n = 9
    MakeHolder().c = c
    LET d AS VOID OR Error = Done()
    PRINT d IS Error = FALSE
END FUNCTION
";

fn parse_expr(source: &str) -> Result<Expression, String> {
    let file = SourceFile::new("<grammar-conformance>", source);
    let tokens = lex(&file).map_err(|d| d.message.into_string())?;
    parse_expression(&tokens).map_err(|d| d.message.into_string())
}

#[test]
fn grammar_conformance_precedence_and_parity() {
    let left_is = parse_expr("x IS INTEGER = TRUE").expect("x IS INTEGER = TRUE parses");
    assert!(
        matches!(
            &left_is.kind,
            ExpressionKind::Binary { operator, left, .. }
            if operator == "Assign"
                && matches!(&left.kind, ExpressionKind::Binary { operator: inner, .. } if inner == "IS")
        ),
        "expected (x IS INTEGER) = TRUE, got {:?}",
        left_is.kind
    );

    let right_is = parse_expr("TRUE = x IS INTEGER").expect("TRUE = x IS INTEGER parses");
    assert!(
        matches!(
            &right_is.kind,
            ExpressionKind::Binary { operator, right, .. }
            if operator == "Assign"
                && matches!(&right.kind, ExpressionKind::Binary { operator: inner, .. } if inner == "IS")
        ),
        "expected TRUE = (x IS INTEGER), got {:?}",
        right_is.kind
    );

    let paren_cast =
        parse_expr("(x IS INTEGER) AS STRING").expect("(x IS INTEGER) AS STRING parses");
    assert!(
        matches!(
            &paren_cast.kind,
            ExpressionKind::Cast { value, .. }
            if matches!(&value.kind, ExpressionKind::Binary { operator, .. } if operator == "IS")
        ),
        "expected Cast(IS, STRING), got {:?}",
        paren_cast.kind
    );

    assert!(
        parse_expr("x IS INTEGER AS STRING").is_err(),
        "unparenthesized x IS INTEGER AS STRING must be rejected"
    );
    assert!(
        parse_expr("x IS INTEGER.Foo").is_err(),
        "unparenthesized x IS INTEGER.Foo must be rejected"
    );
    assert!(
        parse_expr("x++.y").is_err(),
        "postfix suffix after x++ must be rejected"
    );
    assert!(
        parse_expr("x++ AS STRING").is_err(),
        "cast suffix after x++ must be rejected"
    );
    assert_unary_and_increment_postfix_conformance();
    assert_is_and_increment_strict_conformance();

    assert_all_print(
        "grammar-conformance-ok",
        PARITY_PROGRAM,
        "TRUE\nTRUE\nTRUE\nTRUE\n7\n10\n42\nFALSE TRUE\nTRUE FALSE\nFALSE\n1\nTRUE\n",
    );
    assert_all_print("grammar-conformance-multiline", MULTILINE_PROGRAM, "12\n");
    assert_all_print(
        "grammar-conformance-lex-ergonomics",
        LEX_ERGONOMICS_PROGRAM,
        "1000000 65536 175 29\n3.1415 0.015 2000.0 10\n7 10 9 13\n",
    );
    assert_all_print(
        "grammar-conformance-module-const-expr",
        MODULE_CONST_EXPR_PROGRAM,
        "65536 65536 131073 -15\nTRUE 0.03 bn-15 2147483648\n",
    );
    assert_cross_module_const_expr_parity();
    assert_rejected_conformance_parity();
}

fn assert_unary_and_increment_postfix_conformance() {
    assert!(
        parse_expr("++x AS STRING").is_err(),
        "cast suffix after ++x must be rejected"
    );
    let paren_prefix_inc =
        parse_expr("(++x) AS STRING").expect("parenthesized (++x) AS STRING parses");
    assert!(
        matches!(
            &paren_prefix_inc.kind,
            ExpressionKind::Cast { value, .. }
            if matches!(&value.kind, ExpressionKind::Increment { prefix: true, .. })
        ),
        "expected Cast(Increment(prefix=true), STRING), got {:?}",
        paren_prefix_inc.kind
    );
    let paren_postfix_inc =
        parse_expr("(x++) AS STRING").expect("parenthesized (x++) AS STRING parses");
    assert!(
        matches!(
            &paren_postfix_inc.kind,
            ExpressionKind::Cast { value, .. }
            if matches!(&value.kind, ExpressionKind::Increment { prefix: false, .. })
        ),
        "expected Cast(Increment(prefix=false), STRING), got {:?}",
        paren_postfix_inc.kind
    );
    let unary_over_cast =
        parse_expr("-x AS FLOAT32").expect("-x AS FLOAT32 parses as -(x AS FLOAT32)");
    assert!(
        matches!(
            &unary_over_cast.kind,
            ExpressionKind::Unary { operator, operand }
            if operator == "Minus"
                && matches!(&operand.kind, ExpressionKind::Cast { .. })
        ),
        "expected Unary(Minus, Cast(x, FLOAT32)), got {:?}",
        unary_over_cast.kind
    );
    let unary_power_cast = parse_expr("-2 ** 2 AS FLOAT32")
        .expect("-2 ** 2 AS FLOAT32 parses as -(2 ** (2 AS FLOAT32))");
    assert!(
        matches!(
            &unary_power_cast.kind,
            ExpressionKind::Unary { operator, operand }
            if operator == "Minus"
                && matches!(
                    &operand.kind,
                    ExpressionKind::Binary { operator: op, right, .. }
                    if op == "Power" && matches!(&right.kind, ExpressionKind::Cast { .. })
                )
        ),
        "expected Unary(Minus, Power(2, Cast(2, FLOAT32))), got {:?}",
        unary_power_cast.kind
    );
    let paren_unary_cast = parse_expr("(-2 ** 2) AS STRING")
        .expect("(-2 ** 2) AS STRING parses as Cast(Unary, STRING)");
    assert!(
        matches!(
            &paren_unary_cast.kind,
            ExpressionKind::Cast { value, .. }
            if matches!(&value.kind, ExpressionKind::Unary { operator, .. } if operator == "Minus")
        ),
        "expected Cast(Unary(Minus, Power(2, 2)), STRING), got {:?}",
        paren_unary_cast.kind
    );
}

fn assert_is_and_increment_strict_conformance() {
    assert!(
        parse_expr("x IS INTEGER IS BOOLEAN").is_err(),
        "chained IS must be rejected"
    );
    assert!(
        parse_expr("x IS NOT INTEGER IS BOOLEAN").is_err(),
        "chained IS after IS NOT must be rejected"
    );
    assert!(
        parse_expr("(x IS INTEGER) IS BOOLEAN").is_ok(),
        "parenthesized (x IS INTEGER) IS BOOLEAN must parse"
    );
    assert!(
        parse_expr("x IS INTEGER = y IS INTEGER").is_ok(),
        "x IS INTEGER = y IS INTEGER must parse"
    );
    assert!(
        parse_expr("x IS 1 + 2").is_err(),
        "arbitrary expression after IS must be rejected"
    );
    assert!(
        parse_expr("x IS \"abc\"").is_err(),
        "string literal after IS must be rejected"
    );
    assert!(
        parse_expr("x IS NOT NOT NULL").is_err(),
        "double NOT after IS must be rejected"
    );
    assert!(
        parse_expr("x IS NOT INTEGER AS n").is_err(),
        "IS NOT T AS name must be rejected"
    );
    assert!(
        parse_expr("x IS WEAK Box").is_err(),
        "WEAK in is-test must be rejected"
    );
    assert!(
        parse_expr("f IS (FUNCTION(INTEGER) AS INTEGER)").is_ok(),
        "grouped function type in is-test must parse"
    );
    assert!(
        parse_expr("f IS (FUNCTION(INTEGER) AS INTEGER) AS cb").is_ok(),
        "grouped function type with AS name must parse"
    );
    assert!(
        parse_expr("f IS NOT (FUNCTION(INTEGER) AS INTEGER)").is_ok(),
        "negated grouped function type must parse"
    );
    assert!(
        parse_expr("f IS NOT (FUNCTION(INTEGER) AS INTEGER) AS cb").is_err(),
        "negated grouped function type with AS name must be rejected"
    );
    assert!(
        parse_expr("(x)++").is_err(),
        "parenthesized (x)++ must be rejected"
    );
    assert!(
        parse_expr("++(x)").is_err(),
        "parenthesized ++(x) must be rejected"
    );
    assert!(
        parse_expr("SUPER").is_err(),
        "bare SUPER must be rejected by parser"
    );
    assert!(
        parse_expr("SUPER + 1").is_err(),
        "SUPER in binary expression must be rejected by parser"
    );
    assert!(
        parse_expr("SUPER.Speak").is_err(),
        "uncalled SUPER.Speak must be rejected by parser"
    );
    assert!(parse_expr("SUPER()").is_ok(), "SUPER() call must parse");
    assert!(
        parse_expr("SUPER.Speak(1)").is_ok(),
        "SUPER.Speak(1) call must parse"
    );
}

const MULTILINE_PROGRAM: &str = r"
FUNCTION Combine(
    a AS INTEGER,
    // comment inside signature
    b AS INTEGER,
    c AS INTEGER
) AS INTEGER
    RETURN (
        a + b
        + c
    )
END FUNCTION

FUNCTION Start() AS VOID
    LET matrix AS INTEGER[2][3] = [
        [1, 2, 3],
        /* block comment
           inside vector */
        [4, 5, 6]
    ]
    LET cb AS (
        FUNCTION(
            INTEGER,
            INTEGER,
            INTEGER
        ) AS INTEGER
    ) = Combine
    PRINT cb(
        matrix[0][0],
        matrix[1][1],
        matrix[1][2]
    )
END FUNCTION
";

const LEX_ERGONOMICS_PROGRAM: &str = r#"
FUNCTION Start() AS VOID
    LET million AS INTEGER = 1_000_000
    LET mask AS INTEGER = 0xFF_FF + 0X00_01
    LET bits AS INTEGER = 0b1010_0101 + 0B0000_1010
    LET hexSub AS INTEGER = 0x1e-1
    LET pi AS FLOAT = 3.14_15
    LET small AS FLOAT = 1.5e-2
    LET big AS FLOAT = 2E+3
    LET vec AS INTEGER[1_0] = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10]
    LET esc AS STRING = "a\nb\tc\rd"
    PRINT million, mask, bits, hexSub
    PRINT pi, small, big, LEN(vec)
    PRINT LEN(esc), ASC("\n"), ASC("\t"), ASC("\r")
END FUNCTION
"#;

const MODULE_CONST_EXPR_PROGRAM: &str = r#"
CONST BASE AS INTEGER = 64 * 1024
CONST MASK AS UINT32 = 1 SHL 16
CONST DOUBLE AS INTEGER = BASE * 2 + 1
CONST NEG AS INTEGER = -(10 + 5)
CONST FLAG AS BOOLEAN = NOT FALSE AND (BASE = 65536)
CONST SCALE AS FLOAT = 1.5e-2 * 2.0
CONST GREET AS STRING = "bn" + "-" + ((10 + 5) AS STRING)
CONST BOUND AS INT64 = MAX_INT32 + 1

FUNCTION Start() AS VOID
    PRINT BASE, MASK, DOUBLE, NEG
    PRINT FLAG, SCALE, GREET, BOUND
END FUNCTION
"#;

const REJECTED_CASES: &[(&str, &str, &str)] = &[
    (
        "unparenthesized-is-cast",
        "FUNCTION Start() AS VOID\n    LET x AS INTEGER OR NULL = 1\n    PRINT x IS INTEGER AS STRING\nEND FUNCTION\n",
        "E0101",
    ),
    (
        "unparenthesized-is-member",
        "FUNCTION Start() AS VOID\n    LET x AS INTEGER OR NULL = 1\n    PRINT x IS INTEGER.Foo\nEND FUNCTION\n",
        "E0101",
    ),
    (
        "postfix-after-increment",
        "FUNCTION Start() AS VOID\n    LET x AS INTEGER = 1\n    PRINT x++ AS STRING\nEND FUNCTION\n",
        "E0101",
    ),
    (
        "chained-is",
        "FUNCTION Start() AS VOID\n    LET x AS INTEGER OR NULL = 1\n    PRINT x IS INTEGER IS BOOLEAN\nEND FUNCTION\n",
        "E0101",
    ),
    (
        "is-arbitrary-expr",
        "FUNCTION Start() AS VOID\n    LET x AS INTEGER OR NULL = 1\n    PRINT x IS 1 + 2\nEND FUNCTION\n",
        "E0100",
    ),
    (
        "is-not-as-name",
        "FUNCTION Start() AS VOID\n    LET x AS INTEGER OR NULL = 1\n    IF x IS NOT INTEGER AS n THEN PRINT 1\nEND FUNCTION\n",
        "E0101",
    ),
    (
        "parenthesized-postfix-inc",
        "FUNCTION Start() AS VOID\n    LET x AS INTEGER = 1\n    PRINT (x)++\nEND FUNCTION\n",
        "E0101",
    ),
    (
        "parenthesized-prefix-inc",
        "FUNCTION Start() AS VOID\n    LET x AS INTEGER = 1\n    PRINT ++(x)\nEND FUNCTION\n",
        "E0101",
    ),
    (
        "bare-super-expr",
        "FUNCTION Start() AS VOID\n    LET x AS INTEGER = SUPER + 1\nEND FUNCTION\n",
        "INVALID_SUPER",
    ),
    (
        "uncalled-super-member",
        "CLASS Base\n    PUBLIC FUNCTION CONSTRUCTOR()\n    END FUNCTION\n    PUBLIC FUNCTION Speak() AS INTEGER\n        RETURN 1\n    END FUNCTION\nEND CLASS\nCLASS Child EXTENDS Base\n    PUBLIC FUNCTION CONSTRUCTOR()\n        SUPER()\n    END FUNCTION\n    PUBLIC FUNCTION Bad() AS VOID\n        PRINT SUPER.Speak\n    END FUNCTION\nEND CLASS\nFUNCTION Start() AS VOID\nEND FUNCTION\n",
        "INVALID_SUPER",
    ),
    (
        "void-in-alternative-tail",
        "FUNCTION Start() AS VOID\n    LET x AS INTEGER OR VOID = 1\nEND FUNCTION\n",
        "E0101",
    ),
    (
        "void-or-void",
        "FUNCTION Start() AS VOID\n    LET x AS VOID OR VOID = 1\nEND FUNCTION\n",
        "E0101",
    ),
    (
        "void-or-error-field",
        "CLASS Bad\n    PUBLIC r AS VOID OR Error\nEND CLASS\nFUNCTION Start() AS VOID\nEND FUNCTION\n",
        "E0101",
    ),
    (
        "weak-scalar",
        "FUNCTION Start() AS VOID\n    LET w AS WEAK INTEGER = 1\nEND FUNCTION\n",
        "E0100",
    ),
    (
        "pointer-missing-to",
        "FUNCTION Start() AS VOID\n    LET p AS POINTER INTEGER = NEW INTEGER\nEND FUNCTION\n",
        "E0100",
    ),
    (
        "pointer-two-dims",
        "FUNCTION Start() AS VOID\n    LET p AS POINTER TO INTEGER[2][3] = NEW INTEGER[2]\nEND FUNCTION\n",
        "E0101",
    ),
    (
        "function-type-missing-return",
        "FUNCTION Start() AS VOID\n    LET f AS FUNCTION(INTEGER)\nEND FUNCTION\n",
        "E0100",
    ),
    (
        "trailing-token-in-type",
        "FUNCTION Start() AS VOID\n    LET x AS INTEGER Foo = 1\nEND FUNCTION\n",
        "E0101",
    ),
    (
        "standalone-null-type",
        "FUNCTION Start() AS VOID\n    LET x AS NULL = NULL\nEND FUNCTION\n",
        "E0100",
    ),
    (
        "unclosed-paren-multiline",
        "FUNCTION Start() AS VOID\n    LET x AS INTEGER = (\n        1 + 2\n    PRINT x\nEND FUNCTION\n",
        "E0100",
    ),
    (
        "unclosed-bracket-multiline",
        "FUNCTION Start() AS VOID\n    LET v AS INTEGER[2] = [\n        1,\n        2\n    PRINT v[0]\nEND FUNCTION\n",
        "E0100",
    ),
    (
        "module-const-cycle",
        "CONST A AS INTEGER = B + 1\nCONST B AS INTEGER = A + 1\nFUNCTION Start() AS VOID\nEND FUNCTION\n",
        "TYPE_MISMATCH",
    ),
    (
        "module-const-self-cycle",
        "CONST A AS INTEGER = A + 1\nFUNCTION Start() AS VOID\nEND FUNCTION\n",
        "TYPE_MISMATCH",
    ),
    (
        "module-const-overflow",
        "CONST SMALL AS INT8 = 100 + 100\nFUNCTION Start() AS VOID\nEND FUNCTION\n",
        "TYPE_MISMATCH",
    ),
    (
        "module-const-div-zero",
        "CONST BAD AS INTEGER = 10 DIV 0\nFUNCTION Start() AS VOID\nEND FUNCTION\n",
        "TYPE_MISMATCH",
    ),
    (
        "module-const-shift-out-of-range",
        "CONST BAD AS INTEGER = 1 SHL 64\nFUNCTION Start() AS VOID\nEND FUNCTION\n",
        "TYPE_MISMATCH",
    ),
    (
        "module-const-runtime-call",
        "FUNCTION F() AS INTEGER\n    RETURN 1\nEND FUNCTION\nCONST BAD AS INTEGER = F()\nFUNCTION Start() AS VOID\nEND FUNCTION\n",
        "TYPE_MISMATCH",
    ),
];

fn assert_cross_module_const_expr_parity() {
    let dir = TestDir::new("gram-conform-cross-const").expect("dir");
    fs::write(
        dir.join("ConstLib.bn"),
        "EXPORT CONST UNIT AS INTEGER = 1_024\nEXPORT CONST PAGE AS INTEGER = UNIT * 4\n",
    )
    .expect("write ConstLib.bn");
    let main = dir.join("main.bn");
    fs::write(
        &main,
        "IMPORT ConstLib AS Lib\nCONST TOTAL AS INTEGER = Lib.PAGE * 2 + Lib.UNIT\nFUNCTION Start() AS VOID\n    PRINT Lib.PAGE, TOTAL\nEND FUNCTION\n",
    )
    .expect("write main.bn");
    let expected = "4096 9216\n";
    let out = run(bni().arg("run").arg(&main), None, TIMEOUT).expect("bni run");
    assert!(
        out.status.success(),
        "bni: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&out.stdout).replace("\r\n", "\n"),
        expected,
        "bni output for cross-module const expression"
    );
    for (idx, opts) in [&[][..], &["--dynamic-libraries"]].iter().enumerate() {
        let bin = dir.join(format!("const_cross_{idx}{}", std::env::consts::EXE_SUFFIX));
        let mut cmd = bnc();
        cmd.args(*opts).arg(&main).arg("-o").arg(&bin);
        let compile_out = run(&mut cmd, None, TIMEOUT).expect("bnc");
        assert!(
            compile_out.status.success(),
            "bnc {opts:?}: {}",
            String::from_utf8_lossy(&compile_out.stderr)
        );
        let ran = run(&mut std::process::Command::new(&bin), None, TIMEOUT).expect("run bin");
        assert!(ran.status.success(), "bnc {opts:?} binary exited non-zero");
        assert_eq!(
            String::from_utf8_lossy(&ran.stdout).replace("\r\n", "\n"),
            expected,
            "bnc {opts:?} output for cross-module const expression"
        );
    }
}

fn assert_rejected_conformance_parity() {
    for &(label, src, code) in REJECTED_CASES {
        let dir = TestDir::new(&format!("gram-conform-{label}")).expect("dir");
        let main = dir.join("main.bn");
        fs::write(&main, src).expect("write");

        let check = run(bni().arg("check").arg(&main), None, TIMEOUT).expect("bni check");
        assert!(
            !check.status.success(),
            "case {label}: bni check accepted invalid syntax"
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
            "case {label}: bni run accepted invalid syntax"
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
            "case {label}: bnc accepted invalid syntax"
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

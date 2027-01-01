// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

use std::{fs, path::Path};

use bn_frontend::ast::{DeclarationKind, ExpressionKind, Item, Statement, VectorDimension};
use bn_frontend::lexer::lex;
use bn_frontend::parser::{parse, parse_expression};
use bn_source::SourceFile;

fn parse_path(path: &str) -> Result<(), String> {
    let text = fs::read_to_string(path).map_err(|error| error.to_string())?;
    let source = SourceFile::new(path, text);
    let tokens = lex(&source).map_err(|diagnostic| diagnostic.message)?;
    parse(&tokens)
        .map(|_| ())
        .map_err(|diagnostic| diagnostic.message.to_string())
}

#[test]
fn valid_grammar_fixtures_have_valid_top_level_structure() {
    for entry in fs::read_dir(Path::new("tests/grammar/valid")).expect("valid fixture directory") {
        let path = entry.expect("fixture entry").path();
        if path.extension().is_some_and(|extension| extension == "bn") {
            parse_path(path.to_str().expect("UTF-8 path")).expect("valid structural fixture");
        }
    }
}

#[test]
fn mismatched_block_terminator_is_rejected() {
    assert!(parse_path("tests/grammar/invalid/mismatched-end.bn").is_err());
}

#[test]
fn syntax_error_fixtures_are_rejected_by_the_parser() {
    for path in [
        "tests/grammar/invalid/import-after-declaration.bn",
        "tests/grammar/invalid/import-after-constant.bn",
        "tests/grammar/invalid/is-binding-null-test.bn",
        "tests/grammar/invalid/not-is.bn",
        "tests/grammar/invalid/module-constant-expression.bn",
        "tests/grammar/invalid/import-host-bare.bn",
        "tests/grammar/invalid/mismatched-end.bn",
        "tests/grammar/invalid/untyped-let.bn",
        "tests/grammar/invalid/uppercase-reserved-binding-name.bn",
        "tests/grammar/invalid/invalid-lvalue.bn",
        "tests/grammar/invalid/bare-stop.bn",
        "tests/grammar/invalid/bare-continue.bn",
        "tests/grammar/invalid/void-vector.bn",
        "tests/grammar/invalid/bad-input-call.bn",
        "tests/grammar/invalid/cls-without-operand.bn",
        "tests/grammar/invalid/host-capability-lowercase.bn",
        "tests/grammar/invalid/signature-vector-expression-dimension.bn",
        "tests/grammar/invalid/unterminated-dimension-expression.bn",
        "tests/grammar/invalid/let-missing-initializer.bn",
        "tests/grammar/invalid/field-missing-initializer.bn",
        "tests/grammar/invalid/for-markers-out-of-order.bn",
        "tests/grammar/invalid/increment-on-literal.bn",
        "tests/grammar/invalid/increment-chained.bn",
        "tests/grammar/invalid/increment-adjacent-minus.bn",
        "tests/grammar/invalid/override-keyword-order.bn",
        "tests/grammar/invalid/super-as-value.bn",
        "tests/grammar/invalid/super-member-as-value.bn",
    ] {
        assert!(parse_path(path).is_err(), "{path} must fail parsing");
    }
}

/// (compound operator, (binary operator, reads the target, adds 1)).
type IncrementShape<'a> = (&'a str, Option<(&'a str, bool, bool)>);

#[test]
fn increment_statement_desugars_to_compound_assignment() {
    let source = SourceFile::new(
        "increment.bn",
        "FUNCTION Start() AS VOID\nLET i AS INTEGER = 0\ni++\nSELF.count--\nEND FUNCTION\n",
    );
    let tokens = lex(&source).expect("lex increment statements");
    let program = parse(&tokens).expect("parse increment statements");
    let Item::Declaration {
        kind: DeclarationKind::Function,
        statements,
        ..
    } = &program.items[0]
    else {
        panic!("expected Start");
    };
    // `t++` is `t += 1`, which is `t = t + 1` (0.7.md, "Compound
    // assignment"): the statement keeps the compound operator, and its value
    // is the binary whose left operand reads the target.
    let shapes: Vec<IncrementShape<'_>> = statements
        .iter()
        .filter_map(|statement| match statement {
            Statement::Assignment {
                target,
                operator,
                value,
                ..
            } => Some((
                operator.as_str(),
                match &value.kind {
                    ExpressionKind::Binary {
                        operator: binary,
                        left,
                        right,
                    } => Some((
                        binary.as_str(),
                        format!("{:?}", left.kind) == format!("{:?}", target.kind),
                        matches!(&right.kind, ExpressionKind::Literal(bn_frontend::ast::Literal::Integer(one)) if one == "1"),
                    )),
                    _ => None,
                },
            )),
            _ => None,
        })
        .collect();
    assert_eq!(
        shapes,
        vec![
            ("PlusAssign", Some(("Plus", true, true))),
            ("MinusAssign", Some(("Minus", true, true)))
        ]
    );
}

#[test]
fn increment_expressions_parse_prefix_and_postfix_before_binary_operators() {
    let source = SourceFile::new("expression.bn", "++a * b--\n");
    let tokens = lex(&source).expect("lex expression");
    let expression = parse_expression(&tokens).expect("parse expression");
    let ExpressionKind::Binary {
        operator,
        left,
        right,
    } = &expression.kind
    else {
        panic!("expected `(++a) * (b--)`");
    };
    assert_eq!(operator, "Star");
    assert!(matches!(
        left.kind,
        ExpressionKind::Increment {
            delta: 1,
            prefix: true,
            ..
        }
    ));
    assert!(matches!(
        right.kind,
        ExpressionKind::Increment {
            delta: -1,
            prefix: false,
            ..
        }
    ));
    for rejected in ["100++", "f()++", "a++++", "++a++", "a AS INTEGER ++"] {
        let source = SourceFile::new("rejected.bn", format!("{rejected}\n"));
        let tokens = lex(&source).expect("lex rejected expression");
        assert!(
            parse_expression(&tokens).is_err(),
            "{rejected} must be a syntax error"
        );
    }
}

#[test]
fn power_is_right_associative() {
    let source = SourceFile::new("expression.bn", "2 ** 3 ** 4\n");
    let tokens = lex(&source).expect("lex expression");
    let expression = parse_expression(&tokens).expect("parse expression");
    let ExpressionKind::Binary {
        operator, right, ..
    } = &expression.kind
    else {
        panic!("expected binary expression");
    };
    assert_eq!(operator, "Power");
    assert!(matches!(
        right.kind,
        ExpressionKind::Binary { ref operator, .. } if operator == "Power"
    ));
}

#[test]
fn binary_ast_preserves_the_exact_operator() {
    let source = SourceFile::new("expression.bn", "1 + 2 / 3 <> 4\n");
    let tokens = lex(&source).expect("lex expression");
    let expression = parse_expression(&tokens).expect("parse expression");
    let ExpressionKind::Binary {
        operator,
        left,
        right,
    } = &expression.kind
    else {
        panic!("expected inequality expression");
    };
    assert_eq!(operator, "NotEqual");
    assert!(matches!(left.kind, ExpressionKind::Binary { ref operator, .. } if operator == "Plus"));
    assert!(matches!(right.kind, ExpressionKind::Literal(_)));
}

#[test]
fn single_identifier_import_uses_an_alias() {
    let source = SourceFile::new(
        "main.bn",
        "IMPORT MeuMod AS Meu\nFUNCTION Start() AS VOID\nEND FUNCTION\n",
    );
    let tokens = lex(&source).expect("lex source");
    let program = parse(&tokens).expect("parse source");
    let Item::Import { path, alias, .. } = &program.items[0] else {
        panic!("expected import");
    };
    assert_eq!(path.as_slice(), ["MeuMod"]);
    assert_eq!(alias, "Meu");
}

#[test]
fn exported_module_constant_is_preserved_in_the_ast() {
    let source = SourceFile::new("constants.bn", "EXPORT CONST BLUE AS UINT32 = 0x0000FF\n");
    let tokens = lex(&source).expect("lex constant");
    let program = parse(&tokens).expect("parse constant");
    let Item::Constant {
        exported: true,
        name,
        type_ref,
        initializer,
        ..
    } = &program.items[0]
    else {
        panic!("expected exported constant");
    };
    assert_eq!(name, "BLUE");
    assert_eq!(type_ref.alternatives[0].name, "UINT32");
    assert!(matches!(initializer.kind, ExpressionKind::Literal(_)));
}

#[test]
fn class_extends_and_super_are_preserved_in_the_ast() {
    let source = SourceFile::new(
        "inheritance.bn",
        "CLASS Animal\nEND CLASS\nCLASS Dog EXTENDS Animal\nPUBLIC FUNCTION CONSTRUCTOR()\nSUPER()\nEND FUNCTION\nEND CLASS\n",
    );
    let tokens = lex(&source).expect("lex source");
    let program = parse(&tokens).expect("parse source");
    let Item::Declaration {
        base_class: Some(base_class),
        statements,
        ..
    } = &program.items[1]
    else {
        panic!("expected derived class");
    };
    assert_eq!(base_class.alternatives[0].name, "Animal");
    let Some(Statement::MemberFunction {
        body: Some(body), ..
    }) = statements.first()
    else {
        panic!("expected constructor");
    };
    let Some(Statement::Call { expression, .. }) = body.statements.first() else {
        panic!("expected SUPER call");
    };
    assert!(matches!(
        expression.kind,
        ExpressionKind::Call { ref callee, .. } if matches!(callee.kind, ExpressionKind::Super)
    ));
}

#[test]
fn class_implements_a_qualified_interface_name() {
    let source = SourceFile::new(
        "qualified-interface.bn",
        "IMPORT Pets AS Pets\nCLASS Dog IMPLEMENTS Pets.Named\nPUBLIC FUNCTION Name() AS STRING\nRETURN \"Puck\"\nEND FUNCTION\nEND CLASS\n",
    );
    let tokens = lex(&source).expect("lex source");
    let program = parse(&tokens).expect("parse source");
    let Item::Declaration { interfaces, .. } = &program.items[1] else {
        panic!("expected class declaration");
    };
    assert_eq!(interfaces.as_slice(), ["Pets.Named"]);
}

#[test]
fn sizeof_is_a_primary_form() {
    let source = SourceFile::new("expression.bn", "SIZEOF(1)\n");
    let tokens = lex(&source).expect("lex expression");
    let expression = parse_expression(&tokens).expect("parse expression");
    assert!(matches!(expression.kind, ExpressionKind::SizeOf { .. }));
}

#[test]
fn loop_body_is_nested_in_the_ast() {
    let source = SourceFile::new(
        "loop.bn",
        "FUNCTION Start() AS VOID\nWHILE TRUE\nPRINT 1\nPRINT 2\nEND WHILE\nEND FUNCTION\n",
    );
    let tokens = lex(&source).expect("lex example");
    let program = parse(&tokens).expect("parse example");
    let Some(Item::Declaration { statements, .. }) = program.items.iter().find(|item| {
        matches!(
            item,
            Item::Declaration {
                kind: DeclarationKind::Function,
                ..
            }
        )
    }) else {
        panic!("expected function declaration");
    };
    let Some(Statement::While { body, .. }) = statements
        .iter()
        .find(|statement| matches!(statement, Statement::While { .. }))
    else {
        panic!("expected while statement");
    };
    assert_eq!(body.statements.len(), 2);
}

#[test]
fn function_signature_preserves_parameters_and_return_type() {
    let source = SourceFile::new(
        "signature.bn",
        "FUNCTION IsPositive(value AS FLOAT, label AS STRING) AS BOOLEAN\nRETURN TRUE\nEND FUNCTION\n",
    );
    let tokens = lex(&source).expect("lex source");
    let program = parse(&tokens).expect("parse source");
    let Item::Declaration {
        signature: Some(signature),
        ..
    } = &program.items[0]
    else {
        panic!("expected function signature");
    };
    assert_eq!(signature.parameters.len(), 2);
    assert_eq!(
        signature.parameters[0].type_ref.alternatives[0].name,
        "FLOAT"
    );
    assert_eq!(
        signature.parameters[1].type_ref.alternatives[0].name,
        "STRING"
    );
    assert_eq!(signature.return_type.alternatives[0].name, "BOOLEAN");
}

#[test]
fn binding_preserves_its_initializer_expression() {
    let source = SourceFile::new(
        "binding.bn",
        "FUNCTION Start() AS VOID\nLET value AS INTEGER = 2 ** 3\nEND FUNCTION\n",
    );
    let tokens = lex(&source).expect("lex source");
    let program = parse(&tokens).expect("parse source");
    let Item::Declaration { statements, .. } = &program.items[0] else {
        panic!("expected function");
    };
    let Statement::Binding {
        initializer: Some(expression),
        ..
    } = &statements[0]
    else {
        panic!("expected initializer");
    };
    assert!(matches!(expression.kind, ExpressionKind::Binary { .. }));
}

#[test]
fn multi_binding_let_preserves_names_and_initializers() {
    let source = SourceFile::new(
        "binding.bn",
        "FUNCTION Start() AS VOID\nLET first, second AS INTEGER = 1, 2\nEND FUNCTION\n",
    );
    let tokens = lex(&source).expect("lex source");
    let program = parse(&tokens).expect("parse source");
    let Item::Declaration { statements, .. } = &program.items[0] else {
        panic!("expected function");
    };
    let Statement::Binding {
        name,
        additional_names,
        additional_initializers,
        ..
    } = &statements[0]
    else {
        panic!("expected binding");
    };
    assert_eq!(name, "first");
    assert_eq!(additional_names, &["second"]);
    assert_eq!(additional_initializers.len(), 1);
}

#[test]
fn vector_and_new_initializers_preserve_their_ast_nodes() {
    let source = SourceFile::new(
        "allocations.bn",
        "FUNCTION Start() AS VOID\nLET values AS INTEGER[2] = [1, 2]\nLET pointer AS POINTER TO INTEGER[2] = NEW INTEGER[2]\nEND FUNCTION\n",
    );
    let tokens = lex(&source).expect("lex source");
    let program = parse(&tokens).expect("parse source");
    let Item::Declaration { statements, .. } = &program.items[0] else {
        panic!("expected function");
    };
    let Statement::Binding {
        initializer: Some(vector),
        ..
    } = &statements[0]
    else {
        panic!("expected vector initializer");
    };
    assert!(matches!(vector.kind, ExpressionKind::Vector { .. }));
    let Statement::Binding {
        initializer: Some(allocation),
        ..
    } = &statements[1]
    else {
        panic!("expected allocation initializer");
    };
    assert!(matches!(allocation.kind, ExpressionKind::New { .. }));
}

#[test]
fn declaration_preserves_export_and_vector_dimensions() {
    let source = SourceFile::new(
        "export.bn",
        "EXPORT STRUCT Matrix\nvalues AS INTEGER[2][3]\nEND STRUCT\n",
    );
    let tokens = lex(&source).expect("lex source");
    let program = parse(&tokens).expect("parse source");
    let Item::Declaration {
        exported,
        statements,
        ..
    } = &program.items[0]
    else {
        panic!("expected declaration");
    };
    assert!(exported);
    let Statement::Binding { type_ref, .. } = &statements[0] else {
        panic!("expected field");
    };
    let dimensions = &type_ref.alternatives[0].dimensions;
    assert!(matches!(
        dimensions.as_slice(),
        [
            VectorDimension::Literal { value: first, .. },
            VectorDimension::Literal { value: second, .. }
        ] if *first == 2 && *second == 3
    ));
}

#[test]
fn test_parser_vector_variable_size() {
    let source = SourceFile::new(
        "vector-size.bn",
        "FUNCTION Start() AS VOID\nLET n AS INTEGER = 4\nLET v AS INTEGER[n]\nEND FUNCTION\n",
    );
    let tokens = lex(&source).expect("lex source");
    let program = parse(&tokens).expect("parse source");
    let Item::Declaration { statements, .. } = &program.items[0] else {
        panic!("expected function");
    };
    let Statement::Binding { type_ref, .. } = &statements[1] else {
        panic!("expected binding");
    };
    let [VectorDimension::Expression(expression)] = type_ref.alternatives[0].dimensions.as_slice()
    else {
        panic!("expected expression dimension");
    };
    assert!(matches!(
        expression.kind,
        ExpressionKind::Name { ref name } if name == "n"
    ));
}

#[test]
fn language_tour_preserves_start_return() {
    let text = fs::read_to_string("examples/language-tour.bn").expect("read language tour");
    let source = SourceFile::new("examples/language-tour.bn", text);
    let tokens = lex(&source).expect("lex language tour");
    let program = parse(&tokens).expect("parse language tour");
    let Item::Declaration {
        name, statements, ..
    } = program
        .items
        .iter()
        .find(|item| matches!(item, Item::Declaration { name, .. } if name == "Start"))
        .expect("Start declaration")
    else {
        panic!("expected Start declaration");
    };
    assert_eq!(name, "Start");
    assert!(matches!(statements.last(), Some(Statement::Return { .. })));
}

#[test]
fn if_branches_are_separate_blocks() {
    let source = SourceFile::new(
        "if.bn",
        "FUNCTION Start() AS VOID\nIF TRUE THEN\nPRINT \"yes\"\nELSE IF FALSE THEN\nPRINT \"maybe\"\nELSE\nPRINT \"no\"\nEND IF\nEND FUNCTION\n",
    );
    let tokens = lex(&source).expect("lex source");
    let program = parse(&tokens).expect("parse source");
    let Item::Declaration { statements, .. } = &program.items[0] else {
        panic!("expected function");
    };
    let Statement::If {
        branches,
        otherwise: Some(otherwise),
        ..
    } = &statements[0]
    else {
        panic!("expected if");
    };
    assert_eq!(branches.len(), 2);
    assert_eq!(branches[0].body.statements.len(), 1);
    assert_eq!(otherwise.statements.len(), 1);
}

#[test]
fn new_expression_enforces_numeric_and_class_forms() {
    for invalid in [
        "NEW INTEGER()\n",
        "NEW Box\n",
        "NEW STRING(1)\n",
        "NEW BOOLEAN\n",
        "NEW Box[2]\n",
    ] {
        let source = SourceFile::new("invalid-new.bn", invalid);
        let tokens = lex(&source).expect("lex NEW expression");
        assert!(parse_expression(&tokens).is_err(), "{invalid:?} must fail");
    }

    let source = SourceFile::new("qualified-new.bn", "NEW Models.Box(1)\n");
    let tokens = lex(&source).expect("lex qualified NEW");
    let expression = parse_expression(&tokens).expect("parse qualified NEW");
    assert!(matches!(
        expression.kind,
        ExpressionKind::New { ref type_name, .. } if type_name == "Models.Box"
    ));
}

#[test]
fn expression_slice_without_eof_terminates_on_dangling_paren() {
    let source = SourceFile::new("dangling.bn", "(");
    let tokens = lex(&source).expect("lex");
    let paren_only = &tokens[..1];
    assert!(parse_expression(paren_only).is_err());
}

#[test]
fn empty_expression_slice_is_an_error_not_a_panic() {
    assert!(parse_expression(&[]).is_err());
}

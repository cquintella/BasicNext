// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

use bn_frontend::lexer::lex;
use bn_frontend::module_graph::{load, load_with_overlays, spell_diagnostic_text};
use bn_frontend::parser::parse;
use bn_frontend::semantic::{
    analyze, analyze_modules, analyze_modules_with_warnings, analyze_with_warnings,
};
use bn_source::SourceFile;
use bn_types::{IntegerType, PointerLength, Type};
use std::fs;
use std::path::Path;

fn analyze_path(path: &str) -> bn_frontend::semantic::SemanticModel {
    let graph = load(Path::new(path)).expect("load source");
    let models = analyze_modules(&graph).expect("analyze source");
    let index = usize::try_from(graph.root.0).expect("root index");
    models.into_iter().nth(index).expect("root model")
}

#[test]
fn duplicate_top_level_declaration_is_rejected() {
    let source = SourceFile::new(
        "duplicate.bn",
        "FUNCTION Start() AS VOID\nEND FUNCTION\nFUNCTION Start() AS VOID\nEND FUNCTION\n",
    );
    let tokens = lex(&source).expect("lex source");
    let program = parse(&tokens).expect("parse source");
    assert!(analyze(&program).is_err());
}

#[test]
fn increment_expression_has_the_target_type_and_rejects_non_numeric_or_const_targets() {
    let accepted = SourceFile::new(
        "increment.bn",
        "FUNCTION Start() AS VOID\nLET i AS INTEGER = 0\nLET x AS INTEGER = i++ + ++i\nPRINT x\nEND FUNCTION\n",
    );
    let tokens = lex(&accepted).expect("lex source");
    let program = parse(&tokens).expect("parse source");
    assert!(analyze(&program).is_ok());
    for (name, body) in [
        ("string", "LET s AS STRING = \"a\"\nPRINT s++\n"),
        ("const", "CONST k AS INTEGER = 1\nPRINT ++k\n"),
        ("boolean", "LET b AS BOOLEAN = TRUE\nPRINT b--\n"),
    ] {
        let source = SourceFile::new(
            format!("{name}.bn"),
            format!("FUNCTION Start() AS VOID\n{body}END FUNCTION\n"),
        );
        let tokens = lex(&source).expect("lex source");
        let program = parse(&tokens).expect("parse source");
        assert!(analyze(&program).is_err(), "{name} target must be rejected");
    }
}

#[test]
fn duplicate_local_binding_is_rejected() {
    let source = SourceFile::new(
        "duplicate-local.bn",
        "FUNCTION Start() AS VOID\nLET x AS INTEGER = 1\nLET x AS INTEGER = 2\nEND FUNCTION\n",
    );
    let tokens = lex(&source).expect("lex source");
    let program = parse(&tokens).expect("parse source");
    assert!(analyze(&program).is_err());
}

#[test]
fn multi_binding_initializers_cannot_see_declared_names() {
    let source = SourceFile::new(
        "multi-scope.bn",
        "FUNCTION Start() AS VOID\nLET first, second AS INTEGER = second, 2\nEND FUNCTION\n",
    );
    let tokens = lex(&source).expect("lex source");
    let program = parse(&tokens).expect("parse source");
    let diagnostic = analyze(&program).expect_err("binding names must be out of scope");
    assert_eq!(diagnostic.code, "NAME_NOT_FOUND");
}

#[test]
fn multi_binding_initializer_count_must_match() {
    let source = SourceFile::new(
        "multi-count.bn",
        "FUNCTION Start() AS VOID\nLET first, second AS INTEGER = 1\nEND FUNCTION\n",
    );
    let tokens = lex(&source).expect("lex source");
    assert!(parse(&tokens).is_err());
}

#[test]
fn pointer_binding_requires_initializer() {
    let source = SourceFile::new(
        "pointer.bn",
        "FUNCTION Start() AS VOID\nLET address AS POINTER TO INTEGER\nEND FUNCTION\n",
    );
    let tokens = lex(&source).expect("lex source");
    let program = parse(&tokens).expect("parse source");
    assert!(analyze(&program).is_err());
}

#[test]
fn function_value_binding_requires_initializer() {
    let source = SourceFile::new(
        "function-value.bn",
        "FUNCTION Start() AS VOID\nLET transform AS FUNCTION(INTEGER) AS INTEGER\nEND FUNCTION\n",
    );
    let tokens = lex(&source).expect("lex source");
    let program = parse(&tokens).expect("parse source");
    assert!(analyze(&program).is_err());
}

#[test]
fn unknown_name_is_rejected() {
    let source = SourceFile::new(
        "unknown.bn",
        "FUNCTION Start() AS VOID\nPRINT missing\nEND FUNCTION\n",
    );
    let tokens = lex(&source).expect("lex source");
    let program = parse(&tokens).expect("parse source");
    let diagnostic = analyze(&program).expect_err("unknown name must fail");
    assert_eq!(diagnostic.code, "NAME_NOT_FOUND");
}

#[test]
fn bnmath_requires_an_explicit_import() {
    let source = SourceFile::new(
        "bnmath-import.bn",
        "FUNCTION Start() AS VOID\nPRINT BNMath.SQRT(1.0)\nEND FUNCTION\n",
    );
    let tokens = lex(&source).expect("lex source");
    let program = parse(&tokens).expect("parse source");
    let diagnostic = analyze(&program).expect_err("BNMath must require IMPORT");
    assert_eq!(diagnostic.code, "NAME_NOT_FOUND");
}

#[test]
fn accepted_host_members_have_exact_types() {
    analyze_path("tests/grammar/valid/host-capabilities.bn");
}

#[test]
fn host_net_identity_exposes_typed_address_namespace() {
    let source = SourceFile::new(
        "host-net.bn",
        "IMPORT HOST.Net AS Net\nFUNCTION Start() AS VOID\nLET address AS Net.Address\nEND FUNCTION\n",
    );
    let tokens = lex(&source).expect("lex source");
    let program = parse(&tokens).expect("parse source");
    analyze(&program).expect("HOST.Net.Address must resolve as a host type");
}

#[test]
fn host_argument_index_must_be_integer() {
    let source = SourceFile::new(
        "host-index.bn",
        "FUNCTION Start() AS VOID\nPRINT HOST.Args[\"0\"]\nEND FUNCTION\n",
    );
    let tokens = lex(&source).expect("lex source");
    let program = parse(&tokens).expect("parse source");
    let diagnostic = analyze(&program).expect_err("STRING host index must fail");
    assert_eq!(diagnostic.code, "TYPE_MISMATCH");
}

#[test]
fn withdrawn_host_main_is_rejected() {
    let source = SourceFile::new(
        "withdrawn.bn",
        "IMPORT HOST.Main AS main\nFUNCTION Start() AS VOID\nEND FUNCTION\n",
    );
    let tokens = lex(&source).expect("lex source");
    let program = parse(&tokens).expect("parse source");
    let diagnostic = analyze(&program).expect_err("HOST.Main must be withdrawn");
    assert_eq!(diagnostic.code, "NAME_NOT_FOUND");
}

#[test]
fn string_indices_are_read_only() {
    let source = SourceFile::new(
        "string-index.bn",
        "FUNCTION Start() AS VOID\nLET text AS STRING = \"a\"\ntext[0] = \"b\"\nEND FUNCTION\n",
    );
    let tokens = lex(&source).expect("lex source");
    let program = parse(&tokens).expect("parse source");
    let diagnostic = analyze(&program).expect_err("STRING index assignment must fail");
    assert_eq!(diagnostic.code, "TYPE_MISMATCH");
}

#[test]
fn temporal_math_conversions_have_exact_types() {
    analyze_path("tests/grammar/valid/bnmath-temporal.bn");
}

#[test]
fn former_math_namespace_is_rejected() {
    let source = SourceFile::new(
        "old-math.bn",
        "FUNCTION Start() AS VOID\nPRINT Math.SQRT(9.0)\nEND FUNCTION\n",
    );
    let tokens = lex(&source).expect("lex source");
    let program = parse(&tokens).expect("parse source");
    let diagnostic = analyze(&program).expect_err("Math is not the 0.1 numeric namespace");
    assert_eq!(diagnostic.code, "NAME_NOT_FOUND");
}

#[test]
fn const_cannot_be_reassigned() {
    let source = SourceFile::new(
        "const.bn",
        "FUNCTION Start() AS VOID\nCONST value AS INTEGER = 1\nvalue = 2\nEND FUNCTION\n",
    );
    let tokens = lex(&source).expect("lex source");
    let program = parse(&tokens).expect("parse source");
    let diagnostic = analyze(&program).expect_err("CONST assignment must fail");
    assert_eq!(diagnostic.code, "TYPE_MISMATCH");
}

#[test]
fn loop_control_requires_the_named_enclosing_loop() {
    let source = SourceFile::new(
        "control.bn",
        "FUNCTION Start() AS VOID\nCONTINUE FOR\nEND FUNCTION\n",
    );
    let tokens = lex(&source).expect("lex source");
    let program = parse(&tokens).expect("parse source");
    let diagnostic = analyze(&program).expect_err("orphan CONTINUE must fail");
    assert_eq!(diagnostic.code, "INVALID_LOOP_CONTROL");
}

#[test]
fn semantic_fixtures_are_rejected() {
    for path in [
        "tests/grammar/invalid/continue-outside-loop.bn",
        "tests/grammar/invalid/cross-type-equality.bn",
        "tests/grammar/invalid/duplicate-interface.bn",
        "tests/grammar/invalid/incompatible-override.bn",
        "tests/grammar/invalid/inheritance-cycle.bn",
        "tests/grammar/invalid/host-args-assignment.bn",
        "tests/grammar/invalid/host-args-index-assignment.bn",
        "tests/grammar/invalid/host-args-value.bn",
        "tests/grammar/invalid/invalid-stop-code.bn",
        "tests/grammar/invalid/nonvoid-bare-return.bn",
        "tests/grammar/invalid/out-of-range-exit-code.bn",
        "tests/grammar/invalid/private-base-member.bn",
        "tests/grammar/invalid/string-index-assignment.bn",
        "tests/grammar/invalid/super-as-value.bn",
        "tests/grammar/invalid/super-in-destructor.bn",
        "tests/grammar/invalid/super-not-first.bn",
        "tests/grammar/invalid/super-member-as-value.bn",
        "tests/grammar/invalid/uninitialized-pointer.bn",
        "tests/grammar/invalid/static-pointer-uninitialized.bn",
        "tests/grammar/invalid/void-return-value.bn",
        "tests/grammar/invalid/zero-for-step.bn",
        "tests/grammar/invalid/ragged-vector-literal.bn",
        "tests/grammar/invalid/vector-literal-unrelated-element.bn",
        "tests/grammar/invalid/removed-host-memory.bn",
        "tests/grammar/invalid/withdrawn-system-type.bn",
        "tests/grammar/invalid/withdrawn-argument-count.bn",
        "tests/grammar/invalid/withdrawn-argument.bn",
        "tests/grammar/invalid/withdrawn-console-statements.bn",
        "tests/grammar/invalid/float-try-parse.bn",
        "tests/grammar/invalid/len-on-boolean.bn",
        "tests/grammar/invalid/len-on-single-pointer.bn",
        "tests/grammar/invalid/sizeof-function-value.bn",
        "tests/grammar/invalid/beep-on-integer.bn",
        "tests/grammar/invalid/filesystem-unknown-mode.bn",
        "tests/grammar/invalid/filesystem-seek.bn",
        "tests/grammar/invalid/filesystem-directory-api.bn",
        "tests/grammar/invalid/local-vector-negative-dimension.bn",
        "tests/grammar/invalid/protected-outside-hierarchy.bn",
        "tests/grammar/invalid/override-required.bn",
        "tests/grammar/invalid/override-without-base.bn",
        "tests/grammar/invalid/module-constant-out-of-range.bn",
        "tests/grammar/invalid/module-constant-negative-unsigned.bn",
        "tests/grammar/invalid/float-binding-inexact-integer.bn",
        "tests/grammar/invalid/inexact-integer-literal-float.bn",
        "tests/grammar/invalid/gcd-uint64-argument.bn",
        "tests/grammar/invalid/float-binding-integer-variable.bn",
        "tests/grammar/invalid/as-string-from-alternative.bn",
        "tests/grammar/invalid/literal-ambiguous-numeric-alternative.bn",
        "tests/grammar/invalid/alternative-duplicate-member.bn",
        "tests/grammar/invalid/alternative-narrowing-without-is.bn",
        "tests/grammar/invalid/invalid-alternative-cast.bn",
        "tests/grammar/invalid/error-without-initializer.bn",
        "tests/grammar/invalid/error-field-without-initializer.bn",
        "tests/grammar/invalid/error-vector-without-initializer.bn",
        "tests/grammar/invalid/parameter-assignment.bn",
        "tests/grammar/invalid/parameter-increment.bn",
        "tests/grammar/invalid/parameter-vector-element-assignment.bn",
        "tests/grammar/invalid/parameter-open-vector-element-assignment.bn",
        "tests/grammar/invalid/parameter-struct-field-assignment.bn",
        "tests/grammar/invalid/struct-literal-vector-element-short.bn",
        "tests/grammar/invalid/release-field.bn",
        "tests/grammar/invalid/release-static.bn",
        "tests/grammar/invalid/async-parameter-user-class-named-queue.bn",
    ] {
        let source = SourceFile::new(path, fs::read_to_string(path).expect("read fixture"));
        let tokens = lex(&source).expect("lex fixture");
        let program = parse(&tokens).expect("parse fixture");
        assert!(
            analyze(&program).is_err(),
            "{path} must fail semantic analysis"
        );
    }
}

#[test]
fn host_args_index_assignment_reports_immutability() {
    let text = "FUNCTION Start() AS VOID\nHOST.Args[0] = \"changed\"\nEND FUNCTION\n";
    let error = analyze_text(text).expect_err("HOST.Args entries are immutable");
    assert_eq!(error.code, "TYPE_MISMATCH");
    let start = error.span.start.offset;
    let end = error.span.end.offset;
    assert_eq!(&text[start..end], "HOST.Args[0]");
}

#[test]
fn alternative_type_accepts_declared_singleton_values() {
    let source = SourceFile::new(
        "alternative.bn",
        "FUNCTION Start() AS VOID\nLET value AS STRING OR NULL = NULL\nEND FUNCTION\n",
    );
    let tokens = lex(&source).expect("lex source");
    let program = parse(&tokens).expect("parse source");
    analyze(&program).expect("declared NULL alternative must be accepted");
}

#[test]
fn duplicate_alternative_type_is_rejected() {
    let source = SourceFile::new(
        "duplicate-alternative.bn",
        "FUNCTION Start() AS VOID\nLET value AS INTEGER OR INTEGER = 1\nEND FUNCTION\n",
    );
    let tokens = lex(&source).expect("lex source");
    let program = parse(&tokens).expect("parse source");
    assert!(analyze(&program).is_err());
}

#[test]
fn is_test_requires_a_declared_alternative() {
    let source = SourceFile::new(
        "invalid-is.bn",
        "FUNCTION Start() AS VOID\nLET value AS STRING = \"text\"\nIF value IS NULL THEN\nPRINT value\nEND IF\nEND FUNCTION\n",
    );
    let tokens = lex(&source).expect("lex source");
    let program = parse(&tokens).expect("parse source");
    let diagnostic = analyze(&program).expect_err("undeclared NULL alternative must fail");
    assert_eq!(diagnostic.code, "INVALID_ALTERNATIVE_USE");
}

#[test]
fn direct_function_calls_validate_argument_count_and_type() {
    let source = SourceFile::new(
        "call.bn",
        "FUNCTION Double(value AS INTEGER) AS INTEGER\nRETURN value\nEND FUNCTION\nFUNCTION Start() AS VOID\nLET result AS INTEGER = Double(\"wrong\")\nEND FUNCTION\n",
    );
    let tokens = lex(&source).expect("lex source");
    let program = parse(&tokens).expect("parse source");
    let diagnostic = analyze(&program).expect_err("wrong function argument type must fail");
    assert_eq!(diagnostic.code, "TYPE_MISMATCH");
}

#[test]
fn error_return_narrows_the_rest_of_the_block() {
    let graph = load(Path::new("tests/grammar/valid/error-return-narrow.bn")).expect("load source");
    analyze_modules(&graph).expect("IF IS Error THEN RETURN must narrow");
}

#[test]
fn statement_after_return_is_rejected_as_unreachable() {
    let source = SourceFile::new(
        "unreachable.bn",
        "FUNCTION Start() AS VOID\nRETURN\nPRINT \"never\"\nEND FUNCTION\n",
    );
    let tokens = lex(&source).expect("lex source");
    let program = parse(&tokens).expect("parse source");
    let diagnostic = analyze(&program).expect_err("unreachable statement must fail");
    assert_eq!(diagnostic.code, "UNREACHABLE_CODE");
}

#[test]
fn warning_analysis_collects_unreachable_without_failing_model() {
    let source = SourceFile::new(
        "unreachable-warning.bn",
        "FUNCTION Start() AS VOID\nRETURN\nPRINT \"never\"\nEND FUNCTION\n",
    );
    let tokens = lex(&source).expect("lex source");
    let program = parse(&tokens).expect("parse source");
    let analysis = analyze_with_warnings(&program).expect("warning analysis");
    assert_eq!(analysis.warnings.len(), 1);
    assert_eq!(analysis.warnings[0].code, "UNREACHABLE_CODE");
}

#[test]
fn return_value_must_match_function_type() {
    let source = SourceFile::new(
        "return-type.bn",
        "FUNCTION Start() AS INTEGER\nRETURN \"wrong\"\nEND FUNCTION\n",
    );
    let tokens = lex(&source).expect("lex source");
    let program = parse(&tokens).expect("parse source");
    let diagnostic = analyze(&program).expect_err("wrong return type must fail");
    assert_eq!(diagnostic.code, "TYPE_MISMATCH");
}

#[test]
fn declared_numeric_values_do_not_convert_implicitly() {
    let source = SourceFile::new(
        "numeric.bn",
        "FUNCTION Start() AS VOID\nLET narrow AS INT16 = 1\nLET wide AS INT32 = narrow\nEND FUNCTION\n",
    );
    let tokens = lex(&source).expect("lex source");
    let program = parse(&tokens).expect("parse source");
    let diagnostic = analyze(&program).expect_err("implicit numeric conversion must fail");
    assert_eq!(diagnostic.code, "TYPE_MISMATCH");
}

#[test]
fn static_field_uses_type_default_when_initializer_is_omitted() {
    let source = SourceFile::new(
        "static.bn",
        "CLASS Counter\nPUBLIC STATIC value AS INTEGER\nEND CLASS\nFUNCTION Start() AS VOID\nPRINT Counter.value\nEND FUNCTION\n",
    );
    let tokens = lex(&source).expect("lex source");
    let program = parse(&tokens).expect("parse source");
    analyze(&program).expect("defaultable STATIC INTEGER may omit initializer");
}

#[test]
fn static_pointer_field_still_requires_an_initializer() {
    let source = SourceFile::new(
        "static-pointer.bn",
        "CLASS Holder\nSTATIC slot AS POINTER TO INTEGER\nEND CLASS\n",
    );
    let tokens = lex(&source).expect("lex source");
    let program = parse(&tokens).expect("parse source");
    let diagnostic = analyze(&program).expect_err("STATIC POINTER requires an initializer");
    assert_eq!(diagnostic.code, "TYPE_MISMATCH");
}

#[test]
fn class_member_names_are_unique() {
    let source = SourceFile::new(
        "members.bn",
        "CLASS Counter\nPUBLIC value AS INTEGER = 0\nPRIVATE value AS INTEGER = 1\nEND CLASS\n",
    );
    let tokens = lex(&source).expect("lex source");
    let program = parse(&tokens).expect("parse source");
    let diagnostic = analyze(&program).expect_err("duplicate member must fail");
    assert_eq!(diagnostic.code, "DUPLICATE_NAME");
}

#[test]
fn class_must_implement_a_declared_interface() {
    let source = SourceFile::new("interface.bn", "CLASS Box IMPLEMENTS Missing\nEND CLASS\n");
    let tokens = lex(&source).expect("lex source");
    let program = parse(&tokens).expect("parse source");
    let diagnostic = analyze(&program).expect_err("unknown interface must fail");
    assert_eq!(diagnostic.code, "NAME_NOT_FOUND");
}

#[test]
fn class_implementation_requires_public_interface_method() {
    let source = SourceFile::new(
        "implementation.bn",
        "INTERFACE Named\nFUNCTION Name() AS STRING\nEND INTERFACE\nCLASS Box IMPLEMENTS Named\nPRIVATE FUNCTION Name() AS STRING\nRETURN \"box\"\nEND FUNCTION\nEND CLASS\n",
    );
    let tokens = lex(&source).expect("lex source");
    let program = parse(&tokens).expect("parse source");
    let diagnostic = analyze(&program).expect_err("private implementation must fail");
    assert_eq!(diagnostic.code, "TYPE_MISMATCH");
}

#[test]
fn nonvoid_function_may_return_after_an_intermediate_if() {
    let source = SourceFile::new(
        "return-after-if.bn",
        "FUNCTION Value(flag AS BOOLEAN) AS INTEGER\nIF flag THEN\nPRINT \"yes\"\nEND IF\nRETURN 1\nEND FUNCTION\n",
    );
    let tokens = lex(&source).expect("lex source");
    let program = parse(&tokens).expect("parse source");
    analyze(&program).expect("the final RETURN covers every path");
}

#[test]
fn arithmetic_operator_rules_are_checked() {
    let valid = SourceFile::new(
        "numeric-operators.bn",
        "FUNCTION Start() AS VOID\nLET quotient AS FLOAT = 5 / 2\nLET flags AS BYTE = 1\nLET mask AS BYTE = 2\nLET combined AS BYTE = flags OR mask\nEND FUNCTION\n",
    );
    let tokens = lex(&valid).expect("lex valid source");
    let program = parse(&tokens).expect("parse valid source");
    analyze(&program).expect("numeric operators must have their documented types");

    let invalid = SourceFile::new(
        "invalid-operator.bn",
        "FUNCTION Start() AS VOID\nLET result AS BOOLEAN = TRUE + FALSE\nEND FUNCTION\n",
    );
    let tokens = lex(&invalid).expect("lex invalid source");
    let program = parse(&tokens).expect("parse invalid source");
    assert_eq!(
        analyze(&program)
            .expect_err("BOOLEAN addition must fail")
            .code,
        "TYPE_MISMATCH"
    );
}

#[expect(
    clippy::unwrap_in_result,
    reason = "test helper: a failed set-up is a failed test"
)]
fn analyze_text(text: &str) -> Result<bn_frontend::semantic::SemanticModel, bn_diag::Diagnostic> {
    let source = SourceFile::new("semantic-test.bn", text);
    let tokens = lex(&source).expect("lex source");
    let program = parse(&tokens).expect("parse source");
    analyze(&program)
}

#[test]
fn constructors_private_members_and_interface_upcasts_are_resolved() {
    analyze_text(
        "INTERFACE Valued\nFUNCTION Value() AS INTEGER\nEND INTERFACE\nCLASS Counter IMPLEMENTS Valued\nPRIVATE value AS INTEGER = 0\nPUBLIC FUNCTION CONSTRUCTOR(initial AS INTEGER)\nSELF.value = initial\nEND FUNCTION\nPUBLIC FUNCTION Value() AS INTEGER\nRETURN SELF.value\nEND FUNCTION\nEND CLASS\nFUNCTION Start() AS VOID\nLET counter AS Counter = NEW Counter(1)\nLET valued AS Valued = counter\nPRINT valued.Value()\nEND FUNCTION\n",
    )
    .expect("object semantics must resolve");

    let error = analyze_text(
        "CLASS Box\nPRIVATE value AS INTEGER = 0\nPUBLIC FUNCTION CONSTRUCTOR()\nEND FUNCTION\nEND CLASS\nFUNCTION Start() AS VOID\nLET box AS Box = NEW Box()\nPRINT box.value\nEND FUNCTION\n",
    )
    .expect_err("private field access must fail");
    assert_eq!(error.code, "PRIVATE_ACCESS");
}

#[test]
fn constructor_targets_and_arguments_are_checked() {
    for (text, code) in [
        (
            "STRUCT Point\nX AS INTEGER\nEND STRUCT\nFUNCTION Start() AS VOID\nLET point AS Point = NEW Point()\nEND FUNCTION\n",
            "INVALID_CONSTRUCTOR",
        ),
        (
            "CLASS Box\nPUBLIC FUNCTION CONSTRUCTOR(value AS INTEGER)\nEND FUNCTION\nEND CLASS\nFUNCTION Start() AS VOID\nLET box AS Box = NEW Box(\"bad\")\nEND FUNCTION\n",
            "INVALID_CONSTRUCTOR",
        ),
        (
            "CLASS Box\nEND CLASS\nFUNCTION Start() AS VOID\nLET box AS Box = NEW Box()\nEND FUNCTION\n",
            "PRIVATE_ACCESS",
        ),
    ] {
        assert_eq!(analyze_text(text).expect_err("invalid NEW").code, code);
    }
}

#[test]
fn pointer_shapes_allocation_sizes_and_delete_targets_are_checked() {
    let model = analyze_text(
        "CLASS Box\nPUBLIC FUNCTION CONSTRUCTOR()\nEND FUNCTION\nEND CLASS\nFUNCTION Start() AS VOID\nLET one AS POINTER TO INTEGER = NEW INTEGER\nLET fixed AS POINTER TO INTEGER[2] = NEW INTEGER[2]\nLET dynamic AS POINTER TO INTEGER[] = NEW INTEGER[2]\nLET count AS INTEGER = 2\nLET checked AS POINTER TO INTEGER[2] = NEW INTEGER[count]\nLET optional AS POINTER TO INTEGER OR NULL = NULL\nLET box AS Box = NEW Box()\nIF optional IS POINTER TO INTEGER THEN\nPRINT optional[0]\nEND IF\nRELEASE one\nRELEASE fixed\nRELEASE dynamic\nRELEASE checked\nRELEASE optional\nRELEASE box\nEND FUNCTION\n",
    )
    .expect("valid pointer shapes");
    assert!(model.symbols.iter().any(|symbol| matches!(
        symbol.ty,
        Type::Pointer {
            length: PointerLength::Fixed(2),
            ..
        }
    )));

    for (text, code) in [
        (
            "FUNCTION Start() AS VOID\nLET bad AS POINTER TO STRING = NEW INTEGER\nEND FUNCTION\n",
            "INVALID_POINTER_TYPE",
        ),
        (
            "FUNCTION Start() AS VOID\nLET size AS FLOAT = 2.0\nLET bad AS POINTER TO INTEGER[] = NEW INTEGER[size]\nEND FUNCTION\n",
            "ALLOCATION_SIZE_INVALID",
        ),
        (
            "FUNCTION Start() AS VOID\nLET bad AS POINTER TO INTEGER[2] = NEW INTEGER[3]\nEND FUNCTION\n",
            "POINTER_LENGTH_MISMATCH",
        ),
    ] {
        assert_eq!(
            analyze_text(text).expect_err("invalid pointer use").code,
            code
        );
    }
}

#[test]
fn local_vector_dimensions_require_non_negative_integer_values() {
    analyze_text(
        "FUNCTION Start() AS VOID\nLET count AS INTEGER = 0\nLET values AS INTEGER[count]\nEND FUNCTION\n",
    )
    .expect("zero-length local vector is valid");

    for (text, code) in [
        (
            "FUNCTION Start() AS VOID\nLET count AS FLOAT = 2.0\nLET values AS INTEGER[count]\nEND FUNCTION\n",
            "INVALID_VECTOR_DIMENSION",
        ),
        (
            "FUNCTION Start() AS VOID\nLET values AS INTEGER[-1]\nEND FUNCTION\n",
            "INVALID_VECTOR_DIMENSION",
        ),
        (
            "FUNCTION Start() AS VOID\nLET values AS INTEGER[2147483648]\nEND FUNCTION\n",
            "NUMERIC_OVERFLOW",
        ),
    ] {
        assert_eq!(
            analyze_text(text)
                .expect_err("invalid vector dimension must fail")
                .code,
            code
        );
    }
}

#[test]
fn pointer_types_accept_declared_named_elements() {
    analyze_text(
        "CLASS Box\nPUBLIC FUNCTION CONSTRUCTOR()\nEND FUNCTION\nEND CLASS\nFUNCTION Keep(value AS POINTER TO Box) AS POINTER TO Box\nRETURN value\nEND FUNCTION\nFUNCTION Start() AS VOID\nLET value AS POINTER TO Box OR NULL = NULL\nIF value IS POINTER TO Box THEN\nRELEASE value\nEND IF\nEND FUNCTION\n",
    )
    .expect("declared named pointer element");

    let error = analyze_text(
        "FUNCTION Start() AS VOID\nLET value AS POINTER TO Missing OR NULL = NULL\nEND FUNCTION\n",
    )
    .expect_err("unknown named pointer element");
    assert_eq!(error.code, "UNKNOWN_TYPE");
}

#[test]
fn void_pointer_has_c_style_conversion_and_requires_a_typed_dereference() {
    analyze_text(
        "FUNCTION Start() AS VOID\nLET typed AS POINTER TO INTEGER = NEW INTEGER\nLET opaque AS POINTER TO VOID = typed\nLET restored AS POINTER TO INTEGER = opaque\nIF opaque IS POINTER TO VOID THEN\nrestored[0] = 1\nEND IF\nRELEASE opaque\nEND FUNCTION\n",
    )
    .expect("C-style void pointer conversions");

    let error = analyze_text(
        "FUNCTION Start() AS VOID\nLET typed AS POINTER TO INTEGER = NEW INTEGER\nLET opaque AS POINTER TO VOID = typed\nPRINT opaque[0]\nEND FUNCTION\n",
    )
    .expect_err("opaque pointer indexing");
    assert_eq!(error.code, "TYPE_MISMATCH");
}

#[test]
fn exact_temporal_types_and_host_clock_survive_name_collisions() {
    analyze_text(
        "IMPORT HOST.Clock AS HostClock\nCLASS Clock\nEND CLASS\nFUNCTION Start() AS VOID\nLET timestamp AS TIMESTAMP = HostClock.Now()\nLET date AS DATE = Date.Parse(\"2026-08-22\")\nLET time AS TIME = Time.Parse(\"10:20:30.000\")\nLET zone AS TIMEZONE = TimeZone.Parse(\"America/Sao_Paulo\")\nLET parsed AS TIMESTAMP = Timestamp.Parse(\"2026-08-22T10:20:30.000Z\")\nLET rendered AS STRING = Timestamp.Format(parsed)\nLET elapsed AS INT64 = HostClock.Timer()\nEND FUNCTION\n",
    )
    .expect("temporal namespaces and HOST.Clock must retain exact types");
}

#[test]
fn host_clock_old_member_names_are_rejected() {
    for member in ["Timestamp", "Monotonic"] {
        let source = format!(
            "IMPORT HOST.Clock AS Clock\nFUNCTION Start() AS VOID\nPRINT Clock.{member}()\nEND FUNCTION\n"
        );
        let error = analyze_text(&source).expect_err("old HOST.Clock member must be rejected");
        assert_eq!(error.code, "NAME_NOT_FOUND");
    }
}

#[test]
fn len_and_sizeof_fixture_type_checks() {
    let path = "tests/grammar/valid/len-and-sizeof.bn";
    let source = SourceFile::new(path, fs::read_to_string(path).expect("read fixture"));
    let tokens = lex(&source).expect("lex fixture");
    let program = parse(&tokens).expect("parse fixture");
    analyze(&program).expect("LEN and SIZEOF core fixture must type-check");
}

#[test]
fn len_rejects_a_single_value_pointer() {
    let error = analyze_text(
        "FUNCTION Start() AS VOID\nLET value AS POINTER TO INTEGER = NEW INTEGER\nPRINT LEN(value)\nEND FUNCTION\n",
    )
    .expect_err("LEN requires a pointer region");
    assert_eq!(error.code, "TYPE_MISMATCH");
}

#[test]
fn struct_sizeof_uses_static_instance_layout() {
    let model = analyze_path("tests/grammar/valid/all-constructs.bn");
    assert_eq!(model.layouts.get("Point"), Some(&16));
}

#[test]
fn accepted_frontend_model_contains_no_unknown_type() {
    let model = analyze_path("examples/language-tour.bn");
    assert!(
        model
            .symbols
            .iter()
            .all(|symbol| !contains_unknown(&symbol.ty))
    );
    assert!(
        model
            .expressions
            .iter()
            .all(|expression| !contains_unknown(&expression.ty))
    );
}

fn contains_unknown(ty: &Type) -> bool {
    match ty {
        Type::Unknown => true,
        Type::Alternative(types) => types.iter().any(contains_unknown),
        Type::Function {
            parameters,
            return_type,
        } => parameters.iter().any(contains_unknown) || contains_unknown(return_type),
        Type::Vector { element, .. } | Type::Pointer { element, .. } => contains_unknown(element),
        _ => false,
    }
}

#[test]
fn compound_assignment_cannot_hide_a_result_conversion() {
    let source = SourceFile::new(
        "compound.bn",
        "FUNCTION Start() AS VOID\nLET value AS INTEGER = 4\nvalue /= 2\nEND FUNCTION\n",
    );
    let tokens = lex(&source).expect("lex source");
    let program = parse(&tokens).expect("parse source");
    assert_eq!(
        analyze(&program)
            .expect_err("INTEGER /= produces FLOAT and must fail")
            .code,
        "TYPE_MISMATCH"
    );
}

#[test]
fn interface_implementation_requires_the_exact_signature() {
    let source = SourceFile::new(
        "interface-signature.bn",
        "INTERFACE Named\nFUNCTION Name(prefix AS STRING) AS STRING\nEND INTERFACE\nCLASS Box IMPLEMENTS Named\nPUBLIC FUNCTION Name(prefix AS INTEGER) AS STRING\nRETURN \"box\"\nEND FUNCTION\nEND CLASS\n",
    );
    let tokens = lex(&source).expect("lex source");
    let program = parse(&tokens).expect("parse source");
    assert_eq!(
        analyze(&program)
            .expect_err("mismatched interface signature must fail")
            .code,
        "TYPE_MISMATCH"
    );
}

fn symbol_type<'a>(model: &'a bn_frontend::semantic::SemanticModel, name: &str) -> &'a Type {
    &model
        .symbols
        .iter()
        .find(|symbol| symbol.name == name)
        .unwrap_or_else(|| panic!("symbol '{name}' must be resolved"))
        .ty
}

#[test]
fn normalized_aliases_cannot_repeat_in_an_alternative() {
    for (left, right) in [("INTEGER", "INT32"), ("FLOAT", "FLOAT64")] {
        let source =
            format!("FUNCTION Start() AS VOID\nLET value AS {left} OR {right} = 1\nEND FUNCTION\n");
        let diagnostic = analyze_text(&source).expect_err("aliases denote one alternative type");
        assert_eq!(diagnostic.code, "TYPE_MISMATCH");
    }
}

#[test]
fn function_type_preserves_composed_pointer_types() {
    let model = analyze_text(
        "FUNCTION Identity(value AS POINTER TO INTEGER) AS POINTER TO INTEGER\n\
             RETURN value\n\
         END FUNCTION\n\
         FUNCTION Start() AS VOID\n\
             LET identity AS FUNCTION(POINTER TO INTEGER) AS POINTER TO INTEGER = Identity\n\
             LET pointer AS POINTER TO INTEGER = NEW INTEGER\n\
             LET same AS POINTER TO INTEGER = identity(pointer)\n\
         END FUNCTION\n",
    )
    .expect("FUNCTION types must retain their POINTER parameter and result");

    let pointer = Type::Pointer {
        element: Box::new(Type::Integer(IntegerType::Int32)),
        length: PointerLength::One,
    };
    assert_eq!(
        symbol_type(&model, "identity"),
        &Type::Function {
            parameters: vec![pointer.clone()],
            return_type: Box::new(pointer),
        }
    );
}

#[test]
fn vector_dimensions_are_exact_and_empty_literals_use_context() {
    let model = analyze_text(
        "FUNCTION Start() AS VOID\n\
             LET matrix AS INTEGER[2][3] = [[1, 2, 3], [4, 5, 6]]\n\
             LET empty AS INTEGER[0] = []\n\
         END FUNCTION\n",
    )
    .expect("matching dimensions and a context-typed empty vector must be accepted");

    assert_eq!(
        symbol_type(&model, "matrix"),
        &Type::Vector {
            element: Box::new(Type::Integer(IntegerType::Int32)),
            dimensions: vec![2, 3],
        }
    );
    assert_eq!(
        symbol_type(&model, "empty"),
        &Type::Vector {
            element: Box::new(Type::Integer(IntegerType::Int32)),
            dimensions: vec![0],
        }
    );
    assert!(
        model
            .expressions
            .iter()
            .all(|expression| expression.ty != Type::Unknown)
    );

    let diagnostic = analyze_text(
        "FUNCTION Start() AS VOID\n\
             LET matrix AS INTEGER[2][2] = [[1, 2]]\n\
         END FUNCTION\n",
    )
    .expect_err("a vector literal must match every declared dimension");
    assert_eq!(diagnostic.code, "TYPE_MISMATCH");
}

#[test]
fn calling_a_non_executable_value_is_rejected() {
    let diagnostic = analyze_text(
        "FUNCTION Start() AS VOID\n\
             LET value AS INTEGER = 1\n\
             value()\n\
         END FUNCTION\n",
    )
    .expect_err("an INTEGER value is not callable");
    assert_eq!(diagnostic.code, "NOT_CALLABLE");
}

#[test]
fn hexadecimal_pointer_length_is_a_fixed_length() {
    let model = analyze_text(
        "FUNCTION Start() AS VOID\n\
             LET memory AS POINTER TO INTEGER[0x10] = NEW INTEGER[0x10]\n\
         END FUNCTION\n",
    )
    .expect("hexadecimal integer literals are valid pointer lengths");

    assert_eq!(
        symbol_type(&model, "memory"),
        &Type::Pointer {
            element: Box::new(Type::Integer(IntegerType::Int32)),
            length: PointerLength::Fixed(16),
        }
    );
}

#[test]
fn override_diagnostics_name_the_rule() {
    for (path, code) in [
        (
            "tests/grammar/invalid/override-required.bn",
            "OVERRIDE_REQUIRED",
        ),
        (
            "tests/grammar/invalid/override-without-base.bn",
            "OVERRIDE_WITHOUT_BASE",
        ),
    ] {
        let source = SourceFile::new(path, fs::read_to_string(path).expect("read fixture"));
        let tokens = lex(&source).expect("lex fixture");
        let program = parse(&tokens).expect("parse fixture");
        let diagnostic = analyze(&program).expect_err("fixture must fail");
        assert_eq!(diagnostic.code, code, "{path}");
    }
}

#[test]
fn user_class_method_named_open_is_not_treated_as_filesystem_open() {
    let source = SourceFile::new(
        "door_open.bn",
        "CLASS Door\n    PUBLIC FUNCTION CONSTRUCTOR()\n    END FUNCTION\n    PUBLIC FUNCTION Open(name AS STRING, angle AS INTEGER) AS VOID\n        PRINT angle\n    END FUNCTION\nEND CLASS\nFUNCTION Start() AS VOID\n    LET d AS Door = NEW Door()\n    d.Open(\"front\", 90)\nEND FUNCTION\n",
    );
    let tokens = lex(&source).expect("lex source");
    let program = parse(&tokens).expect("parse source");
    assert!(
        analyze(&program).is_ok(),
        "user class method named Open must not trigger INVALID_FILE_MODE"
    );
}

#[test]
fn filesystem_open_rejects_invalid_file_mode() {
    let source = SourceFile::new(
        "invalid_fs_open.bn",
        "IMPORT HOST.FileSystem AS FS\nFUNCTION Start() AS VOID\n    LET f AS FS.File OR Error = FS.Open(\"file.txt\", 99)\nEND FUNCTION\n",
    );
    let tokens = lex(&source).expect("lex source");
    let program = parse(&tokens).expect("parse source");
    let diagnostic = analyze(&program).expect_err("FS.Open with invalid mode must fail");
    assert_eq!(diagnostic.code, "INVALID_FILE_MODE");
}

#[test]
fn bnsqlite_import_without_bndata_is_rejected_with_e0450() {
    let source = SourceFile::new(
        "sqlite_missing_bndata.bn",
        "IMPORT BNSqlite AS Sqlite\nFUNCTION Start() AS VOID\nEND FUNCTION\n",
    );
    let tokens = lex(&source).expect("lex source");
    let program = parse(&tokens).expect("parse source");
    let diagnostic = analyze(&program).expect_err("BNSqlite without BNData must fail");
    assert_eq!(diagnostic.code, "E0450");
}

#[test]
fn bnsqlite_companion_fixtures_validate_semantic_rules() {
    let missing_graph = load(Path::new(
        "tests/modules/bnsqlite-missing-companion/main.bn",
    ))
    .expect("load missing companion");
    let err = analyze_modules(&missing_graph).expect_err("must fail E0450");
    assert_eq!(err.diagnostic.code, "E0450");

    let ok_graph =
        load(Path::new("tests/modules/bnsqlite-companion/main.bn")).expect("load valid companion");
    let analysis = analyze_modules_with_warnings(&ok_graph).expect("valid companion");
    assert!(
        !analysis
            .warnings
            .iter()
            .any(|w| w.diagnostic.code == "UNUSED_IMPORT" && w.diagnostic.message.contains("Data")),
        "BNData required by BNSqlite must not be reported as UNUSED_IMPORT"
    );
}

/// Swift's ARC model (0.6.md, "Memory model (ARC)", "`RELEASE`"): a
/// parameter is constant, and `RELEASE` takes a local binding or a parameter,
/// never a field or a `STATIC`. Each fixture fails for that reason.
#[test]
fn constant_parameters_and_release_targets_follow_the_swift_model() {
    for (path, code, target) in [
        (
            "tests/grammar/invalid/parameter-assignment.bn",
            "TYPE_MISMATCH",
            "n",
        ),
        (
            "tests/grammar/invalid/parameter-increment.bn",
            "TYPE_MISMATCH",
            "n",
        ),
        (
            "tests/grammar/invalid/release-field.bn",
            "INVALID_RELEASE_TARGET",
            "h.slot",
        ),
        (
            "tests/grammar/invalid/release-static.bn",
            "INVALID_RELEASE_TARGET",
            "Registry.shared",
        ),
    ] {
        let text = fs::read_to_string(path).expect("read fixture");
        let source = SourceFile::new(path, &text);
        let tokens = lex(&source).expect("lex fixture");
        let program = parse(&tokens).expect("parse fixture");
        let error = analyze(&program).expect_err(path);
        assert_eq!(error.code, code, "{path}");
        let start = error.span.start.offset;
        let end = error.span.end.offset;
        assert_eq!(&text[start..end], target, "{path}");
    }
}

#[test]
fn host_env_without_import_is_rejected() {
    let path = "tests/grammar/invalid/env-without-import.bn";
    let text = fs::read_to_string(path).expect("read fixture");
    let source = SourceFile::new(path, &text);
    let tokens = lex(&source).expect("lex fixture");
    let program = parse(&tokens).expect("parse fixture");
    let error = analyze(&program).expect_err(path);
    assert_eq!(error.code, "NAME_NOT_FOUND");
    let start = error.span.start.offset;
    let end = error.span.end.offset;
    assert_eq!(&text[start..end], "HOST.Env");
}

#[test]
fn host_env_with_import_is_accepted() {
    let path = "tests/grammar/valid/env-import.bn";
    let source = SourceFile::new(path, fs::read_to_string(path).expect("read fixture"));
    let tokens = lex(&source).expect("lex fixture");
    let program = parse(&tokens).expect("parse fixture");
    analyze(&program).expect(path);
}

#[test]
fn vector_literal_elements_are_checked_against_the_declared_destination() {
    // The element that is not assignable is named; an integer literal
    // is not a FLOAT64 element (0.6.md C2 converts only a scalar binding
    // initializer) and must fit a narrower integer element.
    let path = "tests/grammar/invalid/vector-literal-unrelated-element.bn";
    let text = fs::read_to_string(path).expect("read fixture");
    let source = SourceFile::new(path, &text);
    let error = analyze(&parse(&lex(&source).expect("lex")).expect("parse"))
        .expect_err("an unrelated element must fail");
    assert_eq!(error.code, "TYPE_MISMATCH");
    let start = error.span.start.offset;
    let end = error.span.end.offset;
    assert_eq!(&text[start..end], "NEW Clock()");
    for (initializer, element) in [
        ("LET v AS FLOAT64[2] = [1.5, 2]", "2"),
        ("LET v AS INT8[2] = [1, 300]", "300"),
    ] {
        let text = format!("FUNCTION Start() AS VOID\n{initializer}\nPRINT v[0]\nEND FUNCTION\n");
        let error = analyze_text(&text).expect_err(initializer);
        assert_eq!(error.code, "TYPE_MISMATCH", "{initializer}");
        let start = error.span.start.offset;
        let end = error.span.end.offset;
        assert_eq!(
            &text[start..end],
            element,
            "{initializer}: {}",
            error.message
        );
    }
    analyze_text(
        "FUNCTION Start() AS VOID\nLET v AS INT64[2] = [1, 3000000000]\nPRINT v[1]\nEND FUNCTION\n",
    )
    .expect("literals that fit a wider element are accepted");
}

#[test]
fn async_function_parameter_count_and_types_are_validated() {
    let too_many = "ASYNC FUNCTION Nine(a AS INT32, b AS INT32, c AS INT32, d AS INT32, e AS INT32, f AS INT32, g AS INT32, h AS INT32, i AS INT32) AS VOID OR Error\nRETURN\nEND FUNCTION\nFUNCTION Start() AS VOID\nEND FUNCTION\n";
    let error = analyze_text(too_many).expect_err("more than 8 parameters must fail");
    assert_eq!(error.code, "TYPE_MISMATCH");
    let start = error.span.start.offset;
    let end = error.span.end.offset;
    assert!(too_many[start..end].starts_with("ASYNC FUNCTION Nine"));

    for (body, bad_param) in [
        (
            "ASYNC FUNCTION BadVec(v AS INT32[4]) AS VOID OR Error\nRETURN\nEND FUNCTION\nFUNCTION Start() AS VOID\nEND FUNCTION\n",
            "v AS INT32[4]",
        ),
        (
            "CLASS Person\nPUBLIC name AS STRING\nEND CLASS\nASYNC FUNCTION BadObj(p AS Person) AS VOID OR Error\nRETURN\nEND FUNCTION\nFUNCTION Start() AS VOID\nEND FUNCTION\n",
            "p AS Person",
        ),
        (
            "STRUCT Point\nx AS INTEGER\ny AS INTEGER\nEND STRUCT\nASYNC FUNCTION BadStruct(p AS Point) AS VOID OR Error\nRETURN\nEND FUNCTION\nFUNCTION Start() AS VOID\nEND FUNCTION\n",
            "p AS Point",
        ),
        (
            "ASYNC FUNCTION BadAlt(a AS INT32 OR STRING) AS VOID OR Error\nRETURN\nEND FUNCTION\nFUNCTION Start() AS VOID\nEND FUNCTION\n",
            "a AS INT32 OR STRING",
        ),
        (
            "IMPORT HOST.FileSystem AS FS\nASYNC FUNCTION BadHandle(f AS FS.File) AS VOID OR Error\nRETURN\nEND FUNCTION\nFUNCTION Start() AS VOID\nEND FUNCTION\n",
            "f AS FS.File",
        ),
    ] {
        let error = analyze_text(body).expect_err(bad_param);
        assert_eq!(error.code, "TYPE_MISMATCH", "{bad_param}");
        let start = error.span.start.offset;
        let end = error.span.end.offset;
        assert_eq!(&body[start..end], bad_param, "{bad_param}");
    }

    let valid = "ASYNC FUNCTION Good(a AS INT8, b AS FLOAT64, c AS STRING, d AS BOOLEAN) AS VOID OR Error\nRETURN\nEND FUNCTION\nFUNCTION Start() AS VOID\nEND FUNCTION\n";
    analyze_text(valid).expect("valid parameters must pass semantic analysis");

    analyze_path("tests/grammar/valid/dispatch-handle-arguments.bn");
}

#[test]
fn imported_module_diagnostics_use_that_modules_source_and_spelling() {
    let library = Path::new("/bn-module-semantic/lib.bn");
    let entry = Path::new("/bn-module-semantic/main.bn");
    let class =
        "EXPORT CLASS Box\n    PUBLIC FUNCTION CONSTRUCTOR()\n    END FUNCTION\nEND CLASS\n";
    let mut overlays = std::collections::BTreeMap::new();
    overlays.insert(library.to_path_buf(), class.into());
    overlays.insert(
        entry.to_path_buf(),
        "IMPORT lib AS L\nFUNCTION Start() AS VOID\n    LET box AS L.Box = 1\nEND FUNCTION\n"
            .into(),
    );
    let mut session = bn_frontend::frontend_session::FrontendSession::default();
    let graph = load_with_overlays(entry, &mut session, &overlays).expect("load");
    let error = analyze_modules(&graph).expect_err("L.Box is not an integer");
    let entry_module = graph
        .modules
        .iter()
        .find(|module| module.id == graph.root)
        .expect("entry");
    assert_eq!(
        error.diagnostic.span.start.source_id,
        entry_module.source.source_id
    );
    let spelled = spell_diagnostic_text(
        &error.diagnostic.message,
        error.diagnostic.span.start.source_id,
        &graph,
    );
    assert!(spelled.contains("L.Box"), "{spelled}");
    assert!(!spelled.contains("MODULE#"), "{spelled}");

    overlays.insert(
        library.to_path_buf(),
        format!("{class}FUNCTION Bad() AS VOID\n    LET n AS INTEGER = \"no\"\nEND FUNCTION\n"),
    );
    overlays.insert(
        entry.to_path_buf(),
        "IMPORT lib AS L\nFUNCTION Start() AS VOID\nEND FUNCTION\n".into(),
    );
    let mut session = bn_frontend::frontend_session::FrontendSession::default();
    let graph = load_with_overlays(entry, &mut session, &overlays).expect("load library error");
    let error = analyze_modules(&graph).expect_err("the library binding is a string");
    let library_module = graph
        .modules
        .iter()
        .find(|module| module.id != graph.root)
        .expect("library");
    assert_eq!(
        error.diagnostic.span.start.source_id,
        library_module.source.source_id
    );
    assert_ne!(
        error.diagnostic.span.start.source_id,
        graph
            .modules
            .iter()
            .find(|module| module.id == graph.root)
            .expect("entry")
            .source
            .source_id
    );
}

/// The `HOST` capabilities a library writes through (`uses` in its binding
/// descriptor) count as used imports of a program that imports the library.
#[test]
fn a_library_s_capabilities_are_used_imports() {
    let graph = load(Path::new("tests/modules/bnlog-capabilities/main.bn"))
        .expect("load BNLog with its capabilities");
    let analysis = analyze_modules_with_warnings(&graph).expect("valid program");
    let unused = analysis
        .warnings
        .iter()
        .filter(|warning| warning.diagnostic.code == "UNUSED_IMPORT")
        .map(|warning| warning.diagnostic.message.clone())
        .collect::<Vec<_>>();
    assert!(unused.is_empty(), "{unused:?}");
}

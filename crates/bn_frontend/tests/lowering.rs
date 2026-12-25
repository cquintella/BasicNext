#![allow(
    clippy::panic,
    clippy::expect_used,
    clippy::string_slice,
    clippy::let_underscore_must_use,
    clippy::allow_attributes_without_reason,
    unreachable_pub,
    reason = "integration tests and test helpers"
)]

use bn_frontend::{lexer::lex, parser::parse, semantic::analyze, source::SourceFile};
use bn_ir::Instruction;

#[test]
fn frontend_exposes_the_shared_lowering_entrypoint() {
    let source = SourceFile::new("lowering.bn", "FUNCTION Start() AS VOID\nEND FUNCTION\n");
    let tokens = lex(&source).expect("lex source");
    let program = parse(&tokens).expect("parse source");
    let model = analyze(&program).expect("analyze source");
    let module = bn_frontend::lowering::lower_validated(&program, &model)
        .expect("lower and validate source");
    assert!(
        module
            .as_module()
            .functions
            .iter()
            .any(|function| function.name == "Start")
    );
}

#[test]
fn lowering_emits_base_first_interned_field_layouts() {
    let source = SourceFile::new(
        "layouts.bn",
        "CLASS Parent\n    PUBLIC first AS INTEGER\nEND CLASS\n\nCLASS Child EXTENDS Parent\n    PUBLIC second AS INTEGER\nEND CLASS\n\nFUNCTION Start() AS VOID\nEND FUNCTION\n",
    );
    let tokens = lex(&source).expect("lex source");
    let program = parse(&tokens).expect("parse source");
    let model = analyze(&program).expect("analyze source");
    let module = bn_frontend::lowering::lower_validated(&program, &model)
        .expect("lower and validate source");
    let module = module.as_module();
    let child = module.field_layouts.get("Child").expect("Child layout");

    assert_eq!(child.fields.len(), 2);
    assert_eq!(child.fields[0].slot.value(), 0);
    assert_eq!(
        module.field_names[usize::try_from(child.fields[0].id.value()).expect("small field ID")],
        "first"
    );
    assert_eq!(child.fields[0].declaring_owner, "Parent");
    assert_eq!(child.fields[1].slot.value(), 1);
    assert_eq!(
        module.field_names[usize::try_from(child.fields[1].id.value()).expect("small field ID")],
        "second"
    );
    assert_eq!(child.fields[1].declaring_owner, "Child");
    assert!(
        module
            .functions
            .iter()
            .flat_map(|function| &function.blocks)
            .flat_map(|block| &block.instructions)
            .any(|instruction| matches!(
                instruction,
                Instruction::SetMember { member, .. }
                    if member.name == "first"
                        && member.field.as_ref().is_some_and(|field| field.slot.value() == 0)
            ))
    );
}

#[test]
fn lowering_emits_layouts_for_host_provider_records() {
    let source = SourceFile::new(
        "host-layouts.bn",
        "IMPORT HOST.Exec AS Exec\nFUNCTION Start() AS VOID\nLET result AS Exec.Result OR Error = Exec.Run(\"program\", [\"argument\"])\nIF result IS Exec.Result THEN\nPRINT result.ReturnCode\nEND IF\nEND FUNCTION\n",
    );
    let tokens = lex(&source).expect("lex source");
    let program = parse(&tokens).expect("parse source");
    let model = analyze(&program).expect("analyze source");
    let module = bn_frontend::lowering::lower_validated(&program, &model)
        .expect("lower and validate source");
    let layout = module
        .as_module()
        .field_layouts
        .get("HOST.Exec.Result")
        .expect("HOST.Exec.Result layout");

    assert_eq!(layout.fields.len(), 3);
    assert_eq!(layout.fields[0].slot.value(), 0);
    assert_eq!(layout.fields[1].slot.value(), 1);
    assert_eq!(layout.fields[2].slot.value(), 2);
}

#[test]
fn lowering_resolves_nested_field_store_paths_to_slots() {
    let source = SourceFile::new(
        "nested-layouts.bn",
        "STRUCT Inner\n    N AS INTEGER\nEND STRUCT\n\nSTRUCT Outer\n    inner AS Inner\nEND STRUCT\n\nFUNCTION Start() AS VOID\n    LET outer AS Outer\n    outer.inner.N = 7\nEND FUNCTION\n",
    );
    let tokens = lex(&source).expect("lex source");
    let program = parse(&tokens).expect("parse source");
    let model = analyze(&program).expect("analyze source");
    let module = bn_frontend::lowering::lower_validated(&program, &model)
        .expect("lower and validate source");
    let store = module
        .as_module()
        .functions
        .iter()
        .flat_map(|function| &function.blocks)
        .flat_map(|block| &block.instructions)
        .find_map(|instruction| match instruction {
            Instruction::SetField { target, .. } => target
                .fields
                .as_ref()
                .map(|fields| (&target.root_owner, &target.path, fields)),
            _ => None,
        })
        .expect("nested field store");

    assert_eq!(store.0, "Outer");
    assert_eq!(store.1, &["inner", "N"]);
    assert_eq!(store.2.len(), 2);
    assert_eq!(store.2[0].owner, "Outer");
    assert_eq!(store.2[0].slot.value(), 0);
    assert_eq!(store.2[1].owner, "Inner");
    assert_eq!(store.2[1].slot.value(), 0);
}

#[test]
fn lowering_assigns_field_ids_deterministically() {
    let source = SourceFile::new(
        "deterministic-layouts.bn",
        "STRUCT Zebra\n    last AS INTEGER\nEND STRUCT\nSTRUCT Alpha\n    first AS INTEGER\nEND STRUCT\nFUNCTION Start() AS VOID\nEND FUNCTION\n",
    );
    let tokens = lex(&source).expect("lex source");
    let program = parse(&tokens).expect("parse source");
    let model = analyze(&program).expect("analyze source");
    let expected = bn_frontend::lowering::lower_validated(&program, &model)
        .expect("lower reference module")
        .as_module()
        .field_names
        .clone();

    for _ in 0..16 {
        let actual = bn_frontend::lowering::lower_validated(&program, &model)
            .expect("repeat lowering")
            .as_module()
            .field_names
            .clone();
        assert_eq!(actual, expected);
    }
}

/// A compound assignment desugars to a read of its place that shares the
/// place's source text. The semantic model indexes nodes by `ExprId`, not by
/// span, so the read and the target are two entries and lowering finds both.
#[test]
fn compound_assignment_read_and_target_are_distinct_model_entries() {
    use bn_frontend::ast::{ExpressionKind, Item, Statement};

    let source = SourceFile::new(
        "compound.bn",
        "FUNCTION Start() AS VOID\n    LET total AS INTEGER = 1\n    total += 2\n    PRINT total\nEND FUNCTION\n",
    );
    let tokens = lex(&source).expect("lex source");
    let program = parse(&tokens).expect("parse source");
    let model = analyze(&program).expect("analyze source");
    let (target, read) = program
        .items
        .iter()
        .find_map(|item| match item {
            Item::Declaration { statements, .. } => {
                statements.iter().find_map(|statement| match statement {
                    Statement::Assignment { target, value, .. } => match &value.kind {
                        ExpressionKind::Binary { left, .. } => Some((target, left.as_ref())),
                        _ => None,
                    },
                    _ => None,
                })
            }
            _ => None,
        })
        .expect("the compound assignment");
    assert_eq!(read.span, target.span, "the read is the place's own text");
    assert_ne!(read.id, target.id, "the read is its own node");
    let target_entry = model.expression(target.id).expect("target recorded");
    let read_entry = model.expression(read.id).expect("read recorded");
    assert_eq!(target_entry.id, target.id);
    assert_eq!(read_entry.id, read.id);
    bn_frontend::lowering::lower_validated(&program, &model).expect("lower and validate");
}

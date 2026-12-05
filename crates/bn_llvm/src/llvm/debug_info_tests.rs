use super::*;
use crate::ir::{InstSink as _, LlvmFunction, LlvmGlobal, LlvmInst, LlvmOperand, LlvmType};
use bn_source::{Position, Revision};

fn span(source: u64, line: usize, column: usize) -> Span {
    let position = Position {
        source_id: SourceId(source),
        revision: Revision(0),
        offset: 0,
        line,
        column,
    };
    Span {
        start: position,
        end: position,
    }
}

fn info() -> DebugInfo {
    DebugInfo {
        sources: BTreeMap::from([(SourceId(7), PathBuf::from("/src/h.bn"))]),
        entry: SourceId(7),
        optimized: false,
        format: DebugFormat::Dwarf(4),
    }
}

fn twice() -> LlvmFunction {
    let params = vec![(LlvmType::I32, "p0".to_string())];
    LlvmFunction::new_definition("bn_Twice", LlvmType::I32, params)
}

#[test]
fn markers_become_subprogram_and_location_attachments() {
    let function = span(7, 1, 1);
    let mut text = LlvmModule::new();
    text.global(LlvmGlobal::variable(
        "g",
        LlvmType::I32,
        LlvmOperand::int(0),
    ));
    mark_function(&mut text, function, "Twice");
    text.begin_function(twice());
    text.label("b0");
    text.assign("s0", LlvmInst::alloca(LlvmType::I64));
    mark_location(&mut text, span(7, 2, 5), function);
    text.comment("note");
    let doubled = LlvmInst::binary(
        crate::ir::BinaryOp::Mul,
        LlvmType::I64,
        LlvmOperand::reg("v0"),
        LlvmOperand::int(2),
    );
    text.assign("v1", doubled);
    text.emit(LlvmInst::Ret {
        val: Some((LlvmType::I32, LlvmOperand::int(0))),
    });
    text.end_function();
    let out = attach_debug_info(&text, &info());
    assert!(
        out.contains("define i32 @bn_Twice(i32 %p0) nounwind !dbg !3 {\nb0:\n"),
        "{out}"
    );
    assert!(out.contains("  %s0 = alloca i64, !dbg !4\n"), "{out}");
    assert!(
        out.contains("; note\n  %v1 = mul i64 %v0, 2, !dbg !5\n  ret i32 0, !dbg !5\n}\n"),
        "{out}"
    );
    assert!(out.contains("@g = global i32 0\n"));
    assert!(
        out.contains("!3 = distinct !DISubprogram(name: \"Twice\", scope: !0, file: !0, line: 1")
    );
    assert!(out.contains("!5 = !DILocation(line: 2, column: 5, scope: !3)"));
}

#[test]
fn foreign_or_lineless_spans_keep_the_previous_location() {
    let function = span(7, 3, 1);
    let mut text = LlvmModule::new();
    mark_location(&mut text, span(8, 9, 9), function);
    mark_location(&mut text, span(7, 0, 0), function);
    assert!(text.render().is_empty());
}

#[test]
fn functions_without_a_marker_get_no_debug_attachments() {
    let mut text = LlvmModule::new();
    text.begin_function(twice());
    text.label("b0");
    text.emit(LlvmInst::Ret { val: None });
    text.end_function();
    let out = attach_debug_info(&text, &info());
    assert!(out.starts_with(&text.render()), "{out}");
    assert!(!out[..text.render().len()].contains("!dbg"), "{out}");
}

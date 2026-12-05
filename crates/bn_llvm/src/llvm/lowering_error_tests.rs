use super::*;
use bn_source::Position;

fn span_at(line: usize, column: usize) -> Span {
    let position = Position {
        source_id: Position::UNKNOWN_SOURCE,
        revision: Position::UNKNOWN_REVISION,
        offset: 0,
        line,
        column,
    };
    Span {
        start: position,
        end: position,
    }
}

#[test]
fn lowering_error_keeps_its_code_detail_and_instruction_span() {
    let error = LoweringError::at(
        DiagId::TARGET_UNSUPPORTED_OP,
        "detail".to_string(),
        span_at(7, 3),
    );
    assert_eq!(error.id(), DiagId::TARGET_UNSUPPORTED_OP);
    assert_eq!(error.detail(), "detail");
    assert_eq!(error.span(), Some(span_at(7, 3)));
}

#[test]
fn an_unplaced_lowering_error_has_no_span_and_renders_its_code() {
    let error = LoweringError::unplaced(DiagId::TARGET_UNSUPPORTED_TYPE, "detail".to_string());
    assert_eq!(error.span(), None);
    assert_eq!(String::from(error), "TARGET_UNSUPPORTED_TYPE: detail");
}

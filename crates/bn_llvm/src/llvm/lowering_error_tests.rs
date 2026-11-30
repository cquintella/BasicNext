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
fn lowering_error_keeps_the_instruction_span() {
    let error = LoweringError::at("detail".to_string(), span_at(7, 3));
    assert_eq!(error.span(), Some(span_at(7, 3)));
    assert_eq!(error.message(), "detail");
}

#[test]
fn lowering_error_from_a_message_has_no_span() {
    let error = LoweringError::from("detail".to_string());
    assert_eq!(error.span(), None);
    assert_eq!(String::from(error), "detail");
}

use super::{Position, Revision, SourceFile, SourceId, Span};

#[test]
fn source_identity_is_stable_and_revision_tracks_content() {
    let first = SourceFile::new("main.bn", "PRINT 1\n");
    let same_name = SourceFile::new("main.bn", "PRINT 2\n");
    let other_name = SourceFile::new("other.bn", "PRINT 1\n");
    assert_ne!(first.source_id, SourceId::UNKNOWN);
    assert_eq!(first.source_id, same_name.source_id);
    assert_ne!(first.source_id, other_name.source_id);
    assert_ne!(first.revision, Revision::UNKNOWN);
    assert_ne!(first.revision, same_name.revision);
}

#[test]
fn an_unknown_span_is_the_empty_range_at_line_one_column_one_of_no_source() {
    let span = Span::unknown();
    let origin = Position {
        source_id: Position::UNKNOWN_SOURCE,
        revision: Position::UNKNOWN_REVISION,
        offset: 0,
        line: 1,
        column: 1,
    };
    assert_eq!(span.start(), origin);
    assert_eq!(span.end(), origin);
    assert_eq!(span.source_id(), SourceId::UNKNOWN);
}

fn position(offset: usize, line: usize, column: usize) -> Position {
    Position {
        source_id: SourceId(7),
        revision: Revision(9),
        offset,
        line,
        column,
    }
}

#[test]
fn a_span_gives_back_the_positions_it_was_built_from() {
    let start = position(12, 2, 3);
    let end = position(20, 2, 11);
    let span = Span::new(start, end);
    assert_eq!(span.start(), start);
    assert_eq!(span.end(), end);
    assert_eq!(span.source_id(), SourceId(7));
    assert_eq!(span.revision(), Revision(9));
}

#[test]
fn a_span_saturates_a_coordinate_beyond_u32() {
    let huge = usize::try_from(u64::from(u32::MAX) + 1).unwrap_or(usize::MAX);
    let span = Span::new(position(huge, huge, huge), position(huge, huge, huge));
    let limit = usize::try_from(u32::MAX).unwrap_or(usize::MAX);
    assert_eq!(span.start().offset, limit.min(huge));
    assert_eq!(span.end().line, limit.min(huge));
    assert_eq!(span.end().column, limit.min(huge));
}

#[test]
fn a_span_can_move_its_end() {
    let mut span = Span::new(position(0, 1, 1), position(1, 1, 2));
    span.set_end(position(9, 3, 4));
    assert_eq!(span.end(), position(9, 3, 4));
    assert_eq!(span.start(), position(0, 1, 1));
}

/// Ceiling of a span on a 64-bit target: the source and revision hashes and
/// two compact ends. Lower it when the span shrinks; never raise it.
const SPAN_BYTES: usize = 40;

#[test]
fn a_span_stays_within_its_footprint() {
    if cfg!(target_pointer_width = "64") {
        let size = std::mem::size_of::<Span>();
        assert!(size <= SPAN_BYTES, "Span is {size} bytes");
    }
}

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
    assert_eq!(span.start, origin);
    assert_eq!(span.end, origin);
    assert_eq!(span.source_id(), SourceId::UNKNOWN);
}

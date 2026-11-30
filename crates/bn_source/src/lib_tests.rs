use super::{Revision, SourceFile, SourceId};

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

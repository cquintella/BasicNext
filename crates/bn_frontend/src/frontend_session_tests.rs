use super::{FrontendSession, SourceId};

#[test]
fn replacing_a_snapshot_increments_revision_and_discards_old_work() {
    let mut session = FrontendSession::default();
    let first = session.upsert(None, "one".into());
    let request = session.request(first.source).expect("fresh request");
    let second = session.upsert(Some(first.source), "two".into());
    assert_eq!(second.revision.0, first.revision.0 + 1);
    assert!(session.accept(request).is_none());
    assert_eq!(session.snapshot(first.source), Some(&second));
}

#[test]
fn changing_an_imported_source_invalidates_transitive_dependents() {
    let mut session = FrontendSession::default();
    let a = session.upsert(Some(SourceId(1)), "a".into());
    let b = session.upsert(Some(SourceId(2)), "b".into());
    let c = session.upsert(Some(SourceId(3)), "c".into());
    session.register_import(b.source, a.source);
    session.register_import(c.source, b.source);
    let request = session.request(c.source).expect("fresh request");
    session.upsert(Some(a.source), "changed".into());
    assert!(session.accept(request).is_none());
}

#[test]
fn unrelated_snapshot_remains_current() {
    let mut session = FrontendSession::default();
    let a = session.upsert(Some(SourceId(10)), "a".into());
    let b = session.upsert(Some(SourceId(11)), "b".into());
    let request = session.request(b.source).expect("fresh request");
    session.upsert(Some(a.source), "changed".into());
    assert!(session.accept(request).is_some());
}

#[test]
fn replacing_a_snapshot_makes_the_new_revision_analyzable() {
    let mut session = FrontendSession::default();
    let first = session.upsert(Some(SourceId(20)), "one".into());
    session.upsert(Some(first.source), "two".into());
    assert!(session.request(first.source).is_some());
}

#[test]
fn explicit_cancellation_discards_only_the_matching_request() {
    let mut session = FrontendSession::default();
    let snapshot = session.upsert(Some(SourceId(21)), "one".into());
    let request = session.request(snapshot.source).expect("fresh request");
    assert!(session.cancel(request));
    assert!(session.accept(request).is_none());
    assert!(session.request(snapshot.source).is_none());
}

#[test]
fn deleted_sources_can_be_reopened_with_a_fresh_revision() {
    let mut session = FrontendSession::default();
    let first = session.upsert(Some(SourceId(22)), "one".into());
    assert!(session.remove(first.source).is_some());
    assert!(session.snapshot(first.source).is_none());
    let reopened = session.upsert(Some(first.source), "two".into());
    assert!(reopened.revision.0 > first.revision.0);
    assert!(session.request(reopened.source).is_some());
}

#[test]
fn an_unchanged_import_is_not_analyzed_again() {
    use std::collections::BTreeMap;

    use crate::module_graph::load_with_overlays;

    let directory =
        std::env::temp_dir().join(format!("bn-editor-revisions-{}", std::process::id()));
    let entry = directory.join("main.bn");
    let helper = directory.join("Helper.bn");
    let main = "IMPORT Helper AS H\nFUNCTION Start() AS VOID\nPRINT H.One()\nEND FUNCTION\n";
    let edited = main.replace("PRINT H.One()", "PRINT H.One() + 1");
    let callable = "EXPORT FUNCTION One() AS INTEGER\nRETURN 1\nEND FUNCTION\n";
    let mut overlays = BTreeMap::from([
        (entry.clone(), main.into()),
        (helper.clone(), callable.into()),
    ]);
    let mut session = FrontendSession::default();
    let mut cache = crate::editor_cache::EditorCache::default();

    let first = load_with_overlays(&entry, &mut session, &overlays).expect("first graph");
    assert!(cache.check(&first).expect("first analysis").1.is_none());
    assert_eq!(cache.misses(), (2, 2));

    overlays.insert(entry.clone(), edited);
    let next = load_with_overlays(&entry, &mut session, &overlays).expect("new entry revision");
    let (_, diagnostic) = cache.check(&next).expect("edited analysis");
    assert!(diagnostic.is_none());
    assert_eq!(cache.misses(), (3, 3), "only the entry should be rebuilt");

    // A body edit in the dependency invalidates its importer's work even
    // though the public signature did not change.
    overlays.insert(helper.clone(), callable.replace("RETURN 1", "RETURN 2"));
    let next = load_with_overlays(&entry, &mut session, &overlays).expect("new import revision");
    assert!(cache.check(&next).expect("updated import").1.is_none());
    assert_eq!(cache.misses(), (5, 5));

    overlays.insert(helper, callable.replace("RETURN 1", "RETURN \"bad\""));
    let next = load_with_overlays(&entry, &mut session, &overlays).expect("bad import graph");
    let warm = cache
        .check(&next)
        .expect_err("cached checker must see error");
    let mut cold_session = FrontendSession::default();
    let cold_graph = load_with_overlays(&entry, &mut cold_session, &overlays).expect("cold graph");
    let cold = crate::editor_cache::EditorCache::default()
        .check(&cold_graph)
        .expect_err("cold checker sees error");
    assert_eq!(warm.module, cold.module);
    assert_eq!(warm.diagnostic.code, cold.diagnostic.code);
    assert_eq!(warm.diagnostic.message, cold.diagnostic.message);
    assert_eq!(
        warm.diagnostic.span.start().line,
        cold.diagnostic.span.start().line
    );

    overlays.insert(
        entry.clone(),
        "FUNCTION Start() AS VOID\nEND FUNCTION\n".into(),
    );
    let next = load_with_overlays(&entry, &mut session, &overlays).expect("removed import");
    assert!(cache.check(&next).expect("one-module analysis").1.is_none());
    session.prune_editor_sources(cache.sources());
    assert!(
        session
            .snapshot(first.modules[0].source.source_id)
            .is_none()
    );
}

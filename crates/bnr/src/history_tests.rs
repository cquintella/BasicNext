use super::*;

#[test]
fn test_empty_history() {
    let h = BnrHistory::new();
    assert_eq!(h.len(), 0);
    assert!(h.is_empty());
    assert_eq!(h.get(0, SearchDirection::Reverse).unwrap(), None);
}

#[test]
fn test_success_entries_only() {
    let mut h = BnrHistory::new();
    assert!(h.record_success("LET a = 1").unwrap());
    assert!(h.record_success("LET b = 2").unwrap());
    assert_eq!(h.len(), 2);
    assert!(!h.is_empty());

    let entry1 = h.get(1, SearchDirection::Reverse).unwrap().unwrap();
    assert_eq!(entry1.entry, "LET b = 2");
    assert_eq!(entry1.idx, 1);

    let entry0 = h.get(0, SearchDirection::Reverse).unwrap().unwrap();
    assert_eq!(entry0.entry, "LET a = 1");
    assert_eq!(entry0.idx, 0);

    assert_eq!(h.get(2, SearchDirection::Reverse).unwrap(), None);
}

#[test]
fn test_transient_error_is_first_recalled() {
    let mut h = BnrHistory::new();
    h.record_success("LET a = 1").unwrap();
    h.record_success("LET b = 2").unwrap();

    // An erroneous line is entered
    h.record_failure("LET c = broken_syntax");

    // Length reflects 2 successful + 1 transient error = 3
    assert_eq!(h.len(), 3);

    // First [Up] (index 2): yields the broken line!
    let first_up = h.get(2, SearchDirection::Reverse).unwrap().unwrap();
    assert_eq!(first_up.entry, "LET c = broken_syntax");
    assert_eq!(first_up.idx, 2);

    // Second [Up] (index 1): yields the last successful line
    let second_up = h.get(1, SearchDirection::Reverse).unwrap().unwrap();
    assert_eq!(second_up.entry, "LET b = 2");
    assert_eq!(second_up.idx, 1);

    // Third [Up] (index 0): yields the prior successful line
    let third_up = h.get(0, SearchDirection::Reverse).unwrap().unwrap();
    assert_eq!(third_up.entry, "LET a = 1");
    assert_eq!(third_up.idx, 0);
}

#[test]
fn test_subsequent_failure_replaces_transient_error() {
    let mut h = BnrHistory::new();
    h.record_success("LET a = 1").unwrap();

    h.record_failure("bad line 1");
    assert_eq!(h.len(), 2);
    assert_eq!(
        h.get(1, SearchDirection::Reverse).unwrap().unwrap().entry,
        "bad line 1"
    );

    // Entering another failure replaces the transient error
    h.record_failure("bad line 2");
    assert_eq!(h.len(), 2);

    // First [Up]: newest error "bad line 2"
    assert_eq!(
        h.get(1, SearchDirection::Reverse).unwrap().unwrap().entry,
        "bad line 2"
    );
    // Second [Up]: only the successful command "LET a = 1"
    assert_eq!(
        h.get(0, SearchDirection::Reverse).unwrap().unwrap().entry,
        "LET a = 1"
    );
}

#[test]
fn test_subsequent_success_clears_transient_error() {
    let mut h = BnrHistory::new();
    h.record_success("LET a = 1").unwrap();
    h.record_failure("bad line 1");
    assert_eq!(h.len(), 2);

    // User fixes the line or types a new successful one
    h.record_success("LET b = 2").unwrap();
    assert_eq!(h.len(), 2);

    // First [Up] is now "LET b = 2"
    assert_eq!(
        h.get(1, SearchDirection::Reverse).unwrap().unwrap().entry,
        "LET b = 2"
    );
    // Second [Up] is "LET a = 1"
    assert_eq!(
        h.get(0, SearchDirection::Reverse).unwrap().unwrap().entry,
        "LET a = 1"
    );
}

#[test]
fn test_save_excludes_transient_error() {
    let path = std::env::temp_dir().join(format!("bnr_test_history_{}.txt", std::process::id()));

    let mut h1 = BnrHistory::new();
    h1.record_success("LET a = 100").unwrap();
    h1.record_failure("SYNTAX ERROR LINE");
    h1.save(&path).unwrap();

    let mut h2 = BnrHistory::new();
    h2.load(&path).unwrap();

    // Loaded history must only have the successful command
    assert_eq!(h2.len(), 1);
    assert_eq!(
        h2.get(0, SearchDirection::Reverse).unwrap().unwrap().entry,
        "LET a = 100"
    );

    let _ = std::fs::remove_file(path);
}

#[test]
fn test_search_and_starts_with_with_transient_error() {
    let mut h = BnrHistory::new();
    h.record_success("LET good = 10").unwrap();
    h.record_success("LET target = 20").unwrap();
    h.record_failure("LET bad_target = broken");

    // Reverse search finds transient entry if it matches
    let found_bad = h
        .search("bad", h.len() - 1, SearchDirection::Reverse)
        .unwrap()
        .unwrap();
    assert_eq!(found_bad.entry, "LET bad_target = broken");
    assert_eq!(found_bad.idx, 2);

    // Reverse search skips transient entry if searching for successful entry
    let found_good = h
        .search("good", h.len() - 1, SearchDirection::Reverse)
        .unwrap()
        .unwrap();
    assert_eq!(found_good.entry, "LET good = 10");
    assert_eq!(found_good.idx, 0);

    // starts_with finds transient entry
    let starts = h
        .starts_with("LET bad", h.len() - 1, SearchDirection::Reverse)
        .unwrap()
        .unwrap();
    assert_eq!(starts.entry, "LET bad_target = broken");
    assert_eq!(starts.idx, 2);

    // Forward search finds transient entry when reaching the end
    let forward = h
        .search("bad", 0, SearchDirection::Forward)
        .unwrap()
        .unwrap();
    assert_eq!(forward.entry, "LET bad_target = broken");
    assert_eq!(forward.idx, 2);
}

#[test]
fn test_clear_resets_both_inner_and_transient() {
    let mut h = BnrHistory::new();
    h.record_success("LET x = 1").unwrap();
    h.record_failure("err");
    assert_eq!(h.len(), 2);

    h.clear().unwrap();
    assert_eq!(h.len(), 0);
    assert!(h.is_empty());
    assert_eq!(h.transient_last(), None);
}

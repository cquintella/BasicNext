use super::HostFiles;

fn scratch_file(name: &str) -> std::fs::File {
    let path = std::env::temp_dir().join(format!("bn_host_files_{}_{name}", std::process::id()));
    let file = std::fs::File::create(&path).expect("create a scratch file");
    std::fs::remove_file(&path).expect("remove the scratch file name");
    file
}

#[test]
fn host_files_number_handles_from_one_and_close_each_once() {
    let mut files = HostFiles::new();
    let first = files.insert(scratch_file("first")).expect("first handle");
    let second = files.insert(scratch_file("second")).expect("second handle");
    assert_eq!((first, second), (1, 2));
    assert!(files.get(first).is_some());
    assert!(files.remove(first));
    assert!(files.get(first).is_none(), "a closed handle is unknown");
    assert!(!files.remove(first), "a handle closes once");
    files.clear();
    assert!(files.get(second).is_none(), "clear closes every file");
}

#[test]
fn host_files_refuse_a_handle_past_the_last() {
    let mut files = HostFiles::new();
    files.next = u64::MAX;
    assert!(files.insert(scratch_file("last")).is_err());
    assert_eq!(files.len(), 0, "a refused file is not kept");
}

#[test]
fn host_files_hold_at_most_the_bound_counting_opens_in_flight() {
    let mut files = HostFiles::new();
    for _ in 0..super::MAX_OPEN_LIBRARY_FILES - 1 {
        files
            .insert(scratch_file("bound"))
            .expect("a file under the bound");
    }
    files.reserve().expect("the last place");
    assert!(
        files.reserve().is_err(),
        "an open in flight holds its place"
    );
    files.unreserve();
    files.reserve().expect("a released place is free again");
    files.unreserve();
    files.insert(scratch_file("last")).expect("the last file");
    assert!(
        files.insert(scratch_file("past")).is_err(),
        "no file past the bound"
    );
    assert_eq!(files.len(), super::MAX_OPEN_LIBRARY_FILES);
}

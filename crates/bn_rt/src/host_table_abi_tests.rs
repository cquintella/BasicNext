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

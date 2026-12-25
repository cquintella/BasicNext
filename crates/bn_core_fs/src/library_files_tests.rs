use super::{HostFiles, MAX_OPEN_LIBRARY_FILES};

const LIBRARY: &[u8] = b"first";

fn scratch_file(name: &str) -> std::fs::File {
    let path = std::env::temp_dir().join(format!("bn_host_files_{}_{name}", std::process::id()));
    let file = std::fs::File::create(&path).expect("create a scratch file");
    std::fs::remove_file(&path).expect("remove the scratch file name");
    file
}

fn open(files: &mut HostFiles<()>, name: &str) -> std::io::Result<u64> {
    let place = files.reserve(LIBRARY)?;
    files.insert(place, scratch_file(name), None)
}

#[test]
fn host_files_number_handles_from_one_and_close_each_once() {
    let mut files = HostFiles::new();
    let first = open(&mut files, "first").expect("first handle");
    let second = open(&mut files, "second").expect("second handle");
    assert_eq!((first, second), (1, 2));
    assert!(files.get_for(LIBRARY, first).is_some());
    assert!(files.remove_for(LIBRARY, first).is_some());
    assert!(
        files.get_for(LIBRARY, first).is_none(),
        "a closed handle is unknown"
    );
    assert!(
        files.remove_for(LIBRARY, first).is_none(),
        "a handle closes once"
    );
    files.clear();
    assert!(
        files.get_for(LIBRARY, second).is_none(),
        "clear closes every file"
    );
}

#[test]
fn host_files_refuse_a_handle_past_the_last() {
    let mut files = HostFiles::new();
    files.next = u64::MAX;
    assert!(open(&mut files, "last").is_err());
    assert_eq!(files.open_count(), 0, "a refused file is not kept");
}

#[test]
fn host_files_hold_at_most_the_bound_counting_opens_in_flight() {
    let mut files = HostFiles::new();
    for _ in 0..MAX_OPEN_LIBRARY_FILES - 1 {
        open(&mut files, "bound").expect("a file under the bound");
    }
    let place = files.reserve(LIBRARY).expect("the last place");
    assert!(
        files.reserve(LIBRARY).is_err(),
        "an open in flight holds its place"
    );
    drop(place);
    open(&mut files, "last").expect("the last file");
    assert!(open(&mut files, "past").is_err(), "no file past the bound");
    assert_eq!(files.open_count(), MAX_OPEN_LIBRARY_FILES);
}

#[test]
fn an_open_that_panics_gives_its_place_back() {
    let files = HostFiles::<()>::new();
    for _ in 0..=MAX_OPEN_LIBRARY_FILES {
        let place = files.reserve(LIBRARY).expect("a place");
        let opened = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
            let _place = place;
            std::panic::resume_unwind(Box::new("the open failed"));
        }));
        assert!(opened.is_err());
    }
}

#[test]
fn a_library_reaches_no_file_of_another_library() {
    let mut files = HostFiles::new();
    let path = std::path::PathBuf::from("staged");
    let place = files.reserve(LIBRARY).expect("a place");
    let private = files
        .insert(place, scratch_file("private"), Some((path, ())))
        .expect("a private file");
    let plain = open(&mut files, "plain").expect("a file");
    for other in [&b"second"[..], b""] {
        for handle in [private, plain] {
            assert!(files.get_for(other, handle).is_none());
            assert!(files.discard_for(other, handle).is_none());
            assert!(files.remove_for(other, handle).is_none());
        }
    }
    for handle in [private, plain] {
        assert!(
            files.get_for(LIBRARY, handle).is_some(),
            "a refused call leaves the file to its owner"
        );
    }
    assert!(
        files.discard_for(LIBRARY, plain).is_none(),
        "only a private file is discarded"
    );
    let mut opened = files.discard_for(LIBRARY, private).expect("its owner");
    assert!(opened.take_private().is_some());
    assert!(opened.take_private().is_none(), "one publish or discard");
}

#[test]
fn a_caller_that_names_no_library_opens_no_file() {
    let files = HostFiles::<()>::new();
    let refused = files.reserve(b"").expect_err("no library");
    assert_eq!(refused.kind(), std::io::ErrorKind::PermissionDenied);
}

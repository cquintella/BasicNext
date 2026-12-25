use super::tests::name_a_library;
use bn_abi::BN_OK;

/// A write holds only its own file: while one file is busy (its lock
/// held, as by a slow write), a write to another file goes through.
#[test]
fn a_busy_file_does_not_hold_up_a_write_to_another() {
    name_a_library();
    let directory = std::env::temp_dir().join(format!("bn-rt-files-{}", std::process::id()));
    std::fs::create_dir_all(&directory).expect("create directory");
    let open = |name: &str| {
        let file = std::fs::File::create(directory.join(name)).expect("create file");
        let mut files = super::program_files();
        let place = files.reserve(b"bn_test").expect("a place");
        files.insert(place, file, None).expect("a file handle")
    };
    let (busy, other) = (open("busy.log"), open("other.log"));
    let held = super::program_files()
        .get_for(b"bn_test", busy)
        .expect("the busy file");
    let busy_guard = held.lock().expect("hold the busy file");
    let (sent, received) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        name_a_library();
        let bytes = b"line\n";
        let status = (super::PROGRAM_HOST.file_write)(
            std::ptr::null_mut(),
            other,
            bytes.as_ptr(),
            i64::try_from(bytes.len()).expect("length"),
        );
        let _ = sent.send(status);
    });
    let status = received
        .recv_timeout(std::time::Duration::from_secs(5))
        .expect("the other file's write went through");
    assert_eq!(status, BN_OK);
    drop(busy_guard);
    (super::PROGRAM_HOST.file_close)(std::ptr::null_mut(), busy);
    (super::PROGRAM_HOST.file_close)(std::ptr::null_mut(), other);
    let _ = std::fs::remove_dir_all(&directory);
}

/// A callback may call another library on the caller's thread; the caller's
/// files are its own again when the callback returns.
#[test]
fn a_callback_gives_the_calling_library_back() {
    name_a_library();
    let token = super::bn_rt_callback_copy_enter(std::ptr::null(), 0, 0);
    assert!(!token.is_null());
    assert!(super::CALLING_LIBRARY.get().is_empty());
    super::bn_abi_program_context_owner(c"bn_other".as_ptr());
    super::bn_rt_callback_copy_leave(token);
    assert_eq!(super::CALLING_LIBRARY.get(), b"bn_test");
}

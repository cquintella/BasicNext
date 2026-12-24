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

/// The search directories of a library that loads C shared objects by name
/// come one by one, and the empty text ends the list.
#[allow(
    unsafe_code,
    reason = "the test calls the published host table and reads the STRING it returned"
)]
#[test]
fn ffi_path_lists_the_directories_of_the_policy_in_order() {
    let guard = crate::policy::reset_for_tests();
    let root = std::env::temp_dir();
    let mut policy = crate::policy::Policy::unrestricted();
    policy.set_ffi_option_paths(&[root.join("first"), root.join("second")]);
    crate::policy::install(&policy);
    // SAFETY: the program context lives for the process.
    let ctx = unsafe { *crate::host_abi::bn_abi_program_context() };
    // SAFETY: so does its host table.
    let table = unsafe { *ctx.host };

    for (index, expected) in [
        (0, root.join("first").display().to_string()),
        (1, root.join("second").display().to_string()),
        (2, String::new()),
        (u32::MAX, String::new()),
    ] {
        let mut text = std::ptr::null_mut();
        assert_eq!(
            (table.ffi_path)(ctx.host_context, index, &raw mut text),
            bn_abi::BN_OK
        );
        let mut bytes = std::ptr::null();
        let mut length = 0;
        assert_eq!(
            (table.string_bytes)(ctx.host_context, text, &raw mut bytes, &raw mut length),
            bn_abi::BN_OK
        );
        let length = i64::try_from(length).expect("a directory name fits");
        // SAFETY: `bytes` borrows the live `text` for `length` bytes.
        let read = unsafe { bn_abi::string_slice(bytes, length) }.expect("a STRING view");
        assert_eq!(read, expected.as_bytes());
        assert_eq!(
            (table.string_release)(ctx.host_context, text),
            bn_abi::BN_OK
        );
    }
    assert_eq!(
        (table.ffi_path)(ctx.host_context, 0, std::ptr::null_mut()),
        bn_abi::HOST_ERR_INVALID_INPUT
    );
    drop(guard);
}

/// A library names the copy that holds something by `bn_ctx.copy`, and learns
/// its end by `copy_at_end`.
#[allow(unsafe_code, reason = "reads the program context and its host table")]
#[test]
fn a_library_learns_the_end_of_the_copy_that_calls_it() {
    static ENDED: std::sync::Mutex<Vec<u64>> = std::sync::Mutex::new(Vec::new());
    extern "C" fn ended(copy: u64) {
        ENDED.lock().unwrap().push(copy);
    }
    let call = || {
        // SAFETY: the program context lives for the process.
        let ctx = unsafe { *crate::host_abi::bn_abi_program_context() };
        // SAFETY: so does its host table.
        let table = unsafe { *ctx.host };
        let copy = u64::try_from(ctx.copy.addr()).expect("an id fits");
        assert_eq!(
            (table.copy_at_end)(ctx.host_context, Some(ended), copy),
            bn_abi::BN_OK
        );
        assert_eq!(
            (table.copy_at_end)(ctx.host_context, None, copy),
            bn_abi::HOST_ERR_INVALID_INPUT
        );
        copy
    };
    let task = bn_copy_abi::run(call);
    assert_ne!(task, 0);
    assert_eq!(*ENDED.lock().unwrap(), [task]);
    let program = call();
    assert_ne!(program, task);
    assert_eq!(*ENDED.lock().unwrap(), [task], "the program goes on");
}

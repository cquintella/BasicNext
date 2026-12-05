use super::*;
use std::ffi::CStr;
#[cfg(unix)]
use std::ffi::CString;

#[test]
fn exhausted_handles_never_wrap() {
    let mut registry = FileRegistry {
        next: Some(u64::MAX),
        files: HashMap::new(),
    };
    assert_eq!(registry.reserve(), Ok(u64::MAX));
    assert_eq!(registry.reserve(), Err(BN_FILE_ERROR));
    assert_eq!(registry.reserve(), Err(BN_FILE_ERROR));
}

#[test]
#[allow(clippy::borrow_as_ptr)]
fn filesystem_policy_denial_preserves_files() {
    const CHILD: &str = "BN_FILE_POLICY_TEST_CHILD";
    if std::env::var_os(CHILD).is_none() {
        let result = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "file_abi::tests::filesystem_policy_denial_preserves_files",
            ])
            .env(CHILD, "1")
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stdout)
        );
        return;
    }
    let path = std::env::temp_dir().join(format!("bn-file-policy-{}", std::process::id()));
    std::fs::write(&path, b"preserve").unwrap();
    let name = crate::string::c_string_from_bytes(path.to_str().unwrap().as_bytes());
    let mut handle = 0;
    assert_eq!(bn_rt_file_open(name, 0, &mut handle), BN_FILE_OK);
    super::super::policy::restrict_for_tests(0);
    let mut denied = 99;
    let status = bn_rt_file_open(name, 1, &mut denied);
    assert_ne!(status, BN_FILE_OK);
    assert_eq!(denied, 0);
    assert!(read_handle(handle).is_err());
    assert!(write_handle(handle, "bad").is_err());
    assert_eq!(bn_rt_file_close(handle), BN_FILE_OK);
    #[expect(
        clippy::disallowed_methods,
        reason = "the test reads back the fixture file it wrote"
    )]
    let kept = std::fs::read(&path).unwrap();
    assert_eq!(kept, b"preserve");
    std::fs::remove_file(path).unwrap();
}

#[test]
#[allow(clippy::borrow_as_ptr)]
fn closing_one_file_does_not_replace_another_handle() {
    // Other tests restrict the process-wide policy; hold its lock.
    let _policy = super::super::policy::reset_for_tests();
    let mut handles = [0; 3];
    let paths: Vec<_> = (0..3)
        .map(|i| std::env::temp_dir().join(format!("bn-handles-{}-{i}", std::process::id())))
        .collect();
    for (i, path) in paths.iter().enumerate() {
        std::fs::write(path, format!("file{i}")).unwrap();
        if i == 2 {
            assert_eq!(bn_rt_file_close(handles[0]), BN_FILE_OK);
        }
        let path = crate::string::c_string_from_bytes(path.to_str().unwrap().as_bytes());
        assert_eq!(bn_rt_file_open(path, 0, &mut handles[i]), BN_FILE_OK);
    }
    assert_ne!(handles[1], handles[2]);
    assert!(read_handle(handles[0]).is_err());
    assert_eq!(read_handle(handles[1]).unwrap(), "file1");
    assert_eq!(read_handle(handles[2]).unwrap(), "file2");
    for handle in &handles[1..] {
        assert_eq!(bn_rt_file_close(*handle), BN_FILE_OK);
    }
    for path in paths {
        std::fs::remove_file(path).unwrap();
    }
}

#[test]
#[allow(clippy::borrow_as_ptr)]
fn file_abi_round_trip_and_close() {
    // Other tests restrict the process-wide policy; hold its lock.
    let _policy = super::super::policy::reset_for_tests();
    let path = std::env::temp_dir().join(format!("bn-file-{}-{}.txt", std::process::id(), 1));
    let path_c = crate::string::c_string_from_bytes(path.to_string_lossy().as_bytes());
    let mut handle = 0;
    assert_eq!(bn_rt_file_open(path_c, 1, &mut handle), BN_FILE_OK);
    let data = crate::string::c_string_from_bytes(b"hello\n");
    assert_eq!(bn_rt_file_write(handle, data), BN_FILE_OK);
    assert_eq!(bn_rt_file_close(handle), BN_FILE_OK);
    assert_eq!(bn_rt_file_open(path_c, 0, &mut handle), BN_FILE_OK);
    let mut output = std::ptr::null_mut();
    assert_eq!(bn_rt_file_read_all(handle, &mut output), BN_FILE_OK);
    // SAFETY: the pointer is non-null and NUL-terminated for this read.
    let actual = unsafe { CStr::from_ptr(output) }.to_bytes();
    assert_eq!(actual, b"hello\n");
    crate::string::bn_rt_str_release(output);
    assert_eq!(bn_rt_file_close(handle), BN_FILE_OK);
    let _ = std::fs::remove_file(path);
}

#[cfg(unix)]
#[test]
#[allow(clippy::borrow_as_ptr)]
fn rooted_file_open_cannot_be_redirected_after_policy_configuration() {
    const CHILD: &str = "BN_FILE_ROOT_SWAP_TEST_CHILD";
    if std::env::var_os(CHILD).is_none() {
        let result = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "file_abi::tests::rooted_file_open_cannot_be_redirected_after_policy_configuration",
            ])
            .env(CHILD, "1")
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stdout)
        );
        return;
    }

    let base = std::env::temp_dir().join(format!("bn-file-root-swap-{}", std::process::id()));
    let root = base.join("root");
    let moved = base.join("configured-root");
    let outside = base.join("outside");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(root.join("value.txt"), "inside").unwrap();
    std::fs::write(outside.join("value.txt"), "outside").unwrap();
    assert_eq!(super::super::policy::bn_rt_policy_filesystem_sandboxed(), 0);
    let root_name = CString::new(root.to_string_lossy().as_bytes()).unwrap();
    assert_eq!(
        super::super::policy::bn_rt_policy_filesystem_root(0, root_name.as_ptr()),
        0
    );
    std::fs::rename(&root, &moved).unwrap();
    std::os::unix::fs::symlink(&outside, &root).unwrap();

    let name =
        crate::string::c_string_from_bytes(root.join("value.txt").to_string_lossy().as_bytes());
    let mut handle = 0;
    assert_eq!(bn_rt_file_open(name, 0, &mut handle), BN_FILE_OK);
    assert_eq!(read_handle(handle).unwrap(), "inside");
    assert_eq!(bn_rt_file_close(handle), BN_FILE_OK);
    assert_eq!(
        std::fs::read_to_string(outside.join("value.txt")).unwrap(),
        "outside"
    );
    std::fs::remove_file(root).unwrap();
    std::fs::remove_dir_all(base).unwrap();
}

/// The 0.6.12 exports reject a null or non-UTF-8 path and a null out
/// pointer, clear every out slot before work, and register a handle only
/// for a created file.
#[test]
#[allow(clippy::borrow_as_ptr)]
fn directory_exports_check_their_pointers() {
    let _policy = super::super::policy::reset_for_tests();
    let bad_utf8 = [0xFF_u8, 0x00_u8];
    let bad: *const c_char = bad_utf8.as_ptr().cast();
    let null: *const c_char = std::ptr::null();
    for status in [
        bn_rt_fs_create_directory(null),
        bn_rt_fs_create_directory(bad),
        bn_rt_fs_set_current_directory(null),
        bn_rt_fs_remove_directory(bad),
        bn_rt_fs_copy(null, bad),
        bn_rt_fs_move(bad, null),
        bn_rt_fs_get_current_directory(std::ptr::null_mut()),
    ] {
        assert_eq!(status, BN_FILE_INVALID);
    }
    let mut flag = 7;
    assert_eq!(bn_rt_fs_is_directory(null, &mut flag), BN_FILE_INVALID);
    assert_eq!(flag, 0);

    let base = std::env::temp_dir().join(format!("bn-file-abi-new-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(&base).unwrap();
    let missing = base.join("none").join("file");
    let missing = crate::string::c_string_from_bytes(missing.to_str().unwrap().as_bytes());
    let mut handle = 9;
    assert_ne!(bn_rt_fs_open_new(missing, &mut handle), BN_FILE_OK);
    assert_eq!(handle, 0);

    let path = base.join("new.txt");
    let name = crate::string::c_string_from_bytes(path.to_str().unwrap().as_bytes());
    assert_eq!(bn_rt_fs_open_new(name, &mut handle), BN_FILE_OK);
    assert_ne!(handle, 0);
    assert!(write_handle(handle, "private").is_ok());
    assert_eq!(bn_rt_file_close(handle), BN_FILE_OK);
    assert_eq!(bn_rt_file_release(handle), BN_FILE_OK);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "private");
    let mut again = 9;
    assert_ne!(bn_rt_fs_open_new(name, &mut again), BN_FILE_OK);
    assert_eq!(again, 0);
    std::fs::remove_dir_all(base).unwrap();
}

#[test]
#[allow(clippy::borrow_as_ptr)]
fn last_release_drops_the_file_and_close_does_not() {
    let _policy = super::super::policy::reset_for_tests();
    let path = std::env::temp_dir().join(format!("bn-file-retain-{}", std::process::id()));
    std::fs::write(&path, b"kept").unwrap();
    let name = crate::string::c_string_from_bytes(path.to_str().unwrap().as_bytes());
    let mut handle = 0;
    assert_eq!(bn_rt_file_open(name, 0, &mut handle), BN_FILE_OK);
    assert_eq!(bn_rt_file_retain(handle), BN_FILE_OK);
    assert_eq!(bn_rt_file_release(handle), BN_FILE_OK);
    assert_eq!(read_handle(handle).unwrap(), "kept");
    assert_eq!(bn_rt_file_close(handle), BN_FILE_OK);
    assert!(read_handle(handle).is_err());
    assert_eq!(bn_rt_file_release(handle), BN_FILE_OK);
    assert_eq!(bn_rt_file_release(handle), BN_FILE_INVALID);
    assert!(!files().0.lock().unwrap().files.contains_key(&handle));
    assert_ne!(
        bn_rt_file_open(std::ptr::null(), 0, &mut handle),
        BN_FILE_OK
    );
    let bad_utf8 = [0xFFu8, 0x00u8];
    assert_ne!(
        bn_rt_file_open(bad_utf8.as_ptr().cast(), 0, &mut handle),
        BN_FILE_OK
    );
    std::fs::remove_file(path).unwrap();
}

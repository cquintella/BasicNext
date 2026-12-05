use super::{FileError, OpenFile, delete_file, exists, open, open_mode};
use crate::policy::FsPolicy;
use crate::secure_fs::OpenMode;
use bn_types::error_codes::fs;

/// Code, operation, message, and cause of an `Error`.
fn parts(error: &FileError) -> (i32, &'static str, String, String) {
    (
        error.code(),
        error.operation(),
        error.message(),
        error.cause(),
    )
}

#[test]
fn families_eof_and_close_follow_host_md() {
    let policy = FsPolicy::unrestricted();
    let directory = std::env::temp_dir().join(format!("bn-file-core-{}", std::process::id()));
    std::fs::create_dir_all(&directory).unwrap();
    let path = directory.join("text.txt");
    let name = path.to_string_lossy().into_owned();

    let mut file = open(&policy, &path, OpenMode::Write).unwrap();
    file.write("one", true).unwrap();
    file.write("tw\r", false).unwrap();
    file.write("", true).unwrap();
    let (code, operation, message, cause) = parts(&file.write_bytes(b"x").unwrap_err());
    assert_eq!(code, fs::WRONG_FAMILY);
    assert_eq!(operation, "HOST.FileSystem.File.WriteBytes");
    assert_eq!(message, format!("cannot write bytes to \"{name}\""));
    assert!(cause.starts_with("the file is in text use"), "{cause}");
    file.close().unwrap();
    file.close().unwrap(); // idempotent

    let mut file = open(&policy, &path, OpenMode::Read).unwrap();
    assert_eq!(file.read_line().unwrap().as_deref(), Some("one"));
    assert_eq!(file.read_line().unwrap().as_deref(), Some("tw"));
    assert_eq!(file.read_line().unwrap(), None);
    let mut buffer = [0_u8; 4];
    assert_eq!(
        file.read_bytes(&mut buffer).unwrap_err().code(),
        fs::WRONG_FAMILY
    );
    // Read-only handles close successfully on every platform.
    file.close().unwrap();
    let (code, operation, message, cause) = parts(&file.read_all().unwrap_err());
    assert_eq!(
        (code, operation),
        (fs::CLOSED, "HOST.FileSystem.File.ReadAll")
    );
    assert_eq!(message, format!("cannot read \"{name}\""));
    assert_eq!(cause, "the file is closed");

    let mut file = open(&policy, &path, OpenMode::Read).unwrap();
    assert_eq!(file.read_bytes(&mut buffer).unwrap(), Some(4));
    assert!(
        file.read_line()
            .unwrap_err()
            .cause()
            .starts_with("the file is in binary use")
    );
    file.close().unwrap();

    let (code, _, message, cause) = parts(&OpenFile::default().read_all().unwrap_err());
    assert_eq!(code, fs::CLOSED);
    assert_eq!(message, "cannot read a file");
    assert!(cause.contains("never opened"), "{cause}");

    assert!(exists(&policy, &path).unwrap());
    assert!(!exists(&policy, &directory).unwrap());
    let error = open(&policy, &directory, OpenMode::Read).unwrap_err();
    assert_eq!(error.code(), fs::IS_DIRECTORY);
    assert_eq!(error.cause(), "the path is a directory, not a file");
    delete_file(&policy, &path).unwrap();
    assert!(!exists(&policy, &path).unwrap());
    let error = delete_file(&policy, &path).unwrap_err();
    assert_eq!(
        (error.code(), error.operation()),
        (fs::NOT_FOUND, "HOST.FileSystem.DeleteFile")
    );
    assert_eq!(error.message(), format!("cannot delete \"{name}\""));

    let (code, operation, message, cause) =
        parts(&open(&policy, &path, OpenMode::Read).unwrap_err());
    assert_eq!((code, operation), (fs::NOT_FOUND, "HOST.FileSystem.Open"));
    assert_eq!(message, format!("cannot open \"{name}\" for READ"));
    assert!(cause.contains("os error"), "{cause}");

    let error = open(&FsPolicy::denied(), &path, OpenMode::Read).unwrap_err();
    assert_eq!(error.code(), fs::POLICY_DENIED);
    assert_eq!(error.cause(), "the execution policy denies file access");
    let error = open_mode(&path, 7).unwrap_err();
    assert_eq!(error.code(), fs::INVALID_ARGUMENT);
    assert_eq!(error.message(), format!("cannot open \"{name}\" in mode 7"));
    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn a_write_on_a_read_file_fails_the_same_on_every_host() {
    let path = std::env::temp_dir().join(format!("bn-file-mode-{}", std::process::id()));
    std::fs::write(&path, "x").unwrap();
    let mut file = open(&FsPolicy::unrestricted(), &path, OpenMode::Read).unwrap();
    let error = file.write_bytes(b"y").unwrap_err();
    assert_eq!(error.code(), fs::IO_FAILED);
    assert_eq!(
        error.cause(),
        "the file is open for READ; open it with FS.WRITE or FS.APPEND to write"
    );
    // The failed write chose no family: a byte read still works.
    let mut buffer = [0_u8; 1];
    assert_eq!(file.read_bytes(&mut buffer).unwrap(), Some(1));
    std::fs::remove_file(path).unwrap();
}

#[test]
fn read_all_of_invalid_utf8_is_invalid_utf8() {
    let path = std::env::temp_dir().join(format!("bn-file-utf8-{}", std::process::id()));
    std::fs::write(&path, [b'a', 0xff]).unwrap();
    let mut file = open(&FsPolicy::unrestricted(), &path, OpenMode::Read).unwrap();
    let error = file.read_all().unwrap_err();
    assert_eq!(error.code(), fs::INVALID_UTF8);
    assert!(
        error.cause().starts_with("the bytes are not UTF-8"),
        "{}",
        error.cause()
    );
    std::fs::remove_file(path).unwrap();
}

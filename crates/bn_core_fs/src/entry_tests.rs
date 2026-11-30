use super::{EntryFailure, EntryKind, FsEntryPolicy, entry_failure};
use std::fs::File;
use std::io;
use std::path::Path;

struct UnrestrictedPolicy;

impl FsEntryPolicy for UnrestrictedPolicy {
    fn allows_path(&self, _path: &Path, _write: bool) -> bool {
        true
    }
    fn denial_reason(&self, _write: bool) -> &'static str {
        "unrestricted"
    }
    fn entry_kind(&self, _path: &Path) -> io::Result<EntryKind> {
        Ok(EntryKind::File)
    }
    fn writable_entry_kind(&self, _path: &Path) -> io::Result<EntryKind> {
        Ok(EntryKind::File)
    }
    fn change_directory(&self, _path: &Path) -> io::Result<()> {
        Ok(())
    }
    fn create_private_directory(&self, _path: &Path) -> io::Result<()> {
        Ok(())
    }
    fn create_private_file(&self, _path: &Path) -> io::Result<File> {
        Err(io::ErrorKind::Unsupported.into())
    }
    fn remove_empty_directory(&self, _path: &Path) -> io::Result<()> {
        Ok(())
    }
    fn open_entry(&self, _path: &Path) -> io::Result<File> {
        Err(io::ErrorKind::Unsupported.into())
    }
    fn remove_file(&self, _path: &Path) -> io::Result<()> {
        Ok(())
    }
    fn rename_entry(&self, _source: &Path, _destination: &Path) -> io::Result<()> {
        Ok(())
    }
    fn names_a_root(&self, _path: &Path) -> bool {
        false
    }
}

/// `EXDEV` (`ERROR_NOT_SAME_DEVICE`) is hard to provoke in a test; its
/// kind maps to `IO_FAILED` with no copy.
#[test]
fn system_kinds_map_to_the_entry_failures() {
    let policy = UnrestrictedPolicy;
    let path = Path::new("entry");
    let classify = |kind| entry_failure(&policy, path, true, io::Error::from(kind));
    assert!(matches!(
        classify(io::ErrorKind::CrossesDevices),
        EntryFailure::CrossDevice
    ));
    assert!(matches!(
        classify(io::ErrorKind::AlreadyExists),
        EntryFailure::AlreadyExists
    ));
    assert!(matches!(
        classify(io::ErrorKind::DirectoryNotEmpty),
        EntryFailure::NotEmpty
    ));
    assert!(matches!(
        classify(io::ErrorKind::NotADirectory),
        EntryFailure::NotDirectory { symlink: false }
    ));
    assert!(matches!(
        classify(io::ErrorKind::NotFound),
        EntryFailure::Io(_)
    ));
}

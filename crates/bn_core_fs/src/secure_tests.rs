use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::{self, Write as _};
use std::os::unix::fs::{PermissionsExt as _, symlink};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use super::{Anchor, EntryKind, anchor_unrooted, is_private};

fn read_anchored_bytes(path: &Path) -> Vec<u8> {
    let mut reader = anchor_unrooted(path)
        .expect("anchor")
        .open_read()
        .expect("open anchored file");
    let mut out = Vec::new();
    io::copy(&mut reader, &mut out).expect("read anchored bytes");
    out
}

struct TempDir(PathBuf);

impl TempDir {
    fn new(label: &str) -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let id = COUNTER.fetch_add(1, Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("bn-core-fs-{label}-{}-{id}", std::process::id()));
        fs::create_dir_all(&path).expect("create temp dir");
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn only_owner_bits_are_private() {
    for mode in [0o700, 0o600, 0o400, 0o40_700] {
        assert!(is_private(mode), "{mode:o}");
    }
    for mode in [0o710, 0o701, 0o640, 0o604, 0o666, 0o2770] {
        assert!(!is_private(mode), "{mode:o}");
    }
}

#[test]
fn anchor_kind_distinguishes_file_dir_and_final_symlink_without_following() {
    let temp = TempDir::new("kind");
    let file_path = temp.path().join("plain.txt");
    let dir_path = temp.path().join("subdir");
    let link_to_file = temp.path().join("link_file");
    let link_to_dir = temp.path().join("link_dir");
    let missing_path = temp.path().join("missing");

    fs::write(&file_path, b"hello").expect("write file");
    fs::create_dir(&dir_path).expect("create dir");
    symlink(&file_path, &link_to_file).expect("symlink file");
    symlink(&dir_path, &link_to_dir).expect("symlink dir");

    assert_eq!(
        anchor_unrooted(&file_path)
            .expect("file anchor")
            .kind()
            .expect("file kind"),
        EntryKind::File
    );
    assert_eq!(
        anchor_unrooted(&dir_path)
            .expect("dir anchor")
            .kind()
            .expect("dir kind"),
        EntryKind::Directory
    );
    assert_eq!(
        anchor_unrooted(&link_to_file)
            .expect("link file anchor")
            .kind()
            .expect("link file kind"),
        EntryKind::Symlink
    );
    assert_eq!(
        anchor_unrooted(&link_to_dir)
            .expect("link dir anchor")
            .kind()
            .expect("link dir kind"),
        EntryKind::Symlink
    );
    assert_eq!(
        anchor_unrooted(&missing_path)
            .expect("missing anchor")
            .kind()
            .expect_err("missing must fail")
            .kind(),
        io::ErrorKind::NotFound
    );
}

#[test]
fn anchor_create_private_file_and_dir_enforce_owner_only_mode_and_refuse_symlink() {
    let temp = TempDir::new("private");
    let dir_path = temp.path().join("priv_dir");
    let file_path = temp.path().join("priv_file.txt");
    let outside = temp.path().join("outside.txt");
    let link_path = temp.path().join("link_target");

    fs::write(&outside, b"original").expect("write outside");
    symlink(&outside, &link_path).expect("create symlink");

    let dir_anchor = anchor_unrooted(&dir_path).expect("dir anchor");
    dir_anchor
        .create_private_directory()
        .expect("create private dir");
    let dir_mode = fs::metadata(&dir_path)
        .expect("dir meta")
        .permissions()
        .mode();
    assert!(
        is_private(dir_mode),
        "private dir leaked bits: {dir_mode:o}"
    );
    assert_eq!(
        dir_anchor
            .create_private_directory()
            .expect_err("duplicate dir must fail")
            .kind(),
        io::ErrorKind::AlreadyExists
    );

    let file_anchor = anchor_unrooted(&file_path).expect("file anchor");
    let mut created = file_anchor
        .create_private_file()
        .expect("create private file");
    created.write_all(b"secret").expect("write secret");
    drop(created);
    let file_mode = fs::metadata(&file_path)
        .expect("file meta")
        .permissions()
        .mode();
    assert!(
        is_private(file_mode),
        "private file leaked bits: {file_mode:o}"
    );
    assert_eq!(
        file_anchor
            .create_private_file()
            .expect_err("existing private file must fail")
            .kind(),
        io::ErrorKind::AlreadyExists
    );

    let link_anchor = anchor_unrooted(&link_path).expect("link anchor");
    assert_eq!(
        link_anchor
            .create_private_file()
            .expect_err("private create must refuse symlink")
            .kind(),
        io::ErrorKind::AlreadyExists
    );
    assert_eq!(
        read_anchored_bytes(&outside),
        b"original",
        "symlink target must never be modified"
    );
}

#[test]
fn anchor_open_read_and_rename_refuse_final_symlinks_and_non_empty_dirs() {
    let temp = TempDir::new("ops");
    let src_path = temp.path().join("src.txt");
    let dst_path = temp.path().join("dst.txt");
    let link_path = temp.path().join("link.txt");
    let dir_path = temp.path().join("nonempty");
    let nested_file = dir_path.join("child.txt");

    fs::write(&src_path, b"payload").expect("write src");
    symlink(&src_path, &link_path).expect("symlink src");
    fs::create_dir(&dir_path).expect("create dir");
    fs::write(&nested_file, b"x").expect("write child");

    assert_eq!(read_anchored_bytes(&src_path), b"payload");

    assert!(
        anchor_unrooted(&link_path)
            .expect("link anchor")
            .open_read()
            .is_err(),
        "open_read must refuse final symlink with O_NOFOLLOW"
    );

    // Rename refuses a symlink destination and refuses a directory destination.
    let src_anchor = anchor_unrooted(&src_path).expect("src anchor");
    let link_anchor = anchor_unrooted(&link_path).expect("link anchor");
    let dir_anchor = anchor_unrooted(&dir_path).expect("dir anchor");
    assert_eq!(
        src_anchor
            .rename_to(&link_anchor)
            .expect_err("rename onto symlink must fail")
            .kind(),
        io::ErrorKind::AlreadyExists
    );
    assert_eq!(
        src_anchor
            .rename_to(&dir_anchor)
            .expect_err("rename onto directory must fail")
            .kind(),
        io::ErrorKind::AlreadyExists
    );

    // Rename to a new regular name succeeds.
    let dst_anchor = anchor_unrooted(&dst_path).expect("dst anchor");
    src_anchor.rename_to(&dst_anchor).expect("rename to dst");
    assert!(!src_path.exists());
    assert_eq!(read_anchored_bytes(&dst_path), b"payload");

    // Non-empty directory removal fails, then succeeds once emptied.
    assert_eq!(
        dir_anchor
            .remove_empty_directory()
            .expect_err("non-empty dir removal must fail")
            .kind(),
        io::ErrorKind::DirectoryNotEmpty
    );
    fs::remove_file(&nested_file).expect("remove child");
    dir_anchor
        .remove_empty_directory()
        .expect("empty dir removal succeeds");
    assert!(!dir_path.exists());
}

#[test]
fn anchor_sibling_rejects_traversal_and_root_refuses_writes() {
    let temp = TempDir::new("root");
    let dir_file = File::open(temp.path()).expect("open temp dir");
    let root = Anchor::root(dir_file);

    assert_eq!(root.kind().expect("root kind"), EntryKind::Directory);
    assert_eq!(
        root.create_private_file()
            .expect_err("root is never a write target")
            .kind(),
        io::ErrorKind::AlreadyExists
    );
    assert_eq!(
        root.create_private_directory()
            .expect_err("root cannot be created")
            .kind(),
        io::ErrorKind::AlreadyExists
    );
    assert_eq!(
        root.remove_empty_directory()
            .expect_err("root cannot be removed")
            .kind(),
        io::ErrorKind::PermissionDenied
    );

    // Traversal and multi-segment sibling names are rejected.
    for bad in ["../escape", "a/b", "..", ".", "a\0b"] {
        assert!(
            root.sibling(OsStr::new(bad)).is_err(),
            "sibling must reject {bad:?}"
        );
    }
    let child = root
        .sibling(OsStr::new("safe.tmp"))
        .expect("single component sibling succeeds");
    let mut f = child.create_private_file().expect("create safe sibling");
    f.write_all(b"ok").expect("write");
    drop(f);
    child.remove_temporary_file();
    assert!(!temp.path().join("safe.tmp").exists());
}

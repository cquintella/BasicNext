use super::{OpenMode, RootedDir};
#[cfg(unix)]
use std::fs::File;
#[cfg(unix)]
use std::io;
use std::io::{Read, Write};
#[cfg(unix)]
use std::path::PathBuf;

fn fixture(name: &str) -> std::path::PathBuf {
    std::env::temp_dir().join(format!(
        "bn-secure-fs-{name}-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ))
}

#[cfg(unix)]
#[test]
fn directories_are_created_inside_the_root_only() {
    let base = fixture("create-dirs");
    let root = base.join("root");
    let outside = base.join("outside");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::create_dir_all(&outside).unwrap();
    std::os::unix::fs::symlink(&outside, root.join("redirect")).unwrap();
    std::os::unix::fs::symlink(outside.join("missing"), root.join("dangling")).unwrap();
    let rooted = RootedDir::new(&root).unwrap();

    rooted.create_dir_all(&root.join("a/b/c")).unwrap();
    assert!(root.join("a/b/c").is_dir());
    rooted.create_dir_all(&root.join("a/b")).unwrap();
    rooted.create_dir_all(&root).unwrap();
    for escape in ["redirect/new", "dangling", "dangling/new"] {
        let error = rooted.create_dir_all(&root.join(escape)).unwrap_err();
        assert!(super::is_policy_refusal(&error), "{escape}: {error}");
    }
    assert!(rooted.create_dir_all(&base.join("elsewhere")).is_err());
    assert_eq!(std::fs::read_dir(&outside).unwrap().count(), 0);
    assert!(!base.join("elsewhere").exists());
    std::fs::remove_dir_all(base).unwrap();
}

#[test]
fn only_policy_refusals_are_refusals() {
    let base = fixture("refusal");
    let root = base.join("root");
    std::fs::create_dir_all(&root).unwrap();
    let rooted = RootedDir::new(&root).unwrap();

    let outside = rooted
        .open(&base.join("other.txt"), OpenMode::Read)
        .unwrap_err();
    assert!(super::is_policy_refusal(&outside));
    let system = std::io::Error::from(std::io::ErrorKind::PermissionDenied);
    assert!(!super::is_policy_refusal(&system));
    std::fs::remove_dir_all(base).unwrap();
}

#[cfg(unix)]
#[test]
fn final_symlinks_cannot_be_read_or_truncated() {
    let base = fixture("final-link");
    let root = base.join("root");
    let outside = base.join("outside.txt");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(&outside, "secret").unwrap();
    std::os::unix::fs::symlink(&outside, root.join("link.txt")).unwrap();
    let rooted = RootedDir::new(&root).unwrap();

    assert!(rooted.open(&root.join("link.txt"), OpenMode::Read).is_err());
    assert!(
        rooted
            .open(&root.join("link.txt"), OpenMode::Write)
            .is_err()
    );
    assert_eq!(std::fs::read_to_string(&outside).unwrap(), "secret");
    std::fs::remove_dir_all(base).unwrap();
}

#[cfg(unix)]
#[test]
fn intermediate_symlinks_cannot_escape_the_root() {
    let base = fixture("parent-link");
    let root = base.join("root");
    let outside = base.join("outside");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(outside.join("secret.txt"), "secret").unwrap();
    std::os::unix::fs::symlink(&outside, root.join("redirect")).unwrap();
    let rooted = RootedDir::new(&root).unwrap();

    assert!(
        rooted
            .open(&root.join("redirect/secret.txt"), OpenMode::Read)
            .is_err()
    );
    std::fs::remove_dir_all(base).unwrap();
}

#[cfg(unix)]
#[test]
fn held_root_descriptor_prevents_root_replacement_race() {
    let base = fixture("root-swap");
    let root = base.join("root");
    let moved = base.join("original-root");
    let outside = base.join("outside");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(root.join("value.txt"), "inside").unwrap();
    std::fs::write(outside.join("value.txt"), "outside").unwrap();
    let rooted = RootedDir::new(&root).unwrap();
    std::fs::rename(&root, &moved).unwrap();
    std::os::unix::fs::symlink(&outside, &root).unwrap();

    let mut file = rooted
        .open(&root.join("value.txt"), OpenMode::Write)
        .unwrap();
    file.write_all(b"safe").unwrap();
    drop(file);
    assert_eq!(
        std::fs::read_to_string(outside.join("value.txt")).unwrap(),
        "outside"
    );
    assert_eq!(
        std::fs::read_to_string(moved.join("value.txt")).unwrap(),
        "safe"
    );
    std::fs::remove_file(root).unwrap();
    std::fs::remove_dir_all(base).unwrap();
}

#[cfg(unix)]
#[test]
fn rooted_read_uses_the_opened_file() {
    let base = fixture("read");
    let root = base.join("root");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("value.txt"), "inside").unwrap();
    let rooted = RootedDir::new(&root).unwrap();

    let mut text = String::new();
    rooted
        .open(&root.join("value.txt"), OpenMode::Read)
        .unwrap()
        .read_to_string(&mut text)
        .unwrap();
    assert_eq!(text, "inside");
    std::fs::remove_dir_all(base).unwrap();
}

#[cfg(unix)]
#[test]
fn symlinks_cannot_be_appended_or_removed() {
    let base = fixture("append-delete-link");
    let root = base.join("root");
    let outside = base.join("outside.txt");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(&outside, "secret").unwrap();
    let link = root.join("link.txt");
    std::os::unix::fs::symlink(&outside, &link).unwrap();
    let rooted = RootedDir::new(&root).unwrap();

    assert!(rooted.open(&link, OpenMode::Append).is_err());
    assert!(rooted.remove_file(&link).is_err());
    assert_eq!(std::fs::read_to_string(&outside).unwrap(), "secret");
    assert!(link.is_symlink());
    std::fs::remove_dir_all(base).unwrap();
}

#[cfg(unix)]
#[test]
#[expect(
    clippy::verbose_file_reads,
    reason = "the file comes from the policy-checked opener; std::fs::read would bypass the filesystem policy and is a disallowed method"
)]
fn concurrent_intermediate_symlink_swap_never_reads_outside() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    let base = fixture("concurrent-swap");
    let root = base.join("root");
    let live = root.join("live");
    let parked = root.join("parked");
    let outside = base.join("outside");
    std::fs::create_dir_all(&live).unwrap();
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(live.join("value.txt"), "inside").unwrap();
    std::fs::write(outside.join("value.txt"), "outside").unwrap();
    let rooted = RootedDir::new(&root).unwrap();
    let running = Arc::new(AtomicBool::new(true));
    let attacker_running = Arc::clone(&running);
    let attacker_live = live.clone();
    let attacker_parked = parked.clone();
    let attacker_outside = outside.clone();
    let attacker = std::thread::spawn(move || {
        for _ in 0..2_000 {
            std::fs::rename(&attacker_live, &attacker_parked).unwrap();
            std::os::unix::fs::symlink(&attacker_outside, &attacker_live).unwrap();
            std::fs::remove_file(&attacker_live).unwrap();
            std::fs::rename(&attacker_parked, &attacker_live).unwrap();
        }
        attacker_running.store(false, Ordering::Release);
    });

    while running.load(Ordering::Acquire) {
        if let Ok(mut file) = rooted.open(&live.join("value.txt"), OpenMode::Read) {
            let mut text = String::new();
            file.read_to_string(&mut text).unwrap();
            assert_eq!(text, "inside");
        }
    }
    attacker.join().unwrap();
    std::fs::remove_dir_all(base).unwrap();
}

/// Stages an output and puts another file in the place of its entry.
#[cfg(unix)]
fn stage_with_a_foreign_entry(label: &str) -> (PathBuf, File, super::PrivateOutput, PathBuf) {
    let directory = std::env::temp_dir().join(format!("bn-stage-{label}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&directory);
    std::fs::create_dir_all(&directory).expect("create the directory");
    let target = directory.join("result.bin");
    let (file, output) = crate::policy::FsPolicy::unrestricted()
        .stage_private_output(&target)
        .expect("stage the output");
    let stage = std::fs::read_dir(&directory)
        .expect("list")
        .map(|entry| entry.expect("entry").path())
        .find(|path| path.is_dir())
        .expect("the staging directory");
    let entry = stage.join("output");
    std::fs::remove_file(&entry).expect("take the staged file away");
    std::fs::write(&entry, "foreign").expect("put another file there");
    (target, file, output, entry)
}

#[cfg(unix)]
#[test]
fn a_discard_leaves_a_file_that_is_not_the_staged_one() {
    let (target, file, output, entry) = stage_with_a_foreign_entry("discard");
    drop(file);
    let refused = output.discard().expect_err("another file");
    assert_eq!(refused.kind(), io::ErrorKind::PermissionDenied);
    assert_eq!(std::fs::read_to_string(&entry).expect("read"), "foreign");
    assert!(!target.exists());
    let _ = std::fs::remove_dir_all(target.parent().expect("parent"));
}

#[cfg(unix)]
#[test]
fn a_file_that_is_not_the_staged_one_is_never_published() {
    let (target, file, output, entry) = stage_with_a_foreign_entry("publish");
    let refused = crate::policy::FsPolicy::unrestricted()
        .publish_private_output(&target, file, output)
        .expect_err("another file");
    assert_eq!(refused.kind(), io::ErrorKind::PermissionDenied);
    assert!(!target.exists(), "nothing is published");
    assert_eq!(std::fs::read_to_string(&entry).expect("read"), "foreign");
    let _ = std::fs::remove_dir_all(target.parent().expect("parent"));
}

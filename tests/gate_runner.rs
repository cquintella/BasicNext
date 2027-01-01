//! The isolated gate harness runs one real checker on a copy of the tracked
//! sources and tells a clean tree, a rule rejection, a checker failure and a
//! restored tree apart, without touching the checkout or leaving a tree.

#![allow(
    clippy::expect_used,
    clippy::panic,
    clippy::let_underscore_must_use,
    clippy::string_slice,
    unreachable_pub,
    reason = "integration tests and test helpers"
)]

mod support;

#[allow(
    dead_code,
    reason = "shared gate support; in_tree is used by tests/gate_arch.rs"
)]
#[path = "support/gate_runner.rs"]
mod gate_runner;

use gate_runner::{Checker, IsolatedTree, Rejection, SourceFiles, TrackedState, Verdict};
use support::workspace_root;

const SHARED_CORES: &str = "tests/check-shared-cores.sh";
const SHARED_CORES_INPUTS: &[&str] = &["src", "crates", "libraries", "tests/bn_rt_modules.list"];
const PLANTED: &str = "crates/bn_interp/src/planted_queue.rs";
const SECOND_QUEUE: &str = "struct QueueInner { worker_handles: Vec<()> }\n";

#[test]
fn one_checker_tells_clean_violating_unavailable_and_restored_inputs_apart() {
    let root = workspace_root();
    let before = TrackedState::capture(&root, SHARED_CORES_INPUTS).expect("capture the checkout");
    let tree = IsolatedTree::from_tracked("gate-runner", SHARED_CORES_INPUTS)
        .expect("copy tracked sources");
    let checker = Checker::shell(SHARED_CORES);

    assert_eq!(
        checker.run(tree.root()).expect("run on the clean copy"),
        Verdict::Clean
    );

    let change = tree
        .change(PLANTED, Some(SECOND_QUEUE))
        .expect("plant a second worker pool");
    match checker.run(tree.root()).expect("run on the violating copy") {
        Verdict::Rejected(rejections) => {
            assert_eq!(rejections.len(), 1, "{rejections:#?}");
            let Rejection { rule, message } = &rejections[0];
            assert_eq!(rule, "SHARED-CORES-DISPATCH");
            assert!(message.ends_with(PLANTED), "{message}");
        }
        other => panic!("expected a rejection, got {other:?}"),
    }

    let absent = tree.root().join("absent-root");
    match checker.run(&absent).expect("run on an unavailable input") {
        Verdict::CheckerFailure { .. } => {}
        other => panic!("an unavailable input must be a checker failure, got {other:?}"),
    }

    change.restore().expect("restore the copy");
    assert_eq!(
        checker.run(tree.root()).expect("run on the restored copy"),
        Verdict::Clean
    );

    let copy = tree.root().to_owned();
    drop(tree);
    assert!(
        !copy.exists(),
        "temporary tree left behind: {}",
        copy.display()
    );
    assert_eq!(
        TrackedState::capture(&root, SHARED_CORES_INPUTS).expect("capture the checkout again"),
        before
    );
}

#[test]
fn a_nonzero_exit_without_a_rule_and_a_rule_with_a_zero_exit_are_checker_failures() {
    assert!(matches!(
        Verdict::classify(Some(1), ""),
        Verdict::CheckerFailure { .. }
    ));
    assert!(matches!(
        Verdict::classify(Some(0), "gate rule SHARED-CORES-DISPATCH: masked\n"),
        Verdict::CheckerFailure { .. }
    ));
    assert!(matches!(
        Verdict::classify(None, ""),
        Verdict::CheckerFailure { .. }
    ));
    assert_eq!(Verdict::classify(Some(0), "rg: note\n"), Verdict::Clean);
}

#[test]
fn a_copy_without_git_lists_the_same_source_files() {
    let root = workspace_root();
    let tree = IsolatedTree::from_tracked("gate-runner-walk", SHARED_CORES_INPUTS)
        .expect("copy tracked sources");
    assert!(!tree.root().join(".git").exists(), "the copy has no git");
    assert_eq!(
        SourceFiles::list(tree.root(), SHARED_CORES_INPUTS).expect("walk the copy"),
        SourceFiles::list(&root, SHARED_CORES_INPUTS).expect("list the checkout"),
    );
    assert_eq!(
        TrackedState::capture(tree.root(), SHARED_CORES_INPUTS).expect("fingerprint the copy"),
        TrackedState::capture(&root, SHARED_CORES_INPUTS).expect("fingerprint the checkout"),
    );
}

/// A checkout with one tracked file, one untracked file, and the folder `bnc`
/// builds in, beside the program.
fn checkout() -> support::TestDir {
    let directory = support::TestDir::new("gate-runner-checkout").expect("directory");
    let build = directory.join("src/.program.bnbuild-1-2-0");
    std::fs::create_dir_all(&build).expect("build folder");
    std::fs::write(build.join("module.ll"), "").expect("build file");
    std::fs::write(directory.join("src/tracked.rs"), "tracked").expect("tracked file");
    std::fs::write(directory.join("src/new.rs"), "new").expect("untracked file");
    std::fs::copy(
        workspace_root().join(".gitignore"),
        directory.join(".gitignore"),
    )
    .expect("the ignore rules");
    for arguments in [&["init", "-q"][..], &["add", "src/tracked.rs"]] {
        let status = std::process::Command::new("git")
            .arg("-C")
            .arg(directory.path())
            .args(arguments)
            .status()
            .expect("run git");
        assert!(status.success(), "git {arguments:?}");
    }
    directory
}

#[test]
fn the_build_folder_of_bnc_is_not_a_source() {
    let checkout = checkout();
    let sources = ["src/new.rs", "src/tracked.rs"];
    let listed = SourceFiles::list(checkout.path(), &["src"]).expect("list with git");
    assert_eq!(listed, sources);
    std::fs::rename(checkout.join(".git"), checkout.join("git")).expect("a copy without git");
    let walked = SourceFiles::list(checkout.path(), &["src"]).expect("list without git");
    assert_eq!(walked, sources);
}

/// Another job of a gate may remove a file between the listing and the copy.
#[test]
fn only_an_untracked_file_may_vanish_while_the_tree_is_copied() {
    let checkout = checkout();
    let files = SourceFiles::list(checkout.path(), &["src"]).expect("list the checkout");

    std::fs::remove_file(checkout.join("src/new.rs")).expect("remove the untracked file");
    let copy = support::TestDir::new("gate-runner-copy").expect("directory");
    SourceFiles::copy(checkout.path(), &files, copy.path()).expect("copy what is left");
    assert!(copy.join("src/tracked.rs").is_file());
    assert!(!copy.join("src/new.rs").exists());

    std::fs::remove_file(checkout.join("src/tracked.rs")).expect("remove the tracked file");
    let error = SourceFiles::copy(checkout.path(), &files, copy.path())
        .expect_err("a tracked file is missing");
    assert!(error.to_string().contains("src/tracked.rs"), "{error}");
}

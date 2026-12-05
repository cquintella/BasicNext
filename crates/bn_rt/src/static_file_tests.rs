// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Unit tests of `static_file`: bounded reads under the filesystem policy.

use super::{StaticReadError, read};
use crate::policy::FsPolicy;
use crate::secure_fs::RootedDir;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::Duration;

/// A read that does not finish in this time is taken as blocked.
const BLOCKED_AFTER: Duration = Duration::from_secs(5);

struct Tree {
    base: PathBuf,
    inside: PathBuf,
    outside: PathBuf,
}

impl Tree {
    fn new(label: &str) -> Self {
        let base = std::env::temp_dir().join(format!("bn-static-{label}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).expect("base");
        let base = base.canonicalize().expect("canonical base");
        let inside = base.join("inside");
        let outside = base.join("outside");
        std::fs::create_dir_all(&inside).expect("inside");
        std::fs::create_dir_all(&outside).expect("outside");
        std::fs::write(inside.join("page.txt"), b"page").expect("page");
        std::fs::write(outside.join("secret.txt"), b"secret").expect("secret");
        std::fs::create_dir_all(inside.join("folder")).expect("folder");
        #[cfg(unix)]
        {
            let status = std::process::Command::new("mkfifo")
                .arg(inside.join("pipe"))
                .status()
                .expect("mkfifo command");
            assert!(status.success(), "mkfifo");
        }
        Self {
            base,
            inside,
            outside,
        }
    }

    fn rooted(&self) -> FsPolicy {
        FsPolicy::rooted(
            vec![RootedDir::new(&self.inside).expect("root")],
            Vec::new(),
        )
    }
}

impl Drop for Tree {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.base);
    }
}

/// Runs `read` on another thread; a read still running after
/// `BLOCKED_AFTER` fails the test instead of hanging it.
#[expect(
    clippy::unwrap_in_result,
    reason = "a read that blocks is the failure this test helper reports"
)]
fn read_bounded(policy: FsPolicy, path: &Path, max: usize) -> Result<Vec<u8>, StaticReadError> {
    let (sender, receiver) = mpsc::channel();
    let path = path.to_path_buf();
    std::thread::spawn(move || {
        let _ = sender.send(read(&policy, &path, max).map(|file| file.bytes));
    });
    receiver
        .recv_timeout(BLOCKED_AFTER)
        .expect("the read finished instead of blocking")
}

#[test]
fn a_static_read_serves_only_regular_files_inside_the_policy() {
    let tree = Tree::new("policy");
    for policy in [FsPolicy::unrestricted(), tree.rooted()] {
        assert_eq!(
            read_bounded(policy.clone(), &tree.inside.join("page.txt"), 16),
            Ok(b"page".to_vec())
        );
        assert_eq!(
            read_bounded(policy.clone(), &tree.inside.join("page.txt"), 2),
            Err(StaticReadError::TooLarge)
        );
        assert_eq!(
            read_bounded(policy.clone(), &tree.inside.join("absent"), 16),
            Err(StaticReadError::NotFound)
        );
        assert_eq!(
            read_bounded(policy.clone(), &tree.inside.join("folder"), 16),
            Err(StaticReadError::NotFound)
        );
        #[cfg(unix)]
        assert_eq!(
            read_bounded(policy, &tree.inside.join("pipe"), 16),
            Err(StaticReadError::NotFound),
            "a FIFO is refused without blocking"
        );
    }
    assert_eq!(
        read_bounded(tree.rooted(), &tree.outside.join("secret.txt"), 16),
        Err(StaticReadError::Forbidden),
        "outside the read root"
    );
}

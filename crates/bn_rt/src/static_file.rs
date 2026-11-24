// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! One file a static HTTP mount serves, read under the filesystem
//! policy. One producer for both backends: the interpreter's opener calls
//! [`read`], the compiled server reaches it through
//! [`bn_rt_static_file_read`], so a path gets the same answer on each.
//!
//! Only a regular file is served. The open never waits (a FIFO in the
//! directory would hold a server thread until a writer appeared), and the
//! type and size come from the opened descriptor, not from the path.
use std::io::Read as _;
use std::path::Path;

use bn_core_fs::FsEntryPolicy as _;

use super::policy::FsPolicy;

/// Why a static file was not served.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum StaticReadError {
    /// Missing, or not a regular file (a directory, a FIFO, a device).
    NotFound,
    /// The policy refuses the path, or the system refuses access.
    Forbidden,
    /// Larger than the server's limit.
    TooLarge,
    /// Any other failure, with the system's message.
    Io(String),
}

/// The bytes of a served file and its modification time.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct StaticFile {
    pub bytes: Vec<u8>,
    pub mtime_secs: u64,
}

/// Reads `path` for a static mount: a regular file of at most `max_bytes`
/// bytes that `policy` lets this process read.
///
/// # Errors
///
/// [`StaticReadError`]: the reason the file is not served.
pub fn read(
    policy: &FsPolicy,
    path: &Path,
    max_bytes: usize,
) -> Result<StaticFile, StaticReadError> {
    if !policy.allows_path(path, false) {
        return Err(StaticReadError::Forbidden);
    }
    let file = policy
        .open_regular(path)
        .map_err(|error| match error.kind() {
            std::io::ErrorKind::NotFound | std::io::ErrorKind::InvalidInput => {
                StaticReadError::NotFound
            }
            // Windows refuses to open a directory as a file.
            std::io::ErrorKind::PermissionDenied if path.is_dir() => StaticReadError::NotFound,
            std::io::ErrorKind::PermissionDenied => StaticReadError::Forbidden,
            _ => StaticReadError::Io(error.to_string()),
        })?;
    let meta = file
        .metadata()
        .map_err(|error| StaticReadError::Io(error.to_string()))?;
    let limit = u64::try_from(max_bytes).unwrap_or(u64::MAX);
    if meta.len() > limit {
        return Err(StaticReadError::TooLarge);
    }
    let mtime_secs = meta
        .modified()
        .ok()
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |since| since.as_secs());
    let mut bytes = Vec::with_capacity(usize::try_from(meta.len()).unwrap_or(max_bytes));
    // One byte past the limit shows a file that grew after the size check.
    file.take(limit.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|error| StaticReadError::Io(error.to_string()))?;
    if bytes.len() > max_bytes {
        return Err(StaticReadError::TooLarge);
    }
    Ok(StaticFile { bytes, mtime_secs })
}

/// Reads `path` under the current process filesystem policy.
///
/// # Errors
///
/// [`StaticReadError`]: the reason the file is not served, or
/// [`StaticReadError::Forbidden`] when the policy denies filesystem access.
pub fn read_under_policy(path: &Path, max_bytes: usize) -> Result<StaticFile, StaticReadError> {
    if !super::policy::allows(super::policy::POLICY_FILESYSTEM) {
        return Err(StaticReadError::Forbidden);
    }
    super::policy::with_fs(|policy| read(policy, path, max_bytes))
}

#[cfg(test)]
mod tests {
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
            let base =
                std::env::temp_dir().join(format!("bn-static-{label}-{}", std::process::id()));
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
}

//! Execution policy for HOST calls: one value type,
//! [`Policy`], shared by the interpreter (`HostEnv` owns one) and the compiled
//! image (one `RwLock` static installed by `bn_rt_policy_init`); one
//! environment parser, [`Policy::narrow_from_env`]; the filesystem decision
//! ([`FsPolicy`]) and the HOST.Exec ceilings live here and nowhere else. The
//! C ABI at the bottom is what LLVM-emitted `Start` calls before user code.
#![allow(unsafe_code)] // C ABI exports are the native policy boundary.

use std::{
    ffi::{CStr, c_char},
    fs::{File, OpenOptions},
    io,
    path::Path,
    sync::{PoisonError, RwLock, RwLockReadGuard, RwLockWriteGuard},
    time::Duration,
};

use super::secure_fs::{Anchor, EntryKind, OpenMode, RootedDir, anchor_unrooted, denied};
pub use bn_core_fs::FsEntryPolicy;

pub(crate) const POLICY_CLOCK: u64 = 1 << 0;
pub const POLICY_CONSOLE: u64 = 1 << 1;
pub const POLICY_FILESYSTEM: u64 = 1 << 2;
pub const POLICY_NET: u64 = 1 << 3;
pub const POLICY_DISPATCH: u64 = 1 << 4;
pub(crate) const POLICY_RANDOM: u64 = 1 << 5;
pub(crate) const POLICY_EXEC: u64 = 1 << 6;
pub(crate) const POLICY_ENV: u64 = 1 << 7;
pub(crate) const POLICY_ALL: u64 = POLICY_CLOCK
    | POLICY_CONSOLE
    | POLICY_FILESYSTEM
    | POLICY_NET
    | POLICY_DISPATCH
    | POLICY_RANDOM
    | POLICY_EXEC
    | POLICY_ENV;
pub(crate) const POLICY_VERSION: u32 = 1;
pub(crate) const POLICY_OK: i32 = 0;
pub(crate) const POLICY_INVALID: i32 = 2;

/// Compiled HOST.Exec ceilings (D-H1-02). Policy may reduce these, never widen.
pub(crate) const EXEC_CAPTURE_DEFAULT: usize = 16 * 1024 * 1024;
pub(crate) const EXEC_TIMEOUT_DEFAULT: Duration = Duration::from_secs(60);

fn fs_outside_policy() -> &'static str {
    bn_catalog::text("file", "policy.outside_roots")
}

fn fs_writes_denied() -> &'static str {
    bn_catalog::text("file", "policy.writes_denied")
}
/// Clears `O_NONBLOCK` on `file`, so reads wait for data as usual.
#[cfg(unix)]
fn blocking(file: &File) -> io::Result<()> {
    use std::os::fd::AsRawFd as _;
    let descriptor = file.as_raw_fd();
    // SAFETY: `descriptor` belongs to `file`, which is open for this call.
    let flags = unsafe { libc::fcntl(descriptor, libc::F_GETFL) };
    if flags < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: as above; only the status flags change.
    if unsafe { libc::fcntl(descriptor, libc::F_SETFL, flags & !libc::O_NONBLOCK) } < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// One side (read or write) of the filesystem scope. `Rooted` with no roots
/// denies every path.
#[derive(Clone, Debug)]
enum Scope {
    Unrestricted,
    Rooted(Vec<RootedDir>),
}

impl Scope {
    fn denies_everything(&self) -> bool {
        matches!(self, Self::Rooted(roots) if roots.is_empty())
    }

    fn names_a_root(&self, path: &Path) -> bool {
        match self {
            Self::Unrestricted => false,
            Self::Rooted(roots) => roots
                .iter()
                .any(|root| root.covers(path) && !root.contains(path)),
        }
    }

    fn root_for(&self, path: &Path) -> io::Result<Option<&RootedDir>> {
        match self {
            Self::Unrestricted => Ok(None),
            Self::Rooted(roots) => roots
                .iter()
                .filter(|root| root.covers(path))
                .max_by_key(|root| root.path().components().count())
                .map(Some)
                .ok_or_else(|| denied(fs_outside_policy())),
        }
    }
}

/// The filesystem decision: which paths may be read, written, or removed.
#[derive(Clone, Debug)]
pub struct FsPolicy {
    read: Scope,
    write: Scope,
    read_only: bool,
}

impl FsPolicy {
    #[must_use]
    pub const fn unrestricted() -> Self {
        Self {
            read: Scope::Unrestricted,
            write: Scope::Unrestricted,
            read_only: false,
        }
    }

    /// Every path denied (a sandbox with no roots).
    #[must_use]
    pub const fn denied() -> Self {
        Self {
            read: Scope::Rooted(Vec::new()),
            write: Scope::Rooted(Vec::new()),
            read_only: false,
        }
    }

    /// Reads and writes confined to canonical directory roots; an empty list
    /// denies that operation.
    #[must_use]
    pub const fn rooted(read_roots: Vec<RootedDir>, write_roots: Vec<RootedDir>) -> Self {
        Self {
            read: Scope::Rooted(read_roots),
            write: Scope::Rooted(write_roots),
            read_only: false,
        }
    }

    /// Adds a root to the read (or write) scope; an unrestricted scope becomes
    /// rooted at that directory.
    pub(crate) fn add_root(&mut self, write: bool, root: RootedDir) {
        let scope = if write {
            &mut self.write
        } else {
            &mut self.read
        };
        match scope {
            Scope::Rooted(roots) => roots.push(root),
            Scope::Unrestricted => *scope = Scope::Rooted(vec![root]),
        }
    }

    /// Denies writes and deletions while keeping the read scope.
    pub const fn set_read_only(&mut self) {
        self.read_only = true;
    }

    /// Whether `HOST.FileSystem` may be bound at all (some path could succeed).
    #[must_use]
    pub fn allows_capability(&self) -> bool {
        !self.read.denies_everything() || !(self.read_only || self.write.denies_everything())
    }

    /// Opens `path` for reading only when it is a regular file. The open never
    /// waits (a FIFO would block until a writer appears), and the type is read
    /// from the opened descriptor, so a swap after a path check changes
    /// nothing. The file returned reads in blocking mode.
    ///
    /// # Errors
    ///
    /// As [`Self::open`]; `InvalidInput` when the entry is not a regular file.
    pub fn open_regular(&self, path: &Path) -> io::Result<File> {
        let file = match self.read.root_for(path)? {
            Some(root) => root.open_nonblocking(path)?,
            None => {
                let mut options = OpenOptions::new();
                options.read(true);
                #[cfg(unix)]
                std::os::unix::fs::OpenOptionsExt::custom_flags(&mut options, libc::O_NONBLOCK);
                options.open(path)?
            }
        };
        if !file.metadata()?.is_file() {
            // Callers map the kind; no text reaches a user.
            return Err(io::ErrorKind::InvalidInput.into());
        }
        #[cfg(unix)]
        blocking(&file)?;
        Ok(file)
    }

    /// # Errors
    ///
    /// Propagates the I/O error; `PermissionDenied` when writes are denied or
    /// the path is outside the policy roots.
    pub fn open(&self, path: &Path, mode: OpenMode) -> io::Result<File> {
        let write = mode != OpenMode::Read;
        if write && self.read_only {
            return Err(denied(fs_writes_denied()));
        }
        let scope = if write { &self.write } else { &self.read };
        match scope.root_for(path)? {
            Some(root) => root.open(path, mode),
            None => {
                let mut options = OpenOptions::new();
                match mode {
                    OpenMode::Read => {
                        options.read(true);
                    }
                    OpenMode::Write => {
                        options.write(true).create(true).truncate(true);
                    }
                    OpenMode::Append => {
                        options.append(true).create(true);
                    }
                }
                options.open(path)
            }
        }
    }

    /// Creates the directory `path` and its missing ancestors inside the write
    /// roots, never through a symlink (`RootedDir::create_dir_all`).
    ///
    /// # Errors
    ///
    /// Propagates the I/O error; `PermissionDenied` when writes are denied,
    /// the path is outside the write roots, or it traverses a symlink.
    pub fn create_dir_all(&self, path: &Path) -> io::Result<()> {
        if self.read_only {
            return Err(denied(fs_writes_denied()));
        }
        match self.write.root_for(path)? {
            Some(root) => root.create_dir_all(path),
            None => std::fs::create_dir_all(path),
        }
    }

    /// The anchor of `path` in the read or the write roots: the root walk
    /// when the scope is rooted, a plain open otherwise.
    fn anchor(&self, path: &Path, write: bool) -> io::Result<Anchor> {
        if write && self.read_only {
            return Err(denied(fs_writes_denied()));
        }
        let scope = if write { &self.write } else { &self.read };
        match scope.root_for(path)? {
            Some(root) => root.anchor(path),
            None => anchor_unrooted(path),
        }
    }
}

impl bn_core_fs::FsEntryPolicy for FsPolicy {
    fn allows_path(&self, path: &Path, write: bool) -> bool {
        if write && self.read_only {
            return false;
        }
        match if write { &self.write } else { &self.read } {
            Scope::Unrestricted => true,
            Scope::Rooted(roots) => roots.iter().any(|root| root.contains_resolved(path)),
        }
    }

    fn denial_reason(&self, write: bool) -> &'static str {
        let scope = if write { &self.write } else { &self.read };
        if write && self.read_only {
            bn_catalog::text("file", "policy.reads_only.cause")
        } else if scope.denies_everything() {
            bn_catalog::text("file", "policy.denied.cause")
        } else {
            bn_catalog::text("file", "policy.outside_roots.cause")
        }
    }

    fn entry_kind(&self, path: &Path) -> io::Result<EntryKind> {
        self.anchor(path, false)?.kind()
    }

    fn writable_entry_kind(&self, path: &Path) -> io::Result<EntryKind> {
        self.anchor(path, true)?.kind()
    }

    fn change_directory(&self, path: &Path) -> io::Result<()> {
        self.anchor(path, false)?.change_directory()
    }

    fn create_private_directory(&self, path: &Path) -> io::Result<()> {
        self.anchor(path, true)?.create_private_directory()
    }

    fn create_private_file(&self, path: &Path) -> io::Result<File> {
        self.anchor(path, true)?.create_private_file()
    }

    fn remove_empty_directory(&self, path: &Path) -> io::Result<()> {
        self.anchor(path, true)?.remove_empty_directory()
    }

    fn open_entry(&self, path: &Path) -> io::Result<File> {
        self.anchor(path, false)?.open_read()
    }

    fn remove_file(&self, path: &Path) -> io::Result<()> {
        if self.read_only {
            return Err(denied(fs_writes_denied()));
        }
        match self.write.root_for(path)? {
            Some(root) => root.remove_file(path),
            None => std::fs::remove_file(path),
        }
    }

    fn rename_entry(&self, source: &Path, destination: &Path) -> io::Result<()> {
        let src = self.anchor(source, true)?;
        let target = self.anchor(destination, true)?;
        src.rename_to(&target)
    }

    fn names_a_root(&self, path: &Path) -> bool {
        [&self.read, &self.write]
            .into_iter()
            .any(|scope| scope.names_a_root(path))
    }
}

/// A policy input that the environment supplied with a value outside its domain.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PolicyError {
    pub variable: &'static str,
    pub value: String,
    pub expected: &'static str,
}

impl std::fmt::Display for PolicyError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let message = bn_catalog::fill(
            "config",
            "policy.invalid_error",
            &[
                ("variable", &self.variable),
                ("value", &self.value),
                ("expected", &self.expected),
            ],
        );
        formatter.write_str(&message)
    }
}

impl std::error::Error for PolicyError {}

/// The execution policy in force for one process: capability bits (tighten-only
/// under an artifact ceiling), HOST.Exec ceilings, and the filesystem scope.
#[derive(Clone, Debug)]
pub struct Policy {
    ceiling: u64,
    effective: u64,
    exec_timeout: Duration,
    exec_capture_limit: usize,
    fs: FsPolicy,
}

impl Policy {
    /// Everything allowed, compiled ceilings in force, filesystem unrestricted.
    #[must_use]
    pub const fn unrestricted() -> Self {
        Self {
            ceiling: POLICY_ALL,
            effective: POLICY_ALL,
            exec_timeout: EXEC_TIMEOUT_DEFAULT,
            exec_capture_limit: EXEC_CAPTURE_DEFAULT,
            fs: FsPolicy::unrestricted(),
        }
    }

    #[must_use]
    pub const fn allows(&self, capability: u64) -> bool {
        self.effective & capability == capability
    }

    /// The HOST.Exec policy for one call.
    #[must_use]
    pub const fn exec(&self) -> bn_host_exec::Policy {
        bn_host_exec::Policy {
            allowed: self.allows(POLICY_EXEC),
            timeout: self.exec_timeout,
            capture_limit: self.exec_capture_limit,
        }
    }

    /// The HOST.Env policy for one call.
    #[must_use]
    pub const fn env(&self) -> bn_host_env::Policy {
        bn_host_env::Policy {
            allowed: self.allows(POLICY_ENV),
        }
    }

    #[must_use]
    pub const fn fs(&self) -> &FsPolicy {
        &self.fs
    }

    pub const fn fs_mut(&mut self) -> &mut FsPolicy {
        &mut self.fs
    }

    /// Installs or narrows the artifact ceiling; repeated calls never widen it.
    pub(crate) const fn install_ceiling(&mut self, ceiling: u64) {
        self.ceiling &= ceiling;
        self.effective &= self.ceiling;
    }

    /// Restricts the effective capabilities; bits outside the ceiling are ignored.
    pub(crate) const fn restrict(&mut self, mask: u64) {
        self.effective &= mask & self.ceiling;
    }

    pub const fn deny_exec(&mut self) {
        self.restrict(!POLICY_EXEC);
    }

    pub const fn deny_net(&mut self) {
        self.restrict(!POLICY_NET);
    }

    pub(crate) const fn deny_env(&mut self) {
        self.restrict(!POLICY_ENV);
    }

    /// Denies the capability bit and every path.
    pub fn deny_filesystem(&mut self) {
        self.restrict(!POLICY_FILESYSTEM);
        self.fs = FsPolicy::denied();
    }

    /// Reduces the HOST.Exec wall-clock ceiling; larger values have no effect.
    pub fn reduce_exec_timeout(&mut self, timeout: Duration) {
        self.exec_timeout = self.exec_timeout.min(timeout);
    }

    /// Reduces the HOST.Exec per-stream capture ceiling; larger values have no effect.
    pub const fn reduce_exec_capture_limit(&mut self, bytes: usize) {
        if bytes < self.exec_capture_limit {
            self.exec_capture_limit = bytes;
        }
    }

    /// Narrows this policy from the four environment inputs
    /// (`BN_FS_POLICY`, `BN_EXEC_POLICY`, `BN_EXEC_CAPTURE_LIMIT`,
    /// `BN_EXEC_TIMEOUT_MS`), read through `get` so callers decide where the
    /// environment comes from and read it once. Absent or empty inputs leave
    /// the policy unchanged; inputs can only narrow it.
    ///
    /// # Errors
    ///
    /// Returns the first malformed input **without applying any of them**.
    pub fn narrow_from_env(
        &mut self,
        get: impl Fn(&str) -> Option<String>,
    ) -> Result<(), PolicyError> {
        let text = |variable: &'static str| get(variable).filter(|value| !value.is_empty());
        let integer = |variable: &'static str| -> Result<Option<u64>, PolicyError> {
            text(variable)
                .map(|value| {
                    value.parse::<u64>().map_err(|_| PolicyError {
                        variable,
                        value,
                        expected: bn_catalog::text("config", "policy.expect_non_negative_int"),
                    })
                })
                .transpose()
        };
        let env_fs = bn_catalog::text("config", "policy.env_fs");
        let fs = match text(env_fs).as_deref() {
            None => None,
            Some("deny") => Some(true),
            Some("read-only") => Some(false),
            Some(value) => {
                return Err(PolicyError {
                    variable: env_fs,
                    value: value.to_owned(),
                    expected: bn_catalog::text("config", "policy.expect_fs"),
                });
            }
        };
        let env_exec = bn_catalog::text("config", "policy.env_exec");
        let exec_denied = match text(env_exec).as_deref() {
            None => false,
            Some("deny") => true,
            Some(value) => {
                return Err(PolicyError {
                    variable: env_exec,
                    value: value.to_owned(),
                    expected: bn_catalog::text("config", "policy.expect_deny"),
                });
            }
        };
        let env_env = bn_catalog::text("config", "policy.env_env");
        let env_denied = match text(env_env).as_deref() {
            None => false,
            Some("deny") => true,
            Some(value) => {
                return Err(PolicyError {
                    variable: env_env,
                    value: value.to_owned(),
                    expected: bn_catalog::text("config", "policy.expect_deny"),
                });
            }
        };
        let net_denied = match text(bn_catalog::text("config", "policy.env_net")).as_deref() {
            None => false,
            Some("deny") => true,
            Some(value) => {
                return Err(PolicyError {
                    variable: bn_catalog::text("config", "policy.env_net"),
                    value: value.to_owned(),
                    expected: bn_catalog::text("config", "policy.expect_deny"),
                });
            }
        };
        let capture_limit = integer(bn_catalog::text("config", "policy.env_exec_capture_limit"))?;
        let timeout_ms = integer(bn_catalog::text("config", "policy.env_exec_timeout_ms"))?;
        // `deny` denies every path; the capability stays bound, so each
        // operation returns `Error(FS.POLICY_DENIED)` (0.6.md: a denied
        // operation returns Error; deny is not unavailability).
        match fs {
            Some(true) => self.fs = FsPolicy::denied(),
            Some(false) => self.fs.set_read_only(),
            None => {}
        }
        if exec_denied {
            self.deny_exec();
        }
        if env_denied {
            self.deny_env();
        }
        if net_denied {
            self.deny_net();
        }
        if let Some(bytes) = capture_limit {
            self.reduce_exec_capture_limit(usize::try_from(bytes).unwrap_or(usize::MAX));
        }
        if let Some(ms) = timeout_ms {
            self.reduce_exec_timeout(Duration::from_millis(ms));
        }
        Ok(())
    }
}

/// The one policy static of the compiled image (D-P-02). `RwLock`, not
/// `OnceLock`: `bn_rt_policy_filesystem_root` tightens it after
/// `bn_rt_policy_init`.
static POLICY: RwLock<Policy> = RwLock::new(Policy::unrestricted());

fn current() -> RwLockReadGuard<'static, Policy> {
    POLICY.read().unwrap_or_else(PoisonError::into_inner)
}

fn current_mut() -> RwLockWriteGuard<'static, Policy> {
    POLICY.write().unwrap_or_else(PoisonError::into_inner)
}

/// Tests that mutate the process-wide policy hold this guard and start from
/// an unrestricted policy; `Drop` restores it so unrelated tests never observe
/// a restricted static.
#[cfg(test)]
pub(crate) struct PolicyTestGuard {
    // Held, not read: the lock serializes the tests that mutate the policy.
    _lock: std::sync::MutexGuard<'static, ()>,
}

#[cfg(test)]
impl Drop for PolicyTestGuard {
    fn drop(&mut self) {
        *current_mut() = Policy::unrestricted();
    }
}

#[cfg(test)]
pub(crate) fn reset_for_tests() -> PolicyTestGuard {
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let guard = LOCK.lock().unwrap_or_else(PoisonError::into_inner);
    *current_mut() = Policy::unrestricted();
    PolicyTestGuard { _lock: guard }
}

#[must_use]
pub fn allows(capability: u64) -> bool {
    current().allows(capability)
}

/// Makes `policy` the process's effective policy: the interpreter installs
/// the program's policy before it runs, so a library that reaches the
/// runtime (a file by handle) is checked against it, as in a compiled
/// program after [`bn_rt_policy_init`].
pub fn install(policy: &Policy) {
    *current_mut() = policy.clone();
}

/// The effective HOST.Exec policy, read once per call.
pub(crate) fn exec_policy() -> bn_host_exec::Policy {
    current().exec()
}

/// The effective HOST.Env policy, read once per call.
pub(crate) fn env_policy() -> bn_host_env::Policy {
    current().env()
}

#[must_use]
pub fn allows_path(path: &Path, write: bool) -> bool {
    current().fs().allows_path(path, write)
}

/// Runs `f` against the effective filesystem policy.
pub fn with_fs<T>(f: impl FnOnce(&FsPolicy) -> T) -> T {
    f(current().fs())
}

pub fn open_path(path: &Path, mode: OpenMode) -> io::Result<File> {
    current().fs().open(path, mode)
}

/// Installs or narrows the artifact ceiling and applies the environment
/// inputs. A malformed input is reported on stderr, returns `POLICY_INVALID`
/// and applies **nothing**; emitted `Start` then calls
/// [`bn_rt_policy_check`], which stops the process.
#[expect(
    clippy::print_stderr,
    reason = "execution policy init failure is reported on stderr before immediate process exit"
)]
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_policy_init(version: u32, ceiling: u64) -> i32 {
    if version != POLICY_VERSION || ceiling & !POLICY_ALL != 0 {
        let message = bn_catalog::fill(
            "config",
            "policy.config_invalid",
            &[(
                "error",
                &bn_catalog::text("config", "policy.invalid_ceiling"),
            )],
        );
        eprintln!("{message}");
        return POLICY_INVALID;
    }
    let mut guard = current_mut();
    let mut next = guard.clone();
    next.install_ceiling(ceiling);
    if let Err(error) = next.narrow_from_env(|name| std::env::var(name).ok()) {
        // The text `bni` prints for the same input.
        let message = bn_catalog::fill("config", "policy.config_invalid", &[("error", &error)]);
        eprintln!("{message}");
        return POLICY_INVALID;
    }
    *guard = next;
    drop(guard);
    // The slot exists before user code. `allows` still reads the live policy.
    let _ = crate::host_abi::bn_abi_program_context();
    POLICY_OK
}

/// Called by emitted `Start` right after `bn_rt_policy_init`: a non-`POLICY_OK`
/// status ends the process with exit status 2 before any user code runs
/// (D-P-04: malformed policy is fail-closed on both backends).
#[unsafe(no_mangle)]
#[expect(
    clippy::exit,
    reason = "an invalid execution policy ends the compiled program before Start"
)]
pub extern "C" fn bn_rt_policy_check(status: i32) {
    if status != POLICY_OK {
        std::process::exit(2);
    }
}

#[expect(
    clippy::print_stderr,
    reason = "execution policy init failure is reported on stderr before immediate process exit"
)]
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_policy_filesystem_sandboxed() -> i32 {
    let mut guard = current_mut();
    let mut next = guard.clone();
    *next.fs_mut() = FsPolicy::denied();
    if let Err(error) = next.narrow_from_env(|name| std::env::var(name).ok()) {
        eprintln!(
            "{}",
            bn_catalog::fill("config", "policy.config_invalid", &[("error", &error)])
        );
        return POLICY_INVALID;
    }
    *guard = next;
    POLICY_OK
}

#[expect(
    clippy::print_stderr,
    reason = "execution policy init failure is reported on stderr before immediate process exit"
)]
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_policy_filesystem_root(write: i32, path: *const c_char) -> i32 {
    let Some(path) = path_text(path) else {
        return POLICY_INVALID;
    };
    let Ok(root) = RootedDir::new(Path::new(&path)) else {
        return POLICY_INVALID;
    };
    let mut guard = current_mut();
    let mut next = guard.clone();
    next.fs_mut().add_root(write != 0, root);
    if let Err(error) = next.narrow_from_env(|name| std::env::var(name).ok()) {
        eprintln!(
            "{}",
            bn_catalog::fill("config", "policy.config_invalid", &[("error", &error)])
        );
        return POLICY_INVALID;
    }
    *guard = next;
    POLICY_OK
}

fn path_text(path: *const c_char) -> Option<String> {
    // The compiler driver passes an operating-system path, not a STRING.
    if path.is_null() {
        None
    } else {
        // SAFETY: the pointer is non-null and NUL-terminated for this read.
        unsafe { CStr::from_ptr(path).to_str().ok().map(str::to_owned) }
    }
}

/// Narrows the effective policy below the artifact ceiling, as a host that
/// denies more would (tests only: no compiled program narrows it, and the
/// unused `bn_rt_policy_restrict` export was removed).
#[cfg(test)]
pub(crate) fn restrict_for_tests(mask: u64) {
    current_mut().restrict(mask);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn policy_masks_are_versioned_and_bounded() {
        assert_eq!(POLICY_VERSION, 1);
        assert_ne!(POLICY_ALL & POLICY_CONSOLE, 0);
        assert_eq!(bn_rt_policy_init(POLICY_VERSION, 1 << 63), POLICY_INVALID);
    }

    #[test]
    fn policy_intersection_cannot_widen_an_existing_restriction() {
        let mut policy = Policy::unrestricted();
        policy.restrict(POLICY_CONSOLE);
        policy.install_ceiling(POLICY_ALL);
        assert_eq!(policy.ceiling, POLICY_ALL);
        assert_eq!(policy.effective, POLICY_CONSOLE);
        policy.restrict(POLICY_ALL);
        assert_eq!(policy.effective, POLICY_CONSOLE);
        policy.install_ceiling(POLICY_NET);
        assert_eq!(policy.effective, 0);
        assert!(!policy.allows(POLICY_CONSOLE));
    }

    #[test]
    fn exec_ceilings_only_tighten() {
        let mut policy = Policy::unrestricted();
        policy.reduce_exec_timeout(Duration::from_secs(90));
        policy.reduce_exec_capture_limit(EXEC_CAPTURE_DEFAULT * 2);
        assert_eq!(policy.exec().timeout, EXEC_TIMEOUT_DEFAULT);
        assert_eq!(policy.exec().capture_limit, EXEC_CAPTURE_DEFAULT);
        policy.reduce_exec_timeout(Duration::from_millis(5));
        policy.reduce_exec_capture_limit(7);
        policy.reduce_exec_timeout(Duration::from_secs(1));
        assert_eq!(policy.exec().timeout, Duration::from_millis(5));
        assert_eq!(policy.exec().capture_limit, 7);
        assert!(policy.exec().allowed);
        policy.deny_exec();
        assert!(!policy.exec().allowed);
    }

    fn env<'a>(pairs: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<String> + 'a {
        move |name| {
            pairs
                .iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| (*value).to_owned())
        }
    }

    #[test]
    fn narrow_from_env_covers_every_input_and_applies_nothing_on_error() {
        let mut policy = Policy::unrestricted();
        policy.narrow_from_env(env(&[])).expect("absent inputs");
        policy
            .narrow_from_env(env(&[
                ("BN_FS_POLICY", ""),
                ("BN_EXEC_POLICY", ""),
                ("BN_EXEC_CAPTURE_LIMIT", ""),
                ("BN_EXEC_TIMEOUT_MS", ""),
            ]))
            .expect("empty inputs");
        assert!(policy.allows(POLICY_ALL));
        assert_eq!(policy.exec().capture_limit, EXEC_CAPTURE_DEFAULT);

        let cases: [(&str, &str, &str); 5] = [
            ("BN_FS_POLICY", "bogus", "deny or read-only"),
            ("BN_EXEC_POLICY", "allow", "deny"),
            ("BN_NET_POLICY", "allow", "deny"),
            ("BN_EXEC_CAPTURE_LIMIT", "abc", "a non-negative integer"),
            ("BN_EXEC_TIMEOUT_MS", "-1", "a non-negative integer"),
        ];
        for (variable, value, expected) in cases {
            let mut policy = Policy::unrestricted();
            let error = policy
                .narrow_from_env(env(&[
                    (variable, value),
                    ("BN_EXEC_POLICY", "deny"),
                    ("BN_EXEC_CAPTURE_LIMIT", "10"),
                ]))
                .unwrap_err();
            assert_eq!(
                error,
                PolicyError {
                    variable,
                    value: value.to_owned(),
                    expected
                }
            );
            assert_eq!(
                error.to_string(),
                format!("invalid {variable} '{value}' (expected {expected})")
            );
            // Nothing applied: the valid inputs in the same call did not land.
            assert!(policy.allows(POLICY_EXEC));
            assert_eq!(policy.exec().capture_limit, EXEC_CAPTURE_DEFAULT);
        }

        let mut policy = Policy::unrestricted();
        policy
            .narrow_from_env(env(&[
                ("BN_FS_POLICY", "read-only"),
                ("BN_EXEC_POLICY", "deny"),
                ("BN_NET_POLICY", "deny"),
                ("BN_EXEC_CAPTURE_LIMIT", "1024"),
                ("BN_EXEC_TIMEOUT_MS", "200"),
            ]))
            .expect("valid inputs");
        assert!(!policy.allows(POLICY_EXEC));
        assert!(!policy.allows(POLICY_NET));
        assert!(policy.allows(POLICY_FILESYSTEM));
        assert!(!policy.fs().allows_path(Path::new("/tmp"), true));
        assert!(policy.fs().allows_path(Path::new("/tmp"), false));
        assert_eq!(policy.exec().capture_limit, 1024);
        assert_eq!(policy.exec().timeout, Duration::from_millis(200));
        // A second narrowing cannot widen.
        policy
            .narrow_from_env(env(&[
                ("BN_EXEC_CAPTURE_LIMIT", "4096"),
                ("BN_EXEC_TIMEOUT_MS", "9000"),
            ]))
            .expect("valid inputs");
        assert_eq!(policy.exec().capture_limit, 1024);
        assert_eq!(policy.exec().timeout, Duration::from_millis(200));

        let mut policy = Policy::unrestricted();
        policy
            .narrow_from_env(env(&[("BN_FS_POLICY", "deny")]))
            .expect("deny");
        assert!(
            policy.allows(POLICY_FILESYSTEM),
            "deny keeps the capability"
        );
        assert!(!policy.fs().allows_capability());
        assert!(!policy.fs().allows_path(Path::new("/"), false));
    }

    #[test]
    fn filesystem_scope_semantics() {
        assert!(FsPolicy::unrestricted().allows_capability());
        assert!(!FsPolicy::denied().allows_capability());
        let mut read_only = FsPolicy::unrestricted();
        read_only.set_read_only();
        assert!(read_only.allows_capability());
        assert!(read_only.allows_path(Path::new("/"), false));
        assert!(!read_only.allows_path(Path::new("/"), true));
        assert_eq!(
            read_only
                .open(Path::new("/nonexistent/x"), OpenMode::Write)
                .unwrap_err()
                .kind(),
            io::ErrorKind::PermissionDenied
        );
        assert_eq!(
            FsPolicy::denied()
                .open(Path::new("/nonexistent/x"), OpenMode::Read)
                .unwrap_err()
                .to_string(),
            fs_outside_policy()
        );
    }

    /// Concurrent root installs update the policy under one lock: none is lost.
    #[test]
    fn concurrent_filesystem_root_installs_lose_no_update() {
        const ROOT_COUNT: usize = 8;
        let guard = reset_for_tests();
        let base = std::env::temp_dir().join(format!("bn-policy-roots-{}", std::process::id()));
        let roots: Vec<_> = (0..ROOT_COUNT)
            .map(|index| base.join(format!("r{index}")))
            .collect();
        for root in &roots {
            std::fs::create_dir_all(root).expect("create root");
        }
        assert_eq!(bn_rt_policy_filesystem_sandboxed(), POLICY_OK);
        std::thread::scope(|scope| {
            for root in &roots {
                scope.spawn(move || {
                    let text =
                        std::ffi::CString::new(root.to_str().expect("utf8 path")).expect("no NUL");
                    assert_eq!(bn_rt_policy_filesystem_root(0, text.as_ptr()), POLICY_OK);
                });
            }
        });
        for root in &roots {
            assert!(allows_path(&root.join("f"), false), "{}", root.display());
        }
        // The installed roots hold their directories open (on Windows a held
        // directory cannot be removed): restore the policy first.
        drop(guard);
        std::fs::remove_dir_all(&base).expect("remove roots");
    }
}

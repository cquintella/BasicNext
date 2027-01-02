//! Execution policy for HOST calls: one value type,
//! [`Policy`], shared by the interpreter (`HostEnv` owns one) and the compiled
//! image (one `RwLock` static installed by `bn_rt_policy_init`); one
//! startup configuration loader, [`Policy::narrow_from_startup`]; the filesystem decision
//! ([`FsPolicy`]) and the HOST.Exec ceilings live here and nowhere else. The
//! C ABI at the bottom is what LLVM-emitted `Start` calls before user code.
#![allow(unsafe_code)] // C ABI exports are the native policy boundary.

use std::{
    ffi::{CStr, c_char},
    fs::{File, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
    sync::{
        PoisonError, RwLock, RwLockReadGuard, RwLockWriteGuard,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

use super::secure_fs::{
    Anchor, EntryKind, OpenMode, RootedDir, anchor_unrooted, denied, is_policy_refusal,
    keep_shared_group, take_lock_of,
};
use bn_core_config::LibraryDirectories;
pub use bn_core_fs::FsEntryPolicy;

use bn_capability::CapabilitySet;
pub(crate) use bn_capability::{
    POLICY_CLOCK, POLICY_ENV, POLICY_EXEC, POLICY_RANDOM, POLICY_VERSION,
};
pub use bn_capability::{
    POLICY_CONSOLE, POLICY_DISPATCH, POLICY_FILESYSTEM, POLICY_KEYBOARD, POLICY_NET,
};
use bn_core_config::{
    ConfigDocument, ConfigErrorKind, ENV_MODE, EXEC_CAPTURE, EXEC_MODE, EXEC_TIMEOUT,
    FILESYSTEM_MODE, FilesystemMode, HostConfig, NET_MODE, RegistryWrite,
};

#[cfg(test)]
pub(crate) const POLICY_ALL: u64 = CapabilitySet::ALL.bits();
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
                    OpenMode::Read => options.read(true),
                    OpenMode::Write => options.write(true).create(true).truncate(true),
                    OpenMode::Append => options.append(true).create(true),
                };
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
    pub(crate) fn anchor(&self, path: &Path, write: bool) -> io::Result<Anchor> {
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

/// The execution policy in force for one process: capability bits (tighten-only
/// under an artifact ceiling), HOST.Exec ceilings, and the filesystem scope.
#[derive(Clone, Debug)]
pub struct Policy {
    ceiling: CapabilitySet,
    effective: CapabilitySet,
    exec_timeout: Duration,
    exec_capture_limit: usize,
    fs: FsPolicy,
    startup_filesystem_denied: bool,
    startup_keyboard_denied: bool,
    config_path: Option<PathBuf>,
    registry_write_enabled: bool,
    libraries: LibraryDirectories,
    /// Under `--sandbox`, the directory whose programs `HOST.Exec` may start.
    exec_folder: Option<PathBuf>,
    /// `--ffi-path` directories, searched before the configured ones.
    ffi_option_paths: Vec<PathBuf>,
    /// Of an interpreted program with a file: the directory of that file.
    program_directory: Option<PathBuf>,
}

impl Policy {
    /// Everything allowed, compiled ceilings in force, filesystem unrestricted.
    #[must_use]
    pub const fn unrestricted() -> Self {
        Self {
            ceiling: CapabilitySet::ALL,
            effective: CapabilitySet::ALL,
            exec_timeout: EXEC_TIMEOUT_DEFAULT,
            exec_capture_limit: EXEC_CAPTURE_DEFAULT,
            fs: FsPolicy::unrestricted(),
            startup_filesystem_denied: false,
            startup_keyboard_denied: false,
            config_path: None,
            registry_write_enabled: false,
            libraries: LibraryDirectories::none(),
            exec_folder: None,
            ffi_option_paths: Vec::new(),
            program_directory: None,
        }
    }

    #[must_use]
    pub const fn allows(&self, capability: u64) -> bool {
        self.effective.contains_mask(capability)
    }

    /// Returns whether both the `HOST.FileSystem` capability bit and the
    /// filesystem policy allow filesystem access (`mode != "deny"`).
    #[must_use]
    pub fn allows_filesystem(&self) -> bool {
        self.allows(POLICY_FILESYSTEM) && self.fs.allows_capability()
    }

    /// The HOST.Exec policy for one call.
    #[must_use]
    pub fn exec(&self) -> bn_host_exec::Policy {
        bn_host_exec::Policy {
            folder: self.exec_folder.clone(),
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
    pub const fn install_ceiling(&mut self, ceiling: CapabilitySet) {
        self.ceiling = self.ceiling.intersect_mask(ceiling.bits());
        self.effective = self.effective.intersect_mask(self.ceiling.bits());
    }

    /// Restricts the effective capabilities; bits outside the ceiling are ignored.
    pub(crate) const fn restrict(&mut self, mask: u64) {
        self.effective = self.effective.intersect_mask(mask);
    }

    pub const fn deny_console(&mut self) {
        self.restrict(!POLICY_CONSOLE);
    }

    pub const fn deny_keyboard(&mut self) {
        self.restrict(!POLICY_KEYBOARD);
        self.startup_keyboard_denied = false;
    }

    /// Whether the host provides `HOST.Keyboard` at all. A startup configuration
    /// (`host.keyboard.mode = "deny"`) still enters `Start` so each operation
    /// returns `Error` (`POLICY_DENIED`); a host that omits the capability
    /// (`HostEnv::without_keyboard` / `HostEnv::sandbox`) refuses it before `Start`.
    #[must_use]
    pub const fn provides_keyboard(&self) -> bool {
        self.allows(POLICY_KEYBOARD) || self.startup_keyboard_denied
    }

    pub const fn deny_exec(&mut self) {
        self.restrict(!POLICY_EXEC);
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

    /// `--sandbox`: the program reaches the files and starts the programs of
    /// its own directory, and reaches the files of the roots in `fs`.
    pub fn sandbox(&mut self, fs: FsPolicy) {
        let read_only = self.fs.read_only || fs.read_only;
        self.fs = FsPolicy { read_only, ..fs };
        let folder = self.program_directory();
        self.exec_folder = folder.and_then(|folder| folder.canonicalize().ok());
        let Some(Ok(folder)) = self.program_directory().map(RootedDir::new) else {
            return self.deny_exec();
        };
        if !self.startup_filesystem_denied {
            self.fs.add_root(false, folder.clone());
            self.fs.add_root(true, folder);
        }
    }

    /// Validated native library roots configured by `host.libraries.native_roots`.
    #[must_use]
    pub fn native_roots(&self) -> &[PathBuf] {
        self.libraries.native_roots()
    }

    /// Sets the `--ffi-path` directories, in order. A relative one is taken
    /// from the current directory now, so a later change does not move it.
    pub fn set_ffi_option_paths(&mut self, paths: &[PathBuf]) {
        self.ffi_option_paths = paths
            .iter()
            .map(|path| std::path::absolute(path).unwrap_or_else(|_| path.clone()))
            .collect();
    }

    /// The `index`-th directory in which a library that loads C shared objects
    /// by name searches: the `--ffi-path` options, then
    /// `host.libraries.ffi_paths`.
    #[must_use]
    pub fn ffi_path(&self, index: usize) -> Option<&Path> {
        self.ffi_option_paths
            .iter()
            .chain(self.libraries.ffi_paths())
            .nth(index)
            .map(PathBuf::as_path)
    }

    /// Names the entry `.bn` file of an interpreted program. One that does not
    /// exist (source given on the command line) leaves the program without a
    /// directory.
    pub fn set_program_file(&mut self, file: Option<&Path>) {
        self.program_directory = file.and_then(crate::host_abi::program_directory);
    }

    /// The directory of the interpreted program, if it has a file.
    #[must_use]
    pub fn program_directory(&self) -> Option<&Path> {
        self.program_directory.as_deref()
    }

    /// Reads validated startup settings and narrows the policy in one step.
    ///
    /// # Errors
    ///
    /// An invalid setting leaves the existing policy unchanged.
    pub fn narrow_from_startup(&mut self) -> Result<(), ConfigError> {
        let (config, path, libraries) = load_startup()?;
        self.apply_config(&config);
        self.config_path = path;
        self.registry_write_enabled = config.registry_write == RegistryWrite::Enabled;
        self.libraries = libraries;
        Ok(())
    }

    /// Read a committed string from the selected HOST runtime configuration.
    ///
    /// # Errors
    /// Returns an error for an empty key, a missing key or an unreadable registry.
    pub fn registry_get(&self, key: &str) -> Result<String, RegistryError> {
        read_registry(self.config_path.as_deref(), key)
    }

    /// Commit a string to the explicitly selected HOST registry.
    ///
    /// # Errors
    /// Returns an error for an empty key, refused write or failed update.
    pub fn registry_set(&self, key: &str, value: &str) -> Result<(), RegistryError> {
        if key.is_empty() {
            return Err(RegistryError::InvalidKey);
        }
        let path = self
            .config_path
            .as_deref()
            .filter(|_| self.registry_write_enabled && self.allows(POLICY_FILESYSTEM))
            .ok_or(RegistryError::PolicyDenied)?;
        commit_registry(&self.fs, path, key, value)
    }

    fn apply_config(&mut self, config: &HostConfig) {
        match config.filesystem {
            FilesystemMode::Allow => {}
            FilesystemMode::ReadOnly => self.fs.set_read_only(),
            FilesystemMode::Deny => {
                self.fs = FsPolicy::denied();
                self.startup_filesystem_denied = true;
            }
        }
        if config.exec.is_denied() {
            self.deny_exec();
        }
        if config.env.is_denied() {
            self.deny_env();
        }
        if config.net.is_denied() {
            self.restrict(!POLICY_NET);
        }
        if config.keyboard.is_denied() {
            if self.allows(POLICY_KEYBOARD) {
                self.startup_keyboard_denied = true;
            }
            self.restrict(!POLICY_KEYBOARD);
        }
        if let Some(bytes) = config.exec_capture_bytes {
            self.reduce_exec_capture_limit(usize::try_from(bytes).unwrap_or(usize::MAX));
        }
        if let Some(milliseconds) = config.exec_timeout_ms {
            self.reduce_exec_timeout(Duration::from_millis(milliseconds));
        }
    }
}

/// The one policy static of the compiled image (D-P-02). `RwLock`, not
/// `OnceLock`: `bn_rt_policy_filesystem_root` tightens it after
/// `bn_rt_policy_init`.
static POLICY: RwLock<Policy> = RwLock::new(Policy::unrestricted());

pub(crate) fn current() -> RwLockReadGuard<'static, Policy> {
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

/// A copy of the live policy.
#[must_use]
pub fn live() -> Policy {
    current().clone()
}

/// Runs `f` against the effective filesystem policy.
pub fn with_fs<T>(f: impl FnOnce(&FsPolicy) -> T) -> T {
    f(current().fs())
}

/// Returns whether the live policy allows `HOST.FileSystem` (`mode != "deny"`).
#[must_use]
pub fn allows_filesystem() -> bool {
    current().allows_filesystem()
}

pub fn open_path(path: &Path, mode: OpenMode) -> io::Result<File> {
    current().fs().open(path, mode)
}

/// Installs or narrows the artifact ceiling and applies startup configuration.
/// A malformed input is reported on stderr, returns `POLICY_INVALID`, and
/// leaves the policy unchanged. Emitted `Start` then calls
/// [`bn_rt_policy_check`], which stops the process.
pub(crate) fn install_artifact_policy(version: u32, ceiling: u64) -> i32 {
    let Some(ceiling) = CapabilitySet::from_bits(ceiling).filter(|_| version == POLICY_VERSION)
    else {
        let message = bn_catalog::fill(
            "config",
            "policy.config_invalid",
            &[(
                "error",
                &bn_catalog::text("config", "policy.invalid_ceiling"),
            )],
        );
        crate::trap_abi::write_report(&message);
        return POLICY_INVALID;
    };
    let mut guard = current_mut();
    let mut next = guard.clone();
    next.install_ceiling(ceiling);
    if let Err(error) = next.narrow_from_startup() {
        // The text `bni` prints for the same input.
        let message = bn_catalog::fill("config", "policy.config_invalid", &[("error", &error)]);
        crate::trap_abi::write_report(&message);
        return POLICY_INVALID;
    }
    *guard = next;
    drop(guard);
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
    crate::ffi_boundary_abi::guarded_or_end(|| {
        if status != POLICY_OK {
            std::process::exit(2);
        }
    });
}

#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_policy_filesystem_sandboxed() -> i32 {
    crate::ffi_boundary_abi::guarded(POLICY_INVALID, || {
        let mut policy = current_mut();
        policy.program_directory = crate::host_abi::executable_directory();
        policy.sandbox(FsPolicy::denied());
        POLICY_OK
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_policy_filesystem_root(write: i32, path: *const c_char) -> i32 {
    crate::ffi_boundary_abi::guarded(POLICY_INVALID, || {
        let Some(path) = path_text(path) else {
            return POLICY_INVALID;
        };
        let Ok(root) = RootedDir::new(Path::new(&path)) else {
            return POLICY_INVALID;
        };
        let mut guard = current_mut();
        if !guard.startup_filesystem_denied {
            guard.fs_mut().add_root(write != 0, root);
        }
        POLICY_OK
    })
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
/// denies more would (no compiled program does).
#[cfg(test)]
pub(crate) fn restrict_for_tests(mask: u64) {
    current_mut().restrict(mask);
}

#[cfg(test)]
#[path = "policy_tests.rs"]
mod tests;

pub use bn_core_config::ConfigError;

/// Errors returned by a registry operation.
#[derive(Clone, Copy, Debug)]
pub enum RegistryError {
    InvalidKey,
    NotFound,
    Io,
    PolicyDenied,
}

impl RegistryError {
    #[must_use]
    pub const fn code(self) -> i32 {
        use bn_types::error_codes::config;
        match self {
            Self::InvalidKey => config::INVALID_KEY,
            Self::NotFound => config::NOT_FOUND,
            Self::Io => config::IO_ERROR,
            Self::PolicyDenied => config::POLICY_DENIED,
        }
    }

    #[must_use]
    pub fn message(self) -> &'static str {
        let key = match self {
            Self::InvalidKey => "registry.invalid_key",
            Self::NotFound => "registry.not_found",
            Self::Io => "registry.io_error",
            Self::PolicyDenied => "registry.policy_denied",
        };
        bn_catalog::text("config", key)
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_config_get(key: *const c_char, out: Option<&mut *mut c_char>) -> i32 {
    crate::ffi_boundary_abi::guarded_or_report(
        RegistryError::Io.code(),
        std::panic::AssertUnwindSafe(|| {
            const OPERATION: &str = bn_types::HOST_CONFIG_GET;
            let Some(out) = out else {
                return RegistryError::Io.code();
            };
            *out = std::ptr::null_mut();
            let path = current().config_path.clone();
            let result = crate::string::slice_from_raw(key)
                .and_then(|bytes| str::from_utf8(bytes).ok())
                .ok_or(RegistryError::InvalidKey)
                .and_then(|key| read_registry(path.as_deref(), key));
            let error = match result {
                Ok(value) => {
                    *out = crate::string::c_string_from_bytes(value.as_bytes());
                    if !out.is_null() {
                        return 0;
                    }
                    RegistryError::Io
                }
                Err(error) => error,
            };
            crate::set_error_report(error.code(), OPERATION, error.message(), "");
            error.code()
        }),
    )
}

#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_config_set(key: *const c_char, value: *const c_char) -> i32 {
    crate::ffi_boundary_abi::guarded_or_report(RegistryError::Io.code(), || {
        let policy = current().clone();
        let result = (|| {
            let key = crate::string::slice_from_raw(key)
                .and_then(|bytes| str::from_utf8(bytes).ok())
                .ok_or(RegistryError::InvalidKey)?;
            let value = crate::string::slice_from_raw(value)
                .and_then(|bytes| str::from_utf8(bytes).ok())
                .ok_or(RegistryError::Io)?;
            policy.registry_set(key, value)
        })();
        match result {
            Ok(()) => 0,
            Err(error) => {
                crate::set_error_report(
                    error.code(),
                    bn_types::HOST_CONFIG_SET,
                    error.message(),
                    "",
                );
                error.code()
            }
        }
    })
}

// HOST configuration adapter: the environment selects the file and names
// the legacy inputs; the file is opened, locked and replaced under the
// filesystem policy; the document itself is `bn_core_config`'s.

const REGISTRY_LOCK_SUFFIX: &str = ".bn-registry.lock";

/// Policy inputs replaced by the configuration file, and their settings.
const LEGACY_POLICIES: [(&str, &str); 6] = [
    ("BN_FS_POLICY", FILESYSTEM_MODE),
    ("BN_EXEC_POLICY", EXEC_MODE),
    ("BN_EXEC_CAPTURE_LIMIT", EXEC_CAPTURE),
    ("BN_EXEC_TIMEOUT_MS", EXEC_TIMEOUT),
    ("BN_ENV_POLICY", ENV_MODE),
    ("BN_NET_POLICY", NET_MODE),
];

/// Loads and validates the startup configuration (`bn_core_config::selected_file`):
/// the settings, and the absolute path of the file when one is selected.
///
/// # Errors
///
/// A nonempty legacy input, or a selected file that is not bounded, regular
/// UTF-8 TOML with valid settings.
pub(crate) fn load_startup()
-> Result<(HostConfig, Option<PathBuf>, LibraryDirectories), ConfigError> {
    let selected = bn_core_config::selected_file();
    let invalid = |kind| ConfigError::new(selected.clone().unwrap_or_default(), kind);
    for (input, replacement) in LEGACY_POLICIES {
        if std::env::var_os(input).is_some_and(|value| !value.is_empty()) {
            return Err(invalid(ConfigErrorKind::Legacy(input, replacement)));
        }
    }
    let Some(path) = selected.as_deref() else {
        return Ok((HostConfig::default(), None, LibraryDirectories::default()));
    };
    // The config belongs to the host. User code cannot read it through this
    // path, and its HOST.FileSystem policy takes effect after startup.
    let file = FsPolicy::unrestricted()
        .open_regular(path)
        .map_err(|_| invalid(ConfigErrorKind::Read))?;
    let config = ConfigDocument::read(file)
        .and_then(|document| document.settings())
        .map_err(invalid)?;
    let path = std::path::absolute(path).map_err(|_| invalid(ConfigErrorKind::Read))?;
    let base_dir = path.parent().unwrap_or_else(|| Path::new("."));
    let libraries = LibraryDirectories::resolve(base_dir, &config).map_err(invalid)?;
    Ok((config, Some(path), libraries))
}

fn read_registry(path: Option<&Path>, key: &str) -> Result<String, RegistryError> {
    if key.is_empty() {
        return Err(RegistryError::InvalidKey);
    }
    let path = path.ok_or(RegistryError::NotFound)?;
    let file = FsPolicy::unrestricted()
        .open_regular(path)
        .map_err(|_| RegistryError::Io)?;
    ConfigDocument::read(file)
        .and_then(|document| document.registry_value(key))
        .map_err(|_| RegistryError::Io)?
        .ok_or(RegistryError::NotFound)
}

/// Commits `key = value` to the resolved target of `path` under an exclusive
/// lock, after re-reading the document and its write permission.
fn commit_registry(
    filesystem: &FsPolicy,
    path: &Path,
    key: &str,
    value: &str,
) -> Result<(), RegistryError> {
    let write_error = |error: io::Error| {
        if is_policy_refusal(&error) {
            RegistryError::PolicyDenied
        } else {
            RegistryError::Io
        }
    };
    if !bn_core_config::registry_entry_fits(key, value) {
        return Err(RegistryError::Io);
    }
    let resolved = std::fs::canonicalize(path).map_err(write_error)?;
    let target = filesystem.anchor(&resolved, true).map_err(write_error)?;
    let mut lock_name = resolved
        .file_name()
        .ok_or(RegistryError::Io)?
        .to_os_string();
    lock_name.push(REGISTRY_LOCK_SUFFIX);
    let lock_entry = target.sibling(&lock_name).map_err(write_error)?;
    let selected = target.open_read().and_then(|file| file.metadata());
    let selected = selected.map_err(write_error)?;
    // Keep this name and lock stable across replacements of the config inode.
    let _lock = take_lock_of(&lock_entry, &selected).map_err(write_error)?;

    let input = target.open_read().map_err(write_error)?;
    let metadata = input.metadata().map_err(write_error)?;
    if !metadata.is_file() {
        return Err(RegistryError::Io);
    }
    let document = ConfigDocument::read(input).map_err(|_| RegistryError::Io)?;
    let settings = document.settings().map_err(|_| RegistryError::Io)?;
    if settings.registry_write != RegistryWrite::Enabled {
        return Err(RegistryError::PolicyDenied);
    }
    let updated = document
        .with_registry_value(key, value)
        .map_err(|_| RegistryError::Io)?;
    replace_document(&target, updated.as_bytes(), &metadata).map_err(write_error)
}

fn replace_document(target: &Anchor, bytes: &[u8], replaced: &std::fs::Metadata) -> io::Result<()> {
    // Distinct temporary names for concurrent commits within this process.
    static TRANSACTIONS: AtomicU64 = AtomicU64::new(0);
    let transaction = TRANSACTIONS.fetch_add(1, Ordering::Relaxed);
    let name = format!(".bn-registry-{}-{transaction}.tmp", std::process::id());
    let temporary = target.sibling(std::ffi::OsStr::new(&name))?;
    let mut output = temporary.create_private_file()?;
    let result = (|| {
        output.write_all(bytes)?;
        keep_shared_group(&output, replaced)?;
        output.set_permissions(replaced.permissions())?;
        output.sync_all()
    })();
    drop(output);
    let result = result.and_then(|()| temporary.rename_to(target));
    if result.is_err() {
        temporary.remove_temporary_file();
    }
    result
}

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
    io,
    path::{Path, PathBuf},
    sync::{PoisonError, RwLock, RwLockReadGuard, RwLockWriteGuard},
    time::Duration,
};

use super::secure_fs::{Anchor, EntryKind, OpenMode, RootedDir, anchor_unrooted, denied};
pub use bn_core_fs::FsEntryPolicy;

use bn_capability::CapabilitySet;
pub(crate) use bn_capability::{
    POLICY_CLOCK, POLICY_ENV, POLICY_EXEC, POLICY_RANDOM, POLICY_VERSION,
};
pub use bn_capability::{POLICY_CONSOLE, POLICY_DISPATCH, POLICY_FILESYSTEM, POLICY_NET};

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
    config_path: Option<PathBuf>,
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
            config_path: None,
        }
    }

    #[must_use]
    pub const fn allows(&self, capability: u64) -> bool {
        self.effective.contains_mask(capability)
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
    pub(crate) const fn install_ceiling(&mut self, ceiling: CapabilitySet) {
        self.ceiling = self.ceiling.intersect_mask(ceiling.bits());
        self.effective = self.effective.intersect_mask(self.ceiling.bits());
    }

    /// Restricts the effective capabilities; bits outside the ceiling are ignored.
    pub(crate) const fn restrict(&mut self, mask: u64) {
        self.effective = self.effective.intersect_mask(mask);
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

    /// Reads validated startup settings and narrows the policy in one step.
    ///
    /// # Errors
    ///
    /// An invalid setting leaves the existing policy unchanged.
    pub fn narrow_from_startup(&mut self) -> Result<(), ConfigError> {
        let (config, path) = startup::load_startup()?;
        self.apply_config(&config);
        self.config_path = path;
        Ok(())
    }

    /// Read a committed string from the selected HOST runtime configuration.
    ///
    /// # Errors
    /// Returns an error for an empty key, a missing key or an unreadable registry.
    pub fn registry_get(&self, key: &str) -> Result<String, RegistryReadError> {
        startup::get(self.config_path.as_deref(), key)
    }

    fn apply_config(&mut self, config: &startup::HostConfig) {
        use startup::FilesystemMode;
        match config.filesystem {
            FilesystemMode::Allow => {}
            FilesystemMode::ReadOnly => self.fs.set_read_only(),
            FilesystemMode::Deny => {
                self.fs = FsPolicy::denied();
                self.startup_filesystem_denied = true;
            }
        }
        if config.exec_denied {
            self.deny_exec();
        }
        if config.env_denied {
            self.deny_env();
        }
        if config.net_denied {
            self.restrict(!POLICY_NET);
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

/// Installs or narrows the artifact ceiling and applies startup configuration.
/// A malformed input is reported on stderr, returns `POLICY_INVALID`, and
/// leaves the policy unchanged. Emitted `Start` then calls
/// [`bn_rt_policy_check`], which stops the process.
#[expect(
    clippy::print_stderr,
    reason = "execution policy init failure is reported on stderr before immediate process exit"
)]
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
        eprintln!("{message}");
        return POLICY_INVALID;
    };
    let mut guard = current_mut();
    let mut next = guard.clone();
    next.install_ceiling(ceiling);
    if let Err(error) = next.narrow_from_startup() {
        // The text `bni` prints for the same input.
        let message = bn_catalog::fill("config", "policy.config_invalid", &[("error", &error)]);
        eprintln!("{message}");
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
    if status != POLICY_OK {
        std::process::exit(2);
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_policy_filesystem_sandboxed() -> i32 {
    let mut guard = current_mut();
    guard.fs = FsPolicy {
        read_only: guard.fs.read_only,
        ..FsPolicy::denied()
    };
    POLICY_OK
}

#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_policy_filesystem_root(write: i32, path: *const c_char) -> i32 {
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
#[path = "policy_tests.rs"]
mod tests;

pub use startup::ConfigError;

/// Errors returned by a registry read.
#[derive(Clone, Copy, Debug)]
pub enum RegistryReadError {
    InvalidKey,
    NotFound,
    Io,
}

impl RegistryReadError {
    #[must_use]
    pub const fn code(self) -> i32 {
        use bn_types::error_codes::config;
        match self {
            Self::InvalidKey => config::INVALID_KEY,
            Self::NotFound => config::NOT_FOUND,
            Self::Io => config::IO_ERROR,
        }
    }

    #[must_use]
    pub fn message(self) -> &'static str {
        let key = match self {
            Self::InvalidKey => "registry.invalid_key",
            Self::NotFound => "registry.not_found",
            Self::Io => "registry.io_error",
        };
        bn_catalog::text("config", key)
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_config_get(key: *const c_char, out: Option<&mut *mut c_char>) -> i32 {
    const OPERATION: &str = bn_types::HOST_CONFIG_GET;
    let Some(out) = out else {
        return RegistryReadError::Io.code();
    };
    *out = std::ptr::null_mut();
    let path = current().config_path.clone();
    let result = crate::string::slice_from_raw(key)
        .and_then(|bytes| str::from_utf8(bytes).ok())
        .ok_or(RegistryReadError::InvalidKey)
        .and_then(|key| startup::get(path.as_deref(), key));
    let error = match result {
        Ok(value) => {
            *out = crate::string::c_string_from_bytes(value.as_bytes());
            if !out.is_null() {
                return 0;
            }
            RegistryReadError::Io
        }
        Err(error) => error,
    };
    crate::set_error_report(error.code(), OPERATION, error.message(), "");
    error.code()
}

mod startup {
    //! Startup configuration discovery shared by the interpreter and native runtime.

    use std::{
        env, fs,
        io::{self, Read},
        path::{Path, PathBuf},
    };

    use super::{FsPolicy, RegistryReadError};
    use toml_edit::TableLike;

    const CONFIG_SELECTOR: &str = "BN_HOST_CONFIG";
    const DEFAULT_CONFIG_PATH: &str = "bnconfig.toml";
    const MAX_CONFIG_BYTES: u64 = 1024 * 1024;

    const FILESYSTEM_MODE: &str = "host.filesystem.mode";
    const EXEC_MODE: &str = "host.exec.mode";
    const EXEC_CAPTURE: &str = "host.exec.capture_limit_bytes";
    const EXEC_TIMEOUT: &str = "host.exec.timeout_ms";
    const ENV_MODE: &str = "host.env.mode";
    const NET_MODE: &str = "host.net.mode";

    const LEGACY_POLICIES: [(&str, &str); 6] = [
        ("BN_FS_POLICY", FILESYSTEM_MODE),
        ("BN_EXEC_POLICY", EXEC_MODE),
        ("BN_EXEC_CAPTURE_LIMIT", EXEC_CAPTURE),
        ("BN_EXEC_TIMEOUT_MS", EXEC_TIMEOUT),
        ("BN_ENV_POLICY", ENV_MODE),
        ("BN_NET_POLICY", NET_MODE),
    ];

    #[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
    pub(super) enum FilesystemMode {
        #[default]
        Allow,
        ReadOnly,
        Deny,
    }

    #[derive(Default)]
    pub(super) struct HostConfig {
        pub(super) filesystem: FilesystemMode,
        pub(super) exec_denied: bool,
        pub(super) env_denied: bool,
        pub(super) net_denied: bool,
        pub(super) exec_capture_bytes: Option<u64>,
        pub(super) exec_timeout_ms: Option<u64>,
    }

    /// A selected HOST configuration that could not be loaded.
    #[derive(Debug)]
    pub struct ConfigError {
        path: PathBuf,
        kind: ConfigErrorKind,
    }

    #[derive(Clone, Copy, Debug)]
    pub(super) enum ConfigErrorKind {
        Read,
        Size,
        Syntax,
        Field(&'static str),
        Legacy(&'static str, &'static str),
    }

    impl std::fmt::Display for ConfigError {
        #[expect(
            clippy::unnecessary_debug_formatting,
            reason = "escape control characters in an operator-supplied path"
        )]
        fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            let reason = match self.kind {
                ConfigErrorKind::Read => bn_catalog::text("config", "host_config.read").to_owned(),
                ConfigErrorKind::Size => bn_catalog::text("config", "host_config.size").to_owned(),
                ConfigErrorKind::Syntax => {
                    bn_catalog::text("config", "host_config.syntax").to_owned()
                }
                ConfigErrorKind::Field(key) => {
                    bn_catalog::fill("config", "host_config.field", &[("key", &key)])
                }
                ConfigErrorKind::Legacy(input, replacement) => {
                    let message = bn_catalog::fill(
                        "config",
                        "host_config.legacy",
                        &[("input", &input), ("replacement", &replacement)],
                    );
                    return formatter.write_str(&message);
                }
            };
            let path = format!("{:?}", self.path);
            let message = bn_catalog::fill(
                "config",
                "host_config.invalid",
                &[("path", &path), ("reason", &reason)],
            );
            formatter.write_str(&message)
        }
    }

    impl std::error::Error for ConfigError {}

    /// Loads and validates the startup configuration selected by the process environment.
    ///
    /// # Errors
    ///
    /// Returns a configuration error if the selected input cannot be read as
    /// bounded, regular UTF-8 TOML.
    pub(super) fn load_startup() -> Result<(HostConfig, Option<PathBuf>), ConfigError> {
        let explicit = env::var_os(CONFIG_SELECTOR).filter(|value| !value.is_empty());
        let path = explicit
            .as_deref()
            .map_or_else(|| Path::new(DEFAULT_CONFIG_PATH), Path::new);
        let invalid = |kind| ConfigError {
            path: path.to_owned(),
            kind,
        };
        for (input, replacement) in LEGACY_POLICIES {
            if env::var_os(input).is_some_and(|value| !value.is_empty()) {
                return Err(invalid(ConfigErrorKind::Legacy(input, replacement)));
            }
        }
        // The config belongs to the host. User code cannot read it through this
        // path, and its HOST.FileSystem policy takes effect after startup.
        let file = match FsPolicy::unrestricted().open_regular(path) {
            Ok(file) => file,
            Err(error)
                if explicit.is_none()
                    && error.kind() == io::ErrorKind::NotFound
                    && fs::symlink_metadata(path).is_err_and(|metadata_error| {
                        metadata_error.kind() == io::ErrorKind::NotFound
                    }) =>
            {
                return Ok((HostConfig::default(), None));
            }
            Err(_) => return Err(invalid(ConfigErrorKind::Read)),
        };
        let document = read_document(file).map_err(invalid)?;
        let config = parse_settings(document.as_table()).map_err(invalid)?;
        let path = std::path::absolute(path).map_err(|_| invalid(ConfigErrorKind::Read))?;
        Ok((config, Some(path)))
    }

    fn read_document(file: fs::File) -> Result<toml_edit::Document<String>, ConfigErrorKind> {
        let mut bytes = Vec::new();
        file.take(MAX_CONFIG_BYTES + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| ConfigErrorKind::Read)?;
        if u64::try_from(bytes.len()).is_ok_and(|length| length > MAX_CONFIG_BYTES) {
            return Err(ConfigErrorKind::Size);
        }
        let text = String::from_utf8(bytes).map_err(|_| ConfigErrorKind::Syntax)?;
        toml_edit::Document::parse(text).map_err(|_| ConfigErrorKind::Syntax)
    }

    pub(super) fn get(path: Option<&Path>, key: &str) -> Result<String, RegistryReadError> {
        if key.is_empty() {
            return Err(RegistryReadError::InvalidKey);
        }
        let path = path.ok_or(RegistryReadError::NotFound)?;
        let file = FsPolicy::unrestricted()
            .open_regular(path)
            .map_err(|_| RegistryReadError::Io)?;
        let document = read_document(file).map_err(|_| RegistryReadError::Io)?;
        let entries = registry(document.as_table()).map_err(|_| RegistryReadError::Io)?;
        entries
            .and_then(|entries| entries.get(key))
            .and_then(toml_edit::Item::as_str)
            .map(str::to_owned)
            .ok_or(RegistryReadError::NotFound)
    }

    pub(super) fn parse_settings(root: &dyn TableLike) -> Result<HostConfig, ConfigErrorKind> {
        registry(root)?;
        let Some(host) = table(root, "host", "host")? else {
            return Ok(HostConfig::default());
        };
        let filesystem = table(host, "filesystem", "host.filesystem")?;
        let filesystem = match mode(filesystem, FILESYSTEM_MODE)? {
            None | Some("allow") => FilesystemMode::Allow,
            Some("read-only") => FilesystemMode::ReadOnly,
            Some("deny") => FilesystemMode::Deny,
            Some(_) => return Err(ConfigErrorKind::Field(FILESYSTEM_MODE)),
        };
        let exec = table(host, "exec", "host.exec")?;
        Ok(HostConfig {
            filesystem,
            exec_denied: denied(exec, EXEC_MODE)?,
            env_denied: denied(table(host, "env", "host.env")?, ENV_MODE)?,
            net_denied: denied(table(host, "net", "host.net")?, NET_MODE)?,
            exec_capture_bytes: nonnegative(exec, "capture_limit_bytes", EXEC_CAPTURE)?,
            exec_timeout_ms: nonnegative(exec, "timeout_ms", EXEC_TIMEOUT)?,
        })
    }

    fn registry(root: &dyn TableLike) -> Result<Option<&dyn TableLike>, ConfigErrorKind> {
        const REGISTRY: &str = "registry";
        let entries = table(root, REGISTRY, REGISTRY)?;
        if entries.is_some_and(|entries| {
            entries
                .iter()
                .any(|(key, value)| key.is_empty() || value.as_str().is_none())
        }) {
            return Err(ConfigErrorKind::Field(REGISTRY));
        }
        Ok(entries)
    }

    fn table<'a>(
        parent: &'a dyn TableLike,
        name: &str,
        key: &'static str,
    ) -> Result<Option<&'a dyn TableLike>, ConfigErrorKind> {
        parent
            .get(name)
            .map(|item| item.as_table_like().ok_or(ConfigErrorKind::Field(key)))
            .transpose()
    }

    fn mode<'a>(
        table: Option<&'a dyn TableLike>,
        key: &'static str,
    ) -> Result<Option<&'a str>, ConfigErrorKind> {
        table
            .and_then(|table| table.get("mode"))
            .map(|item| item.as_str().ok_or(ConfigErrorKind::Field(key)))
            .transpose()
    }

    fn denied(table: Option<&dyn TableLike>, key: &'static str) -> Result<bool, ConfigErrorKind> {
        match mode(table, key)? {
            None | Some("allow") => Ok(false),
            Some("deny") => Ok(true),
            Some(_) => Err(ConfigErrorKind::Field(key)),
        }
    }

    fn nonnegative(
        table: Option<&dyn TableLike>,
        name: &str,
        key: &'static str,
    ) -> Result<Option<u64>, ConfigErrorKind> {
        table
            .and_then(|table| table.get(name))
            .map(|item| {
                item.as_integer()
                    .and_then(|value| u64::try_from(value).ok())
                    .ok_or(ConfigErrorKind::Field(key))
            })
            .transpose()
    }
}

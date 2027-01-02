//! Descriptor-relative filesystem access for rooted execution policies.

#![allow(unsafe_code)] // Narrow libc boundary for descriptor-relative openat/unlinkat.

use std::fs::File;
use std::io;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

pub use bn_core_fs::OpenMode;

impl crate::policy::FsPolicy {
    /// Opens a private staging file under the filesystem write policy.
    ///
    /// # Errors
    /// The policy refuses the destination, it is occupied, or staging fails.
    pub fn stage_private_output(&self, path: &Path) -> io::Result<(File, PrivateOutput)> {
        self.stage_output(path, false)
    }

    /// Opens a staged output file under the filesystem write policy. When
    /// `replace` is `true`, publication atomically replaces an existing
    /// regular file while still refusing symbolic links and directories.
    ///
    /// # Errors
    /// The policy refuses the destination, it is occupied (or non-regular when
    /// replacing), or staging fails.
    pub fn stage_output(&self, path: &Path, replace: bool) -> io::Result<(File, PrivateOutput)> {
        PrivateOutput::create_staged(self.anchor(path, true)?, path, replace)
    }

    /// Publishes a staged output under the current filesystem write policy.
    ///
    /// # Errors
    /// The destination is refused, changed, occupied, or cannot be published.
    pub fn publish_private_output(
        &self,
        path: &Path,
        file: File,
        output: PrivateOutput,
    ) -> io::Result<()> {
        output.publish(file, &self.anchor(path, true)?)
    }
}

/// A staged output and its pinned destination. Owning this value never
/// grants removal authority over the destination entry.
#[cfg(unix)]
#[derive(Debug)]
pub struct PrivateOutput {
    /// The staged file, open until this value ends: the entry is published and
    /// removed only while it names this file, and an open file keeps its inode
    /// number from being given to another.
    owned: File,
    target: Anchor,
    directory: Anchor,
    entry: Anchor,
    replace: bool,
    entry_present: bool,
    cleaned: bool,
}

fn private_output_name(destination: &Path) -> String {
    static NEXT_STAGE: AtomicU64 = AtomicU64::new(0);
    let sequence = NEXT_STAGE.fetch_add(1, Ordering::Relaxed);
    let prefix = if destination
        .file_name()
        .is_some_and(|name| name.as_encoded_bytes().starts_with(b"."))
    {
        "bn-output"
    } else {
        ".bn-output"
    };
    format!("{prefix}-{}-{sequence}", std::process::id())
}

#[cfg(unix)]
impl PrivateOutput {
    pub(crate) fn create_staged(
        target: Anchor,
        destination: &Path,
        replace: bool,
    ) -> io::Result<(File, Self)> {
        match target.kind() {
            Ok(bn_core_fs::EntryKind::File) if replace => {}
            Ok(bn_core_fs::EntryKind::Symlink | bn_core_fs::EntryKind::Other) if replace => {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    bn_catalog::text("file", "entry.replace_not_regular"),
                ));
            }
            Ok(_) => return Err(io::ErrorKind::AlreadyExists.into()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
        let name = private_output_name(destination);
        let directory = target.sibling(std::ffi::OsStr::new(&name))?;
        let entry = directory.create_stage(std::ffi::OsStr::new("output"))?;
        let owned = match entry.create_stage_file() {
            Ok(file) => file,
            Err(error) => {
                let _ = entry.remove_stage_directory(&directory);
                return Err(error);
            }
        };
        let staged = Self {
            owned,
            target,
            directory,
            entry,
            replace,
            entry_present: true,
            cleaned: false,
        };
        // A failure here drops `staged`, which removes the entry.
        Ok((staged.owned.try_clone()?, staged))
    }

    pub(crate) fn publish(mut self, file: File, current_target: &Anchor) -> io::Result<()> {
        if !self.target.same_target(current_target)? {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        file.sync_all()?;
        drop(file);
        if self.replace {
            self.entry
                .publish_stage_replace(&self.owned, &self.target)?;
            self.entry_present = false;
        } else {
            self.entry.publish_stage(&self.owned, &self.target)?;
        }
        // Publication is final. Cleanup must never remove the destination or
        // turn a published output into a reported publication failure.
        let _ = self.clean();
        Ok(())
    }

    pub(crate) fn discard(mut self) -> io::Result<()> {
        self.clean()
    }

    fn clean(&mut self) -> io::Result<()> {
        if self.entry_present {
            self.entry.remove_stage_file(&self.owned)?;
            self.entry_present = false;
        }
        self.entry.remove_stage_directory(&self.directory)?;
        self.cleaned = true;
        Ok(())
    }
}

#[cfg(unix)]
impl Drop for PrivateOutput {
    fn drop(&mut self) {
        if !self.cleaned {
            let _ = self.clean();
        }
    }
}

#[cfg(windows)]
pub use windows_private_output::PrivateOutput;

#[derive(Clone, Debug)]
pub struct RootedDir {
    path: PathBuf,
    canonical_path: PathBuf,
    // Held open to pin the root. Unix walks from it with `openat`; on
    // Windows the open handle alone keeps the root and every ancestor from
    // being renamed or replaced.
    #[cfg_attr(not(unix), allow(dead_code))]
    directory: Arc<File>,
}

impl RootedDir {
    /// Opens and pins a filesystem-policy root.
    ///
    /// # Errors
    ///
    /// Returns an error if `path` is missing, is not a directory, or cannot be
    /// opened without following a symlink at the final component.
    pub fn new(path: &Path) -> io::Result<Self> {
        let configured_path = std::path::absolute(path)?;
        let canonical_path = configured_path.canonicalize()?;
        if !canonical_path.is_dir() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "filesystem policy root is not a directory",
            ));
        }
        #[cfg(unix)]
        let directory = {
            use std::os::unix::fs::MetadataExt as _;
            use std::os::unix::fs::OpenOptionsExt as _;
            let expected = std::fs::metadata(&canonical_path)?;
            let directory = std::fs::OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_CLOEXEC | libc::O_DIRECTORY | libc::O_NOFOLLOW)
                .open(&canonical_path)?;
            let actual = directory.metadata()?;
            if (expected.dev(), expected.ino()) != (actual.dev(), actual.ino()) {
                return Err(denied("filesystem policy root changed while it was opened"));
            }
            directory
        };
        #[cfg(windows)]
        let directory = windows::open_component(&canonical_path, windows::Kind::Directory)?;
        #[cfg(not(any(unix, windows)))]
        let directory = File::open(&canonical_path)?;
        Ok(Self {
            path: configured_path,
            canonical_path,
            directory: Arc::new(directory),
        })
    }

    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    #[must_use]
    pub fn contains(&self, path: &Path) -> bool {
        self.relative(path).is_ok()
    }

    #[must_use]
    pub(crate) fn contains_resolved(&self, path: &Path) -> bool {
        let candidate = if path.exists() {
            path.canonicalize().ok()
        } else {
            path.parent()
                .and_then(|parent| parent.canonicalize().ok())
                .and_then(|parent| path.file_name().map(|name| parent.join(name)))
        };
        candidate.is_some_and(|candidate| candidate.starts_with(&self.canonical_path))
    }

    /// Opens `path` relative to the pinned root without following symlinks.
    ///
    /// # Errors
    ///
    /// Returns `PermissionDenied` for paths outside this root, paths containing
    /// parent traversal, and platforms without descriptor-relative traversal.
    pub fn open(&self, path: &Path, mode: OpenMode) -> io::Result<File> {
        let relative = self.relative(path)?;
        #[cfg(unix)]
        {
            self.open_unix(&relative, mode)
        }
        #[cfg(windows)]
        {
            windows::open(&self.canonical_path, &relative, mode)
        }
        #[cfg(not(any(unix, windows)))]
        {
            let _ = (relative, mode);
            Err(denied(ROOTED_ACCESS_UNAVAILABLE))
        }
    }

    /// Opens `path` for reading without waiting on it: a FIFO or a device
    /// opens at once instead of blocking until a writer appears. The caller
    /// checks the type on the opened descriptor ([`super::policy::FsPolicy::open_regular`]).
    ///
    /// # Errors
    ///
    /// As [`Self::open`].
    pub fn open_nonblocking(&self, path: &Path) -> io::Result<File> {
        let relative = self.relative(path)?;
        #[cfg(unix)]
        {
            self.open_unix_with(&relative, OpenMode::Read, libc::O_NONBLOCK)
        }
        #[cfg(windows)]
        {
            windows::open(&self.canonical_path, &relative, OpenMode::Read)
        }
        #[cfg(not(any(unix, windows)))]
        {
            let _ = relative;
            Err(denied(ROOTED_ACCESS_UNAVAILABLE))
        }
    }

    /// Removes a regular file relative to the pinned root.
    ///
    /// # Errors
    ///
    /// Returns an error if traversal would leave the root, any component is a
    /// symlink, or the target is not a regular file.
    pub fn remove_file(&self, path: &Path) -> io::Result<()> {
        let relative = self.relative(path)?;
        #[cfg(unix)]
        {
            self.remove_unix(&relative)
        }
        #[cfg(windows)]
        {
            windows::remove_file(&self.canonical_path, &relative)
        }
        #[cfg(not(any(unix, windows)))]
        {
            let _ = relative;
            Err(denied(ROOTED_ACCESS_UNAVAILABLE))
        }
    }

    /// Creates the directory `path` and its missing ancestors relative to the
    /// pinned root, never through a symlink. The root itself already exists.
    ///
    /// # Errors
    ///
    /// Returns `PermissionDenied` for paths outside this root, paths containing
    /// parent traversal, a component that is a symlink or not a directory,
    /// and platforms without descriptor-relative traversal.
    pub fn create_dir_all(&self, path: &Path) -> io::Result<()> {
        if self.is_root(path)? {
            return Ok(());
        }
        let relative = self.relative(path)?;
        #[cfg(unix)]
        {
            let mut directory = self.directory.try_clone()?;
            for component in relative.components() {
                if let Component::Normal(name) = component {
                    directory = open_or_make_directory_at(&directory, &c_name(name)?)?;
                }
            }
            Ok(())
        }
        #[cfg(windows)]
        {
            windows::create_dir_all(&self.canonical_path, &relative)
        }
        #[cfg(not(any(unix, windows)))]
        {
            let _ = relative;
            Err(denied(ROOTED_ACCESS_UNAVAILABLE))
        }
    }

    /// Whether `path` names the root itself, by its configured or canonical
    /// path.
    fn is_root(&self, path: &Path) -> io::Result<bool> {
        let absolute = std::path::absolute(path)?;
        Ok(absolute == self.path || absolute == self.canonical_path)
    }

    /// Whether `path` is the root or lies under it: a read may name the root
    /// itself; a write to it is refused by the entry
    /// operation.
    #[must_use]
    pub(crate) fn covers(&self, path: &Path) -> bool {
        self.contains(path) || self.is_root(path).unwrap_or(false)
    }

    fn relative(&self, path: &Path) -> io::Result<PathBuf> {
        let absolute = std::path::absolute(path)?;
        let relative = absolute
            .strip_prefix(&self.path)
            .or_else(|_| absolute.strip_prefix(&self.canonical_path))
            .map_err(|_| denied("filesystem path is outside the configured root"))?;
        if relative.as_os_str().is_empty()
            || relative.components().any(|component| {
                matches!(
                    component,
                    Component::ParentDir | Component::RootDir | Component::Prefix(_)
                )
            })
        {
            return Err(denied("filesystem path contains invalid traversal"));
        }
        Ok(relative.to_path_buf())
    }

    #[cfg(unix)]
    fn open_unix(&self, relative: &Path, mode: OpenMode) -> io::Result<File> {
        self.open_unix_with(relative, mode, 0)
    }

    /// `open_unix` with `extra` open flags on the last component.
    #[cfg(unix)]
    fn open_unix_with(
        &self,
        relative: &Path,
        mode: OpenMode,
        extra: libc::c_int,
    ) -> io::Result<File> {
        use std::os::fd::{AsRawFd as _, FromRawFd as _, OwnedFd};

        let mut directory = self.directory.try_clone()?;
        let mut components = relative.components().peekable();
        while let Some(component) = components.next() {
            let Component::Normal(name) = component else {
                continue;
            };
            let name = c_name(name)?;
            if components.peek().is_some() {
                directory = open_directory_at(&directory, &name)?;
                continue;
            }
            let flags = match mode {
                OpenMode::Read => libc::O_RDONLY,
                OpenMode::Write => libc::O_WRONLY | libc::O_CREAT | libc::O_TRUNC,
                OpenMode::Append => libc::O_WRONLY | libc::O_CREAT | libc::O_APPEND,
            } | libc::O_CLOEXEC
                | libc::O_NOFOLLOW
                | extra;
            // SAFETY: the descriptor and component satisfy `openat`; the mode
            // argument is supplied for the two branches that include O_CREAT.
            let descriptor =
                unsafe { libc::openat(directory.as_raw_fd(), name.as_ptr(), flags, 0o666) };
            if descriptor < 0 {
                return Err(traversal_error());
            }
            // SAFETY: successful `openat` returned a new owned descriptor.
            return Ok(File::from(unsafe { OwnedFd::from_raw_fd(descriptor) }));
        }
        Err(denied("filesystem path has no file component"))
    }

    #[cfg(unix)]
    fn remove_unix(&self, relative: &Path) -> io::Result<()> {
        use std::os::fd::{AsRawFd as _, FromRawFd as _, OwnedFd};

        let mut directory = self.directory.try_clone()?;
        let mut components = relative.components().peekable();
        while let Some(component) = components.next() {
            let Component::Normal(name) = component else {
                continue;
            };
            let name = c_name(name)?;
            if components.peek().is_some() {
                directory = open_directory_at(&directory, &name)?;
                continue;
            }
            // SAFETY: final-component inspection is relative to the pinned
            // parent and O_NOFOLLOW rejects a symlink target.
            let target = unsafe {
                libc::openat(
                    directory.as_raw_fd(),
                    name.as_ptr(),
                    libc::O_RDONLY | libc::O_CLOEXEC | libc::O_NOFOLLOW,
                )
            };
            if target < 0 {
                return Err(traversal_error());
            }
            // SAFETY: successful `openat` returned a new owned descriptor.
            let target = File::from(unsafe { OwnedFd::from_raw_fd(target) });
            if !target.metadata()?.is_file() {
                return Err(denied("filesystem deletion target is not a regular file"));
            }
            // SAFETY: the live parent descriptor and component are the same
            // pair validated above; unlinkat never follows a final symlink.
            let result = unsafe { libc::unlinkat(directory.as_raw_fd(), name.as_ptr(), 0) };
            return if result == 0 {
                Ok(())
            } else {
                Err(io::Error::last_os_error())
            };
        }
        Err(denied("filesystem path has no file component"))
    }
}

#[cfg(windows)]
#[path = "secure_fs_windows.rs"]
mod windows;

#[cfg(unix)]
pub(crate) use bn_core_fs::secure::{Anchor, anchor_unrooted, keep_shared_group, share_lock_like};
#[cfg(windows)]
pub(crate) use windows::{Anchor, anchor_unrooted};

/// A file has no group that writes it on Windows.
#[cfg(windows)]
#[expect(clippy::unnecessary_wraps, reason = "the Unix one can be refused")]
pub(crate) fn keep_shared_group(_: &File, _: &std::fs::Metadata) -> io::Result<()> {
    Ok(())
}

/// Takes the lock file `entry`, which serializes the writers of `model`.
pub(crate) fn take_lock_of(entry: &Anchor, model: &std::fs::Metadata) -> io::Result<File> {
    let lock = match entry.create_private_file() {
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => entry.open_lock_file(),
        created => created,
    }?;
    // Only its owner can share the lock. The lock serves this writer either way;
    // another user that cannot open it is told so.
    #[cfg(unix)]
    drop(share_lock_like(&lock, model));
    #[cfg(not(unix))]
    let _ = model;
    lock.lock()?;
    Ok(lock)
}

pub use bn_core_fs::EntryKind;

#[cfg(unix)]
impl RootedDir {
    pub(crate) fn anchor(&self, path: &Path) -> io::Result<Anchor> {
        if self.is_root(path)? {
            return Ok(Anchor::root(self.directory.try_clone()?));
        }
        let relative = self.relative(path)?;
        let mut directory = self.directory.try_clone()?;
        let mut names = relative
            .components()
            .filter_map(|component| match component {
                Component::Normal(name) => Some(name),
                _ => None,
            })
            .peekable();
        while let Some(name) = names.next() {
            let name = c_name(name)?;
            if names.peek().is_none() {
                return Ok(Anchor::named(directory, name));
            }
            directory = open_directory_at(&directory, &name)?;
        }
        Ok(Anchor::root(directory))
    }
}

/// The refusal on a platform without descriptor-relative traversal.
#[cfg(not(any(unix, windows)))]
const ROOTED_ACCESS_UNAVAILABLE: &str = "rooted filesystem access is unavailable on this platform";

/// A refusal of the rooted walk or of the policy itself, as opposed to a
/// `PermissionDenied` the operating system reports: a caller that has no
/// separate permission code reports only this one as a policy
/// denial.
pub use bn_core_fs::{PolicyRefusal, denied, is_policy_refusal};

/// Opens the directory `name` inside `parent` without following a symlink.
#[cfg(unix)]
fn open_directory_at(parent: &File, name: &std::ffi::CStr) -> io::Result<File> {
    use std::os::fd::{AsRawFd as _, FromRawFd as _, OwnedFd};

    // SAFETY: `parent` owns a live directory descriptor and `name` is a
    // NUL-terminated single path component.
    let descriptor = unsafe {
        libc::openat(
            parent.as_raw_fd(),
            name.as_ptr(),
            libc::O_RDONLY | libc::O_CLOEXEC | libc::O_DIRECTORY | libc::O_NOFOLLOW,
        )
    };
    if descriptor < 0 {
        return Err(traversal_error());
    }
    // SAFETY: successful `openat` returned a new owned descriptor.
    Ok(File::from(unsafe { OwnedFd::from_raw_fd(descriptor) }))
}

/// Opens the directory `name` inside `parent`, creating it first when it is
/// missing. The open that follows the create never follows a symlink, so a
/// link put in its place between the two calls is refused.
#[cfg(unix)]
fn open_or_make_directory_at(parent: &File, name: &std::ffi::CStr) -> io::Result<File> {
    use std::os::fd::AsRawFd as _;

    match open_directory_at(parent, name) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            // SAFETY: `parent` owns a live directory descriptor and `name` is
            // a NUL-terminated single path component; `mkdirat` never
            // follows a symlink at the final component.
            let result =
                unsafe { libc::mkdirat(parent.as_raw_fd(), name.as_ptr(), NEW_DIRECTORY_MODE) };
            if result < 0 {
                let error = io::Error::last_os_error();
                if error.kind() != io::ErrorKind::AlreadyExists {
                    return Err(error);
                }
            }
            open_directory_at(parent, name)
        }
        other => other,
    }
}

/// The mode a created directory asks for; the process umask narrows it, as
/// for every file `FS.Open` creates.
#[cfg(unix)]
const NEW_DIRECTORY_MODE: libc::mode_t = 0o777;

#[cfg(unix)]
fn traversal_error() -> io::Error {
    let error = io::Error::last_os_error();
    if matches!(error.raw_os_error(), Some(libc::ELOOP | libc::ENOTDIR)) {
        denied("filesystem path traverses a symlink")
    } else {
        error
    }
}

#[cfg(unix)]
fn c_name(name: &std::ffi::OsStr) -> io::Result<std::ffi::CString> {
    use std::os::unix::ffi::OsStrExt as _;
    std::ffi::CString::new(name.as_bytes())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "filesystem path contains NUL"))
}

// Every test here exercises the Unix `openat`/`O_NOFOLLOW` implementation.
#[cfg(all(test, unix))]
#[path = "secure_fs_tests.rs"]
mod tests;

#[cfg(windows)]
mod windows_private_output {
    use super::{Anchor, File, io, private_output_name};
    use std::ffi::{OsStr, c_void};
    use std::mem::{offset_of, size_of, size_of_val};
    use std::os::windows::ffi::OsStrExt as _;
    use std::os::windows::io::{AsRawHandle as _, FromRawHandle as _, RawHandle};
    use std::path::Path;
    use std::ptr::null_mut;

    const CREATE_NEW: u32 = 1;
    const FILE_ATTRIBUTE_NORMAL: u32 = 0x80;
    const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    const GENERIC_READ_WRITE_DELETE: u32 = 0xc001_0000;
    const FILE_PERSISTENT_ACLS: u32 = 8;
    const FILE_RENAME_INFO: i32 = 3;
    const FILE_DISPOSITION_INFO: i32 = 4;
    const SDDL_REVISION: u32 = 1;
    const INVALID_HANDLE: RawHandle = usize::MAX as RawHandle;
    const MAX_WINDOWS_PATH: usize = 32_767;

    #[repr(C)]
    struct SecurityAttributes {
        length: u32,
        descriptor: *mut c_void,
        inherit: i32,
    }

    #[repr(C)]
    struct RenameInfo {
        flags: u32,
        root: RawHandle,
        name_bytes: u32,
        name: [u16; 1],
    }

    #[link(name = "advapi32")]
    unsafe extern "system" {
        fn ConvertStringSecurityDescriptorToSecurityDescriptorW(
            input: *const u16,
            revision: u32,
            output: *mut *mut c_void,
            size: *mut u32,
        ) -> i32;
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn LocalFree(memory: *mut c_void) -> *mut c_void;
        fn CreateFileW(
            name: *const u16,
            access: u32,
            share: u32,
            security: *const SecurityAttributes,
            creation: u32,
            flags: u32,
            template: RawHandle,
        ) -> RawHandle;
        fn GetVolumeInformationByHandleW(
            file: RawHandle,
            volume: *mut u16,
            volume_length: u32,
            serial: *mut u32,
            component_length: *mut u32,
            flags: *mut u32,
            fs: *mut u16,
            fs_length: u32,
        ) -> i32;
        fn SetFileInformationByHandle(
            file: RawHandle,
            class: i32,
            information: *const c_void,
            length: u32,
        ) -> i32;
    }

    struct Descriptor(*mut c_void);

    impl Drop for Descriptor {
        fn drop(&mut self) {
            // SAFETY: the live descriptor was returned by the conversion API.
            let _ = unsafe { LocalFree(self.0) };
        }
    }

    fn owner_descriptor() -> io::Result<Descriptor> {
        let sddl: Vec<u16> = "D:P(A;;FA;;;OW)".encode_utf16().chain([0]).collect();
        let mut descriptor = null_mut();
        // SAFETY: sddl is a NUL-terminated buffer and descriptor is a valid out slot.
        let ok = unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl.as_ptr(),
                SDDL_REVISION,
                &raw mut descriptor,
                null_mut(),
            )
        };
        if ok == 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(Descriptor(descriptor))
        }
    }

    fn volume_enforces_permissions(directory: &File) -> io::Result<()> {
        let mut flags = 0;
        // SAFETY: directory owns a live handle and flags is the only requested output.
        let ok = unsafe {
            GetVolumeInformationByHandleW(
                directory.as_raw_handle(),
                null_mut(),
                0,
                null_mut(),
                null_mut(),
                &raw mut flags,
                null_mut(),
                0,
            )
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        if flags & FILE_PERSISTENT_ACLS == 0 {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        Ok(())
    }

    fn path_wide(path: &Path) -> io::Result<Vec<u16>> {
        let mut wide: Vec<u16> = path
            .as_os_str()
            .encode_wide()
            .take(MAX_WINDOWS_PATH)
            .collect();
        if wide.len() >= MAX_WINDOWS_PATH || wide.contains(&0) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        wide.push(0);
        Ok(wide)
    }

    fn create_file(path: &Path) -> io::Result<File> {
        let name = path_wide(path)?;
        let descriptor = owner_descriptor()?;
        let security = SecurityAttributes {
            length: u32::try_from(size_of::<SecurityAttributes>())
                .map_err(|_| io::ErrorKind::InvalidInput)?,
            descriptor: descriptor.0,
            inherit: 0,
        };
        // SAFETY: name and security remain live for the call. The protected DACL
        // applies at creation and CREATE_NEW never opens an existing entry.
        let handle = unsafe {
            CreateFileW(
                name.as_ptr(),
                GENERIC_READ_WRITE_DELETE,
                0,
                &raw const security,
                CREATE_NEW,
                FILE_ATTRIBUTE_NORMAL | FILE_FLAG_OPEN_REPARSE_POINT,
                null_mut(),
            )
        };
        if handle == INVALID_HANDLE {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: CreateFileW returned a new owned handle.
        Ok(unsafe { File::from_raw_handle(handle) })
    }

    fn rename_staged(file: &File, name: &[u16], replace: bool) -> io::Result<()> {
        let name_bytes = (name.len() - 1) * size_of::<u16>();
        let len = (offset_of!(RenameInfo, name) + size_of_val(name)).max(size_of::<RenameInfo>());
        let mut buffer = vec![0_usize; len.div_ceil(size_of::<usize>())];
        let info = buffer.as_mut_ptr().cast::<RenameInfo>();
        let win_size = u32::try_from(len).map_err(|_| io::ErrorKind::InvalidInput)?;
        let win_name_size = u32::try_from(name_bytes).map_err(|_| io::ErrorKind::InvalidInput)?;
        // Each field is written alone, so the padding keeps the zeros of the buffer.
        let field = |offset: usize| info.wrapping_byte_add(offset);
        let flags = field(offset_of!(RenameInfo, flags)).cast::<u32>();
        // SAFETY: the buffer is aligned for the header and holds all of it.
        // `1` enables replacement, `0` forbids it.
        unsafe { flags.write(u32::from(replace)) };
        let stored_bytes = field(offset_of!(RenameInfo, name_bytes)).cast::<u32>();
        // SAFETY: as above.
        unsafe { stored_bytes.write(win_name_size) };
        let stored_name = field(offset_of!(RenameInfo, name)).cast::<u16>();
        // SAFETY: `len` leaves room for the entire UTF-16 name at that offset, which
        // is aligned for it, and `name` is not part of the buffer.
        unsafe { stored_name.copy_from_nonoverlapping(name.as_ptr(), name.len()) };
        // SAFETY: `file` is open, and `info` holds `win_size` initialized bytes for
        // the whole call.
        let ok = unsafe {
            SetFileInformationByHandle(
                file.as_raw_handle(),
                FILE_RENAME_INFO,
                info.cast(),
                win_size,
            )
        };
        if ok == 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        }
    }

    /// A file protected by its creation DACL. Only its owned handle can
    /// discard it. The destination's parent remains pinned until close.
    #[derive(Debug)]
    pub struct PrivateOutput {
        owned: File,
        target: Anchor,
        _parent: File,
        destination: Vec<u16>,
        replace: bool,
        ended: bool,
    }

    impl PrivateOutput {
        pub(crate) fn create_staged(
            target: Anchor,
            requested: &Path,
            replace: bool,
        ) -> io::Result<(File, Self)> {
            let parent = target.pin_parent()?;
            volume_enforces_permissions(&parent)?;
            match target.kind() {
                Ok(bn_core_fs::EntryKind::File) if replace => {}
                Ok(bn_core_fs::EntryKind::Symlink | bn_core_fs::EntryKind::Other) if replace => {
                    return Err(io::Error::new(
                        io::ErrorKind::PermissionDenied,
                        bn_catalog::text("file", "entry.replace_not_regular"),
                    ));
                }
                Ok(_) => return Err(io::ErrorKind::AlreadyExists.into()),
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(error),
            }
            let path = target.named()?;
            if path
                .file_name()
                .is_none_or(|part| part.encode_wide().any(|unit| unit == u16::from(b':')))
            {
                return Err(io::ErrorKind::InvalidInput.into());
            }
            let destination = path_wide(path)?;
            let stage = target.sibling(OsStr::new(&private_output_name(requested)))?;
            let owned = create_file(stage.named()?)?;
            let output = Self {
                owned,
                target,
                _parent: parent,
                destination,
                replace,
                ended: false,
            };
            Ok((output.owned.try_clone()?, output))
        }

        pub(crate) fn publish(mut self, file: File, current_target: &Anchor) -> io::Result<()> {
            // The parent was held without delete sharing since creation.
            if self.target.named()? != current_target.named()? {
                return Err(io::ErrorKind::PermissionDenied.into());
            }
            if self.replace {
                match current_target.kind() {
                    Ok(bn_core_fs::EntryKind::File) => {}
                    Ok(bn_core_fs::EntryKind::Directory) => {
                        return Err(io::ErrorKind::AlreadyExists.into());
                    }
                    Ok(bn_core_fs::EntryKind::Symlink | bn_core_fs::EntryKind::Other) => {
                        return Err(io::Error::new(
                            io::ErrorKind::PermissionDenied,
                            bn_catalog::text("file", "entry.replace_not_regular"),
                        ));
                    }
                    Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                    Err(error) => return Err(error),
                }
            }
            file.sync_all()?;
            drop(file);
            rename_staged(&self.owned, &self.destination, self.replace)?;
            self.ended = true;
            Ok(())
        }

        pub(crate) fn discard(mut self) -> io::Result<()> {
            self.delete()
        }

        fn delete(&mut self) -> io::Result<()> {
            let delete = 1_u8;
            // SAFETY: the open handle has DELETE access; the information is
            // a one-byte BOOLEAN and it stays live for the call.
            let ok = unsafe {
                SetFileInformationByHandle(
                    self.owned.as_raw_handle(),
                    FILE_DISPOSITION_INFO,
                    (&raw const delete).cast(),
                    1,
                )
            };
            if ok == 0 {
                Err(io::Error::last_os_error())
            } else {
                self.ended = true;
                Ok(())
            }
        }
    }

    impl Drop for PrivateOutput {
        fn drop(&mut self) {
            if !self.ended {
                let _ = self.delete();
            }
        }
    }
}

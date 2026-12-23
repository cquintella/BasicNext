// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! OS-specific shared-object verification, loading, symbol lookup, and typed
//! C ABI invocation for `bn_native_loader`.
//!
//! This is the sole file in `bn_native_loader` permitted to use `unsafe`.

use std::ffi::{c_char, c_void};

use bn_abi::thunk::Failure;
use bn_abi::{bn_ctx, bn_library_info};

use crate::dispatch::{DispatchPlan, ERR_UNSUPPORTED_SIGNATURE, FlatArg, FlatRet, FlatRetValue};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SymbolPtr(*const c_void);

#[allow(
    unsafe_code,
    reason = "loaded shared objects are never unloaded so symbol addresses remain valid across threads"
)]
// SAFETY: Shared objects loaded by `bn_native_loader` are intentionally never
// unloaded, so resolved symbol addresses remain valid for the process lifetime.
unsafe impl Send for SymbolPtr {}

#[allow(
    unsafe_code,
    reason = "loaded shared objects are never unloaded so symbol addresses remain valid across threads"
)]
// SAFETY: Shared objects loaded by `bn_native_loader` are intentionally never
// unloaded, so resolved symbol addresses remain valid for the process lifetime.
unsafe impl Sync for SymbolPtr {}

impl SymbolPtr {
    #[must_use]
    pub const fn as_ptr(self) -> *const c_void {
        self.0
    }

    #[cfg(test)]
    pub(crate) const fn from_test_ptr(ptr: *const c_void) -> Self {
        Self(ptr)
    }
}

#[cfg(unix)]
mod platform {
    use std::ffi::{CStr, CString, c_void};
    use std::fs::OpenOptions;
    use std::os::unix::ffi::OsStrExt as _;
    use std::os::unix::fs::{MetadataExt as _, OpenOptionsExt as _};
    use std::path::Path;

    use super::SymbolPtr;
    use crate::LoadRefusal;
    use crate::file_checks::{
        PreparedFile, not_regular, read_bounded, symlink_refusal, unsafe_perm,
    };

    const GROUP_OR_OTHER_WRITE: u32 = 0o022;
    const STICKY_BIT: u32 = 0o1000;

    pub(crate) struct NativeLibrary {
        handle: *mut c_void,
    }

    #[allow(unsafe_code, reason = "queries process effective user id via libc")]
    fn current_euid() -> u32 {
        // SAFETY: `geteuid` has no preconditions and is always safe to call.
        unsafe { libc::geteuid() }
    }

    fn check_owner_and_mode(
        meta: &std::fs::Metadata,
        euid: u32,
        archive: &str,
        path: &Path,
    ) -> Result<(), LoadRefusal> {
        let owner = meta.uid();
        let mode = meta.mode();
        if (owner != euid && owner != 0) || (mode & GROUP_OR_OTHER_WRITE) != 0 {
            return Err(unsafe_perm(archive, path));
        }
        Ok(())
    }

    fn check_ancestors(root: &Path, euid: u32, archive: &str) -> Result<(), LoadRefusal> {
        let mut cursor = root.parent();
        while let Some(dir) = cursor {
            let lmeta = std::fs::symlink_metadata(dir).map_err(|_| unsafe_perm(archive, dir))?;
            if lmeta.uid() != euid && lmeta.uid() != 0 {
                return Err(unsafe_perm(archive, dir));
            }
            let meta = std::fs::metadata(dir).map_err(|_| unsafe_perm(archive, dir))?;
            let owner = meta.uid();
            let mode = meta.mode();
            let non_sticky_writable =
                (mode & GROUP_OR_OTHER_WRITE) != 0 && (mode & STICKY_BIT) == 0;
            if (owner != euid && owner != 0) || non_sticky_writable {
                return Err(unsafe_perm(archive, dir));
            }
            cursor = dir.parent();
        }
        Ok(())
    }

    pub(crate) fn verify_and_prepare(
        root: &Path,
        arch_dir: &Path,
        candidate: &Path,
        archive: &str,
    ) -> Result<PreparedFile, LoadRefusal> {
        let euid = current_euid();
        check_ancestors(root, euid, archive)?;
        for dir in [root, arch_dir] {
            let meta = std::fs::symlink_metadata(dir).map_err(|_| not_regular(archive, dir))?;
            if meta.file_type().is_symlink() {
                return Err(symlink_refusal(archive, dir));
            }
            if !meta.is_dir() {
                return Err(not_regular(archive, dir));
            }
            check_owner_and_mode(&meta, euid, archive, dir)?;
        }

        let lstat =
            std::fs::symlink_metadata(candidate).map_err(|_| not_regular(archive, candidate))?;
        if lstat.file_type().is_symlink() {
            return Err(symlink_refusal(archive, candidate));
        }
        if !lstat.is_file() {
            return Err(not_regular(archive, candidate));
        }
        let mut file = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC)
            .open(candidate)
            .map_err(|error| {
                if error.raw_os_error() == Some(libc::ELOOP) {
                    symlink_refusal(archive, candidate)
                } else {
                    LoadRefusal::OpenFailed {
                        archive: archive.to_owned(),
                        path: candidate.to_owned(),
                        detail: error.to_string(),
                    }
                }
            })?;
        let fstat = file.metadata().map_err(|error| LoadRefusal::OpenFailed {
            archive: archive.to_owned(),
            path: candidate.to_owned(),
            detail: error.to_string(),
        })?;
        if !fstat.is_file() || (lstat.dev(), lstat.ino()) != (fstat.dev(), fstat.ino()) {
            return Err(not_regular(archive, candidate));
        }
        check_owner_and_mode(&fstat, euid, archive, candidate)?;
        let bytes = read_bounded(&mut file, archive, candidate)?;
        Ok(PreparedFile {
            bytes,
            _held: vec![file],
        })
    }

    #[allow(unsafe_code, reason = "loads a verified shared object with dlopen")]
    pub(crate) fn open_library(
        candidate: &Path,
        archive: &str,
        _prepared: PreparedFile,
    ) -> Result<NativeLibrary, LoadRefusal> {
        let cpath = CString::new(candidate.as_os_str().as_bytes()).map_err(|_| {
            LoadRefusal::OpenFailed {
                archive: archive.to_owned(),
                path: candidate.to_owned(),
                detail: String::from("nul"),
            }
        })?;
        // SAFETY: `cpath` is a valid NUL-terminated path to a verified regular shared object.
        let handle = unsafe { libc::dlopen(cpath.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL) };
        if handle.is_null() {
            // SAFETY: `dlerror` returns a thread-local C string describing the last failure, or null.
            let err_ptr = unsafe { libc::dlerror() };
            let detail = if err_ptr.is_null() {
                String::from("dlopen")
            } else {
                // SAFETY: `err_ptr` was checked non-null and points to a NUL-terminated string.
                unsafe { CStr::from_ptr(err_ptr) }
                    .to_string_lossy()
                    .into_owned()
            };
            return Err(LoadRefusal::OpenFailed {
                archive: archive.to_owned(),
                path: candidate.to_owned(),
                detail,
            });
        }
        Ok(NativeLibrary { handle })
    }

    impl NativeLibrary {
        #[allow(
            unsafe_code,
            reason = "resolves an exported symbol from a live dlopen handle"
        )]
        pub(crate) fn lookup(&self, symbol: &str) -> Option<SymbolPtr> {
            let cname = CString::new(symbol).ok()?;
            // SAFETY: `self.handle` is a valid never-unloaded `dlopen` handle and `cname` is NUL-terminated.
            let ptr = unsafe { libc::dlsym(self.handle, cname.as_ptr()) };
            if ptr.is_null() {
                None
            } else {
                Some(SymbolPtr(ptr.cast_const()))
            }
        }
    }
}

#[cfg(windows)]
mod platform {
    use std::ffi::{CString, c_void};
    use std::fs::{File, OpenOptions};
    use std::os::windows::ffi::OsStrExt as _;
    use std::os::windows::fs::{MetadataExt as _, OpenOptionsExt as _};
    use std::os::windows::io::AsRawHandle as _;
    use std::path::Path;

    use windows_sys::Win32::Foundation::{ERROR_SUCCESS, HANDLE, LocalFree};
    use windows_sys::Win32::Security::Authorization::{GetSecurityInfo, SE_FILE_OBJECT};
    use windows_sys::Win32::Security::{
        ACCESS_ALLOWED_ACE, ACE_HEADER, ACL, ACL_SIZE_INFORMATION, AclSizeInformation,
        CreateWellKnownSid, DACL_SECURITY_INFORMATION, EqualSid, GetAce, GetAclInformation,
        GetTokenInformation, LookupAccountNameW, OWNER_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR,
        PSID, TOKEN_QUERY, TOKEN_USER, TokenUser, WinBuiltinAdministratorsSid, WinLocalSystemSid,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        DELETE, FILE_ADD_FILE, FILE_ADD_SUBDIRECTORY, FILE_APPEND_DATA, FILE_DELETE_CHILD,
        FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ,
        FILE_SHARE_WRITE, FILE_WRITE_ATTRIBUTES, FILE_WRITE_DATA, FILE_WRITE_EA, WRITE_DAC,
        WRITE_OWNER,
    };
    use windows_sys::Win32::System::LibraryLoader::{
        GetProcAddress, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR, LOAD_LIBRARY_SEARCH_SYSTEM32,
        LoadLibraryExW,
    };
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

    use super::SymbolPtr;
    use crate::LoadRefusal;
    use crate::file_checks::{
        PreparedFile, not_regular, read_bounded, symlink_refusal, unsafe_perm,
    };

    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
    const ACCESS_ALLOWED_ACE_TYPE: u8 = 0;
    const ACCESS_ALLOWED_CALLBACK_ACE_TYPE: u8 = 9;
    const GENERIC_ALL: u32 = 0x1000_0000;
    const GENERIC_WRITE: u32 = 0x4000_0000;
    const FILE_DISALLOWED_MASK: u32 = FILE_WRITE_DATA
        | FILE_APPEND_DATA
        | FILE_WRITE_EA
        | FILE_WRITE_ATTRIBUTES
        | DELETE
        | WRITE_DAC
        | WRITE_OWNER
        | GENERIC_WRITE
        | GENERIC_ALL;
    const DIR_DISALLOWED_MASK: u32 = FILE_ADD_FILE
        | FILE_ADD_SUBDIRECTORY
        | FILE_DELETE_CHILD
        | FILE_WRITE_EA
        | FILE_WRITE_ATTRIBUTES
        | DELETE
        | WRITE_DAC
        | WRITE_OWNER
        | GENERIC_WRITE
        | GENERIC_ALL;

    pub(crate) struct NativeLibrary {
        handle: *mut c_void,
    }

    struct OwnedSecurityDescriptor(PSECURITY_DESCRIPTOR);

    impl Drop for OwnedSecurityDescriptor {
        #[allow(
            unsafe_code,
            reason = "frees Win32 security descriptor returned by GetSecurityInfo"
        )]
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: `self.0` was allocated by `GetSecurityInfo` and has not been freed.
                let _ = unsafe { LocalFree(self.0) };
            }
        }
    }

    struct AllowedSids {
        entries: Vec<Vec<u8>>,
    }

    impl AllowedSids {
        #[allow(
            unsafe_code,
            reason = "queries current process token and well-known Windows SIDs"
        )]
        fn collect() -> Option<Self> {
            let mut entries = Vec::new();
            entries.push(current_user_sid()?);
            if let Some(admin) = well_known_sid(WinBuiltinAdministratorsSid) {
                entries.push(admin);
            }
            if let Some(system) = well_known_sid(WinLocalSystemSid) {
                entries.push(system);
            }
            if let Some(trusted) = trusted_installer_sid() {
                entries.push(trusted);
            }
            Some(Self { entries })
        }

        #[allow(unsafe_code, reason = "compares Win32 SIDs via EqualSid")]
        fn contains(&self, sid: PSID) -> bool {
            if sid.is_null() {
                return false;
            }
            for allowed in &self.entries {
                let allowed_ptr = allowed.as_ptr().cast_mut().cast::<c_void>();
                // SAFETY: Both `sid` and `allowed_ptr` are valid Win32 SID buffers.
                let equal = unsafe { EqualSid(sid, allowed_ptr) };
                if equal != 0 {
                    return true;
                }
            }
            false
        }
    }

    #[allow(
        unsafe_code,
        reason = "queries TokenUser SID of current process via Win32 API"
    )]
    fn current_user_sid() -> Option<Vec<u8>> {
        let mut token: HANDLE = std::ptr::null_mut();
        // SAFETY: `GetCurrentProcess` returns a pseudo-handle valid for the current process.
        let process = unsafe { GetCurrentProcess() };
        // SAFETY: `token` is a valid out pointer for `OpenProcessToken`.
        let opened = unsafe { OpenProcessToken(process, TOKEN_QUERY, &raw mut token) };
        if opened == 0 || token.is_null() {
            return None;
        }
        let mut needed: u32 = 0;
        // SAFETY: Querying buffer size with null buffer and valid `needed` pointer.
        let _ = unsafe {
            GetTokenInformation(token, TokenUser, std::ptr::null_mut(), 0, &raw mut needed)
        };
        if needed == 0 {
            // SAFETY: `token` was opened by `OpenProcessToken`.
            let _ = unsafe { windows_sys::Win32::Foundation::CloseHandle(token) };
            return None;
        }
        let mut buf = vec![0u8; usize::try_from(needed).ok()?];
        // SAFETY: `buf` has `needed` bytes for `GetTokenInformation`.
        let ok = unsafe {
            GetTokenInformation(
                token,
                TokenUser,
                buf.as_mut_ptr().cast::<c_void>(),
                needed,
                &raw mut needed,
            )
        };
        // SAFETY: `token` was opened by `OpenProcessToken`.
        let _ = unsafe { windows_sys::Win32::Foundation::CloseHandle(token) };
        if ok == 0 || buf.len() < std::mem::size_of::<TOKEN_USER>() {
            return None;
        }
        // SAFETY: `buf` has at least `size_of::<TOKEN_USER>()` bytes written by `GetTokenInformation`.
        let token_user = unsafe { buf.as_ptr().cast::<TOKEN_USER>().read_unaligned() };
        copy_sid(token_user.User.Sid)
    }

    #[allow(unsafe_code, reason = "copies a valid Win32 SID into an owned Vec<u8>")]
    fn copy_sid(sid: PSID) -> Option<Vec<u8>> {
        if sid.is_null() {
            return None;
        }
        // SAFETY: `sid` is a valid Win32 SID.
        let len = unsafe { windows_sys::Win32::Security::GetLengthSid(sid) };
        let size = usize::try_from(len).ok()?;
        let mut owned = vec![0u8; size];
        // SAFETY: `sid` has `size` readable bytes.
        let slice = unsafe { std::slice::from_raw_parts(sid.cast::<u8>(), size) };
        owned.copy_from_slice(slice);
        Some(owned)
    }

    #[allow(
        unsafe_code,
        reason = "constructs a well-known Windows SID buffer via CreateWellKnownSid"
    )]
    fn well_known_sid(kind: i32) -> Option<Vec<u8>> {
        let mut size: u32 = 68;
        let mut buf = vec![0u8; usize::try_from(size).ok()?];
        // SAFETY: `buf` is writable for `size` bytes.
        let ok = unsafe {
            CreateWellKnownSid(
                kind,
                std::ptr::null_mut(),
                buf.as_mut_ptr().cast::<c_void>(),
                &raw mut size,
            )
        };
        if ok == 0 {
            return None;
        }
        buf.truncate(usize::try_from(size).ok()?);
        Some(buf)
    }

    #[allow(
        unsafe_code,
        reason = "resolves NT SERVICE\\TrustedInstaller SID via LookupAccountNameW"
    )]
    fn trusted_installer_sid() -> Option<Vec<u8>> {
        let name: Vec<u16> = bn_catalog::text("modules", "loader.win_trusted_installer")
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let mut sid_size: u32 = 0;
        let mut domain_size: u32 = 0;
        let mut use_kind: i32 = 0;
        // SAFETY: Size query with null output buffers.
        let _ = unsafe {
            LookupAccountNameW(
                std::ptr::null(),
                name.as_ptr(),
                std::ptr::null_mut(),
                &raw mut sid_size,
                std::ptr::null_mut(),
                &raw mut domain_size,
                &raw mut use_kind,
            )
        };
        if sid_size == 0 {
            return None;
        }
        let mut sid = vec![0u8; usize::try_from(sid_size).ok()?];
        let mut domain = vec![0u16; usize::try_from(domain_size.max(1)).ok()?];
        // SAFETY: `sid` and `domain` are sized according to the size query.
        let ok = unsafe {
            LookupAccountNameW(
                std::ptr::null(),
                name.as_ptr(),
                sid.as_mut_ptr().cast::<c_void>(),
                &raw mut sid_size,
                domain.as_mut_ptr(),
                &raw mut domain_size,
                &raw mut use_kind,
            )
        };
        if ok == 0 { None } else { Some(sid) }
    }

    #[allow(
        unsafe_code,
        reason = "inspects owner SID and DACL on an open Windows file or directory handle"
    )]
    fn check_handle_acl(
        file: &File,
        allowed: &AllowedSids,
        is_dir: bool,
        archive: &str,
        path: &Path,
    ) -> Result<(), LoadRefusal> {
        let mut owner: PSID = std::ptr::null_mut();
        let mut dacl: *mut ACL = std::ptr::null_mut();
        let mut sd: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
        let handle = file.as_raw_handle().cast::<c_void>();
        // SAFETY: `handle` is an open file or directory handle; output pointers are valid.
        let status = unsafe {
            GetSecurityInfo(
                handle,
                SE_FILE_OBJECT,
                OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
                &raw mut owner,
                std::ptr::null_mut(),
                &raw mut dacl,
                std::ptr::null_mut(),
                &raw mut sd,
            )
        };
        let _owned_sd = OwnedSecurityDescriptor(sd);
        if status != ERROR_SUCCESS || !allowed.contains(owner) || dacl.is_null() {
            return Err(unsafe_perm(archive, path));
        }
        let mut info = ACL_SIZE_INFORMATION {
            AceCount: 0,
            AclBytesInUse: 0,
            AclBytesFree: 0,
        };
        let info_len = u32::try_from(std::mem::size_of::<ACL_SIZE_INFORMATION>()).unwrap_or(0);
        // SAFETY: `dacl` is non-null and `info` has `info_len` writable bytes.
        let ok = unsafe {
            GetAclInformation(
                dacl,
                (&raw mut info).cast::<c_void>(),
                info_len,
                AclSizeInformation,
            )
        };
        if ok == 0 {
            return Err(unsafe_perm(archive, path));
        }
        let disallowed = if is_dir {
            DIR_DISALLOWED_MASK
        } else {
            FILE_DISALLOWED_MASK
        };
        for index in 0..info.AceCount {
            let mut ace_ptr: *mut c_void = std::ptr::null_mut();
            // SAFETY: `index < info.AceCount` for the live `dacl`.
            let got = unsafe { GetAce(dacl, index, &raw mut ace_ptr) };
            if got == 0 || ace_ptr.is_null() {
                return Err(unsafe_perm(archive, path));
            }
            // SAFETY: `ace_ptr` points to a valid `ACE_HEADER` within `dacl`.
            let ace_type = unsafe { (*ace_ptr.cast::<ACE_HEADER>()).AceType };
            match ace_type {
                ACCESS_ALLOWED_ACE_TYPE | ACCESS_ALLOWED_CALLBACK_ACE_TYPE => {}
                1..=3 | 6..=8 | 10 | 12..=21 => continue,
                _ => return Err(unsafe_perm(archive, path)),
            }
            // SAFETY: `ACCESS_ALLOWED_ACE` and `ACCESS_ALLOWED_CALLBACK_ACE` share `(Header, Mask, SidStart)`.
            let mask = unsafe { (*(ace_ptr.cast::<ACCESS_ALLOWED_ACE>())).Mask };
            if (mask & disallowed) == 0 {
                continue;
            }
            // SAFETY: `SidStart` is the inline SID inside `ACCESS_ALLOWED_ACE`.
            let sid_ptr = unsafe {
                (&raw const (*(ace_ptr.cast::<ACCESS_ALLOWED_ACE>())).SidStart)
                    .cast_mut()
                    .cast::<c_void>()
            };
            if !allowed.contains(sid_ptr) {
                return Err(unsafe_perm(archive, path));
            }
        }
        Ok(())
    }

    pub(crate) fn verify_and_prepare(
        root: &Path,
        arch_dir: &Path,
        candidate: &Path,
        archive: &str,
    ) -> Result<PreparedFile, LoadRefusal> {
        let allowed = AllowedSids::collect().ok_or_else(|| unsafe_perm(archive, candidate))?;
        let mut held = Vec::with_capacity(3);
        for dir in [root, arch_dir] {
            let dir_handle = OpenOptions::new()
                .read(true)
                .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
                .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
                .open(dir)
                .map_err(|_| not_regular(archive, dir))?;
            let meta = dir_handle
                .metadata()
                .map_err(|_| not_regular(archive, dir))?;
            if (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0 {
                return Err(symlink_refusal(archive, dir));
            }
            if !meta.is_dir() {
                return Err(not_regular(archive, dir));
            }
            check_handle_acl(&dir_handle, &allowed, true, archive, dir)?;
            held.push(dir_handle);
        }

        let mut file = OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(candidate)
            .map_err(|error| LoadRefusal::OpenFailed {
                archive: archive.to_owned(),
                path: candidate.to_owned(),
                detail: error.to_string(),
            })?;
        let meta = file.metadata().map_err(|error| LoadRefusal::OpenFailed {
            archive: archive.to_owned(),
            path: candidate.to_owned(),
            detail: error.to_string(),
        })?;
        if (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0 {
            return Err(symlink_refusal(archive, candidate));
        }
        if !meta.is_file() {
            return Err(not_regular(archive, candidate));
        }
        check_handle_acl(&file, &allowed, false, archive, candidate)?;
        let bytes = read_bounded(&mut file, archive, candidate)?;
        held.push(file);
        Ok(PreparedFile { bytes, _held: held })
    }

    #[allow(
        unsafe_code,
        reason = "loads a verified DLL with LoadLibraryExW while holding non-write-shared handles"
    )]
    pub(crate) fn open_library(
        candidate: &Path,
        archive: &str,
        prepared: PreparedFile,
    ) -> Result<NativeLibrary, LoadRefusal> {
        let wide: Vec<u16> = candidate
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        // SAFETY: `wide` is a NUL-terminated absolute UTF-16 path pinned by `prepared`.
        let handle = unsafe {
            LoadLibraryExW(
                wide.as_ptr(),
                std::ptr::null_mut(),
                LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32,
            )
        };
        drop(prepared);
        if handle.is_null() {
            let error = std::io::Error::last_os_error();
            return Err(LoadRefusal::OpenFailed {
                archive: archive.to_owned(),
                path: candidate.to_owned(),
                detail: error.to_string(),
            });
        }
        Ok(NativeLibrary { handle })
    }

    impl NativeLibrary {
        #[allow(
            unsafe_code,
            reason = "resolves an exported symbol from a live LoadLibraryExW handle"
        )]
        pub(crate) fn lookup(&self, symbol: &str) -> Option<SymbolPtr> {
            let cname = CString::new(symbol).ok()?;
            // SAFETY: `self.handle` is a valid never-unloaded DLL handle and `cname` is NUL-terminated.
            let proc = unsafe { GetProcAddress(self.handle, cname.as_ptr().cast::<u8>()) }?;
            let addr = proc as usize;
            Some(SymbolPtr(std::ptr::with_exposed_provenance(addr)))
        }
    }
}

pub(crate) use platform::{open_library, verify_and_prepare};

#[allow(
    unsafe_code,
    reason = "reads bn_library_info static exported by a verified shared object"
)]
pub(crate) fn read_library_info(ptr: SymbolPtr) -> bn_library_info {
    // SAFETY: `ptr` was resolved from `bn_<lib>_library_info` inside a verified
    // never-unloaded shared object matching `bn_library_info`'s `#[repr(C)]` layout.
    unsafe { ptr.0.cast::<bn_library_info>().read_unaligned() }
}

/// Calls a dynamically resolved symbol with ABI-0 arguments and result shape.
///
/// # Safety
///
/// `ptr` must point to a live `extern "C"` function whose C ABI signature
/// matches `(ctx: *const bn_ctx, ...args, ...out_slots) -> ret` as described by
/// `args` and `result`, and any pointer inside `args` must stay valid for the
/// duration of the call.
///
/// # Errors
///
/// Returns `Failure` when the callee returns a non-zero error status or the
/// argument shape cannot be dispatched.
#[allow(
    unsafe_code,
    reason = "invokes an extern C function pointer verified by the caller's binding hash"
)]
pub unsafe fn call_symbol(
    ptr: SymbolPtr,
    ctx: &bn_ctx,
    args: &[bn_abi::thunk::Argument],
    result: bn_abi::thunk::ResultShape,
) -> Result<bn_abi::thunk::Value, Failure> {
    let ctx_ptr = std::ptr::from_ref(ctx);
    crate::dispatch::invoke_thunk(args, result, |plan, flat, ret| {
        // SAFETY: caller upholds `call_symbol`'s signature and pointer validity contract.
        unsafe { invoke_plan(plan, ptr, ctx_ptr, flat, ret) }
    })
}

macro_rules! invoke_exact {
    ($ptr:expr, $ctx:expr, $ret:expr, ( $( ($arg_ty:ty, $arg_val:expr) ),* )) => {{
        match $ret {
            FlatRet::Void => {
                let func: unsafe extern "C" fn(*const bn_ctx, $( $arg_ty ),*) = {
                    // SAFETY: caller verified symbol signature matches these exact C ABI parameter and return types.
                    unsafe { std::mem::transmute($ptr.0) }
                };
                // SAFETY: `ctx` is live for the call and arguments match the verified descriptor signature.
                unsafe { func($ctx, $( $arg_val ),*) };
                Ok(FlatRetValue::Void)
            }
            FlatRet::I32 => {
                let func: unsafe extern "C" fn(*const bn_ctx, $( $arg_ty ),*) -> i32 = {
                    // SAFETY: caller verified symbol signature matches these exact C ABI parameter and return types.
                    unsafe { std::mem::transmute($ptr.0) }
                };
                // SAFETY: `ctx` is live for the call and arguments match the verified descriptor signature.
                Ok(FlatRetValue::I32(unsafe { func($ctx, $( $arg_val ),*) }))
            }
            FlatRet::I64 => {
                let func: unsafe extern "C" fn(*const bn_ctx, $( $arg_ty ),*) -> i64 = {
                    // SAFETY: caller verified symbol signature matches these exact C ABI parameter and return types.
                    unsafe { std::mem::transmute($ptr.0) }
                };
                // SAFETY: `ctx` is live for the call and arguments match the verified descriptor signature.
                Ok(FlatRetValue::I64(unsafe { func($ctx, $( $arg_val ),*) }))
            }
            FlatRet::U64 => {
                let func: unsafe extern "C" fn(*const bn_ctx, $( $arg_ty ),*) -> u64 = {
                    // SAFETY: caller verified symbol signature matches these exact C ABI parameter and return types.
                    unsafe { std::mem::transmute($ptr.0) }
                };
                // SAFETY: `ctx` is live for the call and arguments match the verified descriptor signature.
                Ok(FlatRetValue::U64(unsafe { func($ctx, $( $arg_val ),*) }))
            }
            FlatRet::F64 => {
                let func: unsafe extern "C" fn(*const bn_ctx, $( $arg_ty ),*) -> f64 = {
                    // SAFETY: caller verified symbol signature matches these exact C ABI parameter and return types.
                    unsafe { std::mem::transmute($ptr.0) }
                };
                // SAFETY: `ctx` is live for the call and arguments match the verified descriptor signature.
                Ok(FlatRetValue::F64(unsafe { func($ctx, $( $arg_val ),*) }))
            }
            FlatRet::Ptr => {
                let func: unsafe extern "C" fn(*const bn_ctx, $( $arg_ty ),*) -> *mut c_char = {
                    // SAFETY: caller verified symbol signature matches these exact C ABI parameter and return types.
                    unsafe { std::mem::transmute($ptr.0) }
                };
                // SAFETY: `ctx` is live for the call and arguments match the verified descriptor signature.
                Ok(FlatRetValue::Ptr(unsafe { func($ctx, $( $arg_val ),*) }))
            }
        }
    }};
}

fn flat_i32(args: &[FlatArg], idx: usize) -> Result<i32, Failure> {
    match args.get(idx) {
        Some(FlatArg::I32(v)) => Ok(*v),
        _ => Err(Failure {
            status: ERR_UNSUPPORTED_SIGNATURE,
        }),
    }
}

fn flat_u64(args: &[FlatArg], idx: usize) -> Result<u64, Failure> {
    match args.get(idx) {
        Some(FlatArg::U64(v)) => Ok(*v),
        _ => Err(Failure {
            status: ERR_UNSUPPORTED_SIGNATURE,
        }),
    }
}

fn flat_f64(args: &[FlatArg], idx: usize) -> Result<f64, Failure> {
    match args.get(idx) {
        Some(FlatArg::F64(v)) => Ok(*v),
        _ => Err(Failure {
            status: ERR_UNSUPPORTED_SIGNATURE,
        }),
    }
}

macro_rules! dispatch_arm {
    (@ty i) => { i32 };
    (@ty u) => { u64 };
    (@ty f) => { f64 };
    (@val i, $args:expr, $idx:expr) => { flat_i32($args, $idx)? };
    (@val u, $args:expr, $idx:expr) => { flat_u64($args, $idx)? };
    (@val f, $args:expr, $idx:expr) => { flat_f64($args, $idx)? };
    ($ptr:expr, $ctx:expr, $ret:expr, $args:expr, []) => {
        invoke_exact!($ptr, $ctx, $ret, ())
    };
    ($ptr:expr, $ctx:expr, $ret:expr, $args:expr, [$t0:tt]) => {
        invoke_exact!($ptr, $ctx, $ret, ((dispatch_arm!(@ty $t0), dispatch_arm!(@val $t0, $args, 0))))
    };
    ($ptr:expr, $ctx:expr, $ret:expr, $args:expr, [$t0:tt, $t1:tt]) => {
        invoke_exact!($ptr, $ctx, $ret, (
            (dispatch_arm!(@ty $t0), dispatch_arm!(@val $t0, $args, 0)),
            (dispatch_arm!(@ty $t1), dispatch_arm!(@val $t1, $args, 1))
        ))
    };
    ($ptr:expr, $ctx:expr, $ret:expr, $args:expr, [$t0:tt, $t1:tt, $t2:tt]) => {
        invoke_exact!($ptr, $ctx, $ret, (
            (dispatch_arm!(@ty $t0), dispatch_arm!(@val $t0, $args, 0)),
            (dispatch_arm!(@ty $t1), dispatch_arm!(@val $t1, $args, 1)),
            (dispatch_arm!(@ty $t2), dispatch_arm!(@val $t2, $args, 2))
        ))
    };
    ($ptr:expr, $ctx:expr, $ret:expr, $args:expr, [$t0:tt, $t1:tt, $t2:tt, $t3:tt]) => {
        invoke_exact!($ptr, $ctx, $ret, (
            (dispatch_arm!(@ty $t0), dispatch_arm!(@val $t0, $args, 0)),
            (dispatch_arm!(@ty $t1), dispatch_arm!(@val $t1, $args, 1)),
            (dispatch_arm!(@ty $t2), dispatch_arm!(@val $t2, $args, 2)),
            (dispatch_arm!(@ty $t3), dispatch_arm!(@val $t3, $args, 3))
        ))
    };
    ($ptr:expr, $ctx:expr, $ret:expr, $args:expr, [$t0:tt, $t1:tt, $t2:tt, $t3:tt, $t4:tt]) => {
        invoke_exact!($ptr, $ctx, $ret, (
            (dispatch_arm!(@ty $t0), dispatch_arm!(@val $t0, $args, 0)),
            (dispatch_arm!(@ty $t1), dispatch_arm!(@val $t1, $args, 1)),
            (dispatch_arm!(@ty $t2), dispatch_arm!(@val $t2, $args, 2)),
            (dispatch_arm!(@ty $t3), dispatch_arm!(@val $t3, $args, 3)),
            (dispatch_arm!(@ty $t4), dispatch_arm!(@val $t4, $args, 4))
        ))
    };
    ($ptr:expr, $ctx:expr, $ret:expr, $args:expr, [$t0:tt, $t1:tt, $t2:tt, $t3:tt, $t4:tt, $t5:tt]) => {
        invoke_exact!($ptr, $ctx, $ret, (
            (dispatch_arm!(@ty $t0), dispatch_arm!(@val $t0, $args, 0)),
            (dispatch_arm!(@ty $t1), dispatch_arm!(@val $t1, $args, 1)),
            (dispatch_arm!(@ty $t2), dispatch_arm!(@val $t2, $args, 2)),
            (dispatch_arm!(@ty $t3), dispatch_arm!(@val $t3, $args, 3)),
            (dispatch_arm!(@ty $t4), dispatch_arm!(@val $t4, $args, 4)),
            (dispatch_arm!(@ty $t5), dispatch_arm!(@val $t5, $args, 5))
        ))
    };
    ($ptr:expr, $ctx:expr, $ret:expr, $args:expr, [$t0:tt, $t1:tt, $t2:tt, $t3:tt, $t4:tt, $t5:tt, $t6:tt]) => {
        invoke_exact!($ptr, $ctx, $ret, (
            (dispatch_arm!(@ty $t0), dispatch_arm!(@val $t0, $args, 0)),
            (dispatch_arm!(@ty $t1), dispatch_arm!(@val $t1, $args, 1)),
            (dispatch_arm!(@ty $t2), dispatch_arm!(@val $t2, $args, 2)),
            (dispatch_arm!(@ty $t3), dispatch_arm!(@val $t3, $args, 3)),
            (dispatch_arm!(@ty $t4), dispatch_arm!(@val $t4, $args, 4)),
            (dispatch_arm!(@ty $t5), dispatch_arm!(@val $t5, $args, 5)),
            (dispatch_arm!(@ty $t6), dispatch_arm!(@val $t6, $args, 6))
        ))
    };
    ($ptr:expr, $ctx:expr, $ret:expr, $args:expr, [$t0:tt, $t1:tt, $t2:tt, $t3:tt, $t4:tt, $t5:tt, $t6:tt, $t7:tt]) => {
        invoke_exact!($ptr, $ctx, $ret, (
            (dispatch_arm!(@ty $t0), dispatch_arm!(@val $t0, $args, 0)),
            (dispatch_arm!(@ty $t1), dispatch_arm!(@val $t1, $args, 1)),
            (dispatch_arm!(@ty $t2), dispatch_arm!(@val $t2, $args, 2)),
            (dispatch_arm!(@ty $t3), dispatch_arm!(@val $t3, $args, 3)),
            (dispatch_arm!(@ty $t4), dispatch_arm!(@val $t4, $args, 4)),
            (dispatch_arm!(@ty $t5), dispatch_arm!(@val $t5, $args, 5)),
            (dispatch_arm!(@ty $t6), dispatch_arm!(@val $t6, $args, 6)),
            (dispatch_arm!(@ty $t7), dispatch_arm!(@val $t7, $args, 7))
        ))
    };
    ($ptr:expr, $ctx:expr, $ret:expr, $args:expr, [$t0:tt, $t1:tt, $t2:tt, $t3:tt, $t4:tt, $t5:tt, $t6:tt, $t7:tt, $t8:tt]) => {
        invoke_exact!($ptr, $ctx, $ret, (
            (dispatch_arm!(@ty $t0), dispatch_arm!(@val $t0, $args, 0)),
            (dispatch_arm!(@ty $t1), dispatch_arm!(@val $t1, $args, 1)),
            (dispatch_arm!(@ty $t2), dispatch_arm!(@val $t2, $args, 2)),
            (dispatch_arm!(@ty $t3), dispatch_arm!(@val $t3, $args, 3)),
            (dispatch_arm!(@ty $t4), dispatch_arm!(@val $t4, $args, 4)),
            (dispatch_arm!(@ty $t5), dispatch_arm!(@val $t5, $args, 5)),
            (dispatch_arm!(@ty $t6), dispatch_arm!(@val $t6, $args, 6)),
            (dispatch_arm!(@ty $t7), dispatch_arm!(@val $t7, $args, 7)),
            (dispatch_arm!(@ty $t8), dispatch_arm!(@val $t8, $args, 8))
        ))
    };
    ($ptr:expr, $ctx:expr, $ret:expr, $args:expr, [$t0:tt, $t1:tt, $t2:tt, $t3:tt, $t4:tt, $t5:tt, $t6:tt, $t7:tt, $t8:tt, $t9:tt, $t10:tt, $t11:tt, $t12:tt, $t13:tt, $t14:tt, $t15:tt, $t16:tt, $t17:tt, $t18:tt]) => {
        invoke_exact!($ptr, $ctx, $ret, (
            (dispatch_arm!(@ty $t0), dispatch_arm!(@val $t0, $args, 0)),
            (dispatch_arm!(@ty $t1), dispatch_arm!(@val $t1, $args, 1)),
            (dispatch_arm!(@ty $t2), dispatch_arm!(@val $t2, $args, 2)),
            (dispatch_arm!(@ty $t3), dispatch_arm!(@val $t3, $args, 3)),
            (dispatch_arm!(@ty $t4), dispatch_arm!(@val $t4, $args, 4)),
            (dispatch_arm!(@ty $t5), dispatch_arm!(@val $t5, $args, 5)),
            (dispatch_arm!(@ty $t6), dispatch_arm!(@val $t6, $args, 6)),
            (dispatch_arm!(@ty $t7), dispatch_arm!(@val $t7, $args, 7)),
            (dispatch_arm!(@ty $t8), dispatch_arm!(@val $t8, $args, 8)),
            (dispatch_arm!(@ty $t9), dispatch_arm!(@val $t9, $args, 9)),
            (dispatch_arm!(@ty $t10), dispatch_arm!(@val $t10, $args, 10)),
            (dispatch_arm!(@ty $t11), dispatch_arm!(@val $t11, $args, 11)),
            (dispatch_arm!(@ty $t12), dispatch_arm!(@val $t12, $args, 12)),
            (dispatch_arm!(@ty $t13), dispatch_arm!(@val $t13, $args, 13)),
            (dispatch_arm!(@ty $t14), dispatch_arm!(@val $t14, $args, 14)),
            (dispatch_arm!(@ty $t15), dispatch_arm!(@val $t15, $args, 15)),
            (dispatch_arm!(@ty $t16), dispatch_arm!(@val $t16, $args, 16)),
            (dispatch_arm!(@ty $t17), dispatch_arm!(@val $t17, $args, 17)),
            (dispatch_arm!(@ty $t18), dispatch_arm!(@val $t18, $args, 18))
        ))
    };
}

#[allow(
    unsafe_code,
    clippy::too_many_lines,
    reason = "exhaustive exact-signature C ABI dispatch over DispatchPlan"
)]
unsafe fn invoke_plan(
    plan: DispatchPlan,
    ptr: SymbolPtr,
    ctx: *const bn_ctx,
    args: &[FlatArg],
    ret: FlatRet,
) -> Result<FlatRetValue, Failure> {
    use DispatchPlan as P;
    match plan {
        P::A0 => dispatch_arm!(ptr, ctx, ret, args, []),
        P::A1I => dispatch_arm!(ptr, ctx, ret, args, [i]),
        P::A1U => dispatch_arm!(ptr, ctx, ret, args, [u]),
        P::A1F => dispatch_arm!(ptr, ctx, ret, args, [f]),

        P::A2II => dispatch_arm!(ptr, ctx, ret, args, [i, i]),
        P::A2IU => dispatch_arm!(ptr, ctx, ret, args, [i, u]),
        P::A2IF => dispatch_arm!(ptr, ctx, ret, args, [i, f]),
        P::A2UI => dispatch_arm!(ptr, ctx, ret, args, [u, i]),
        P::A2UU => dispatch_arm!(ptr, ctx, ret, args, [u, u]),
        P::A2UF => dispatch_arm!(ptr, ctx, ret, args, [u, f]),
        P::A2FI => dispatch_arm!(ptr, ctx, ret, args, [f, i]),
        P::A2FU => dispatch_arm!(ptr, ctx, ret, args, [f, u]),
        P::A2FF => dispatch_arm!(ptr, ctx, ret, args, [f, f]),

        P::A3III => dispatch_arm!(ptr, ctx, ret, args, [i, i, i]),
        P::A3IIU => dispatch_arm!(ptr, ctx, ret, args, [i, i, u]),
        P::A3IIF => dispatch_arm!(ptr, ctx, ret, args, [i, i, f]),
        P::A3IUI => dispatch_arm!(ptr, ctx, ret, args, [i, u, i]),
        P::A3IUU => dispatch_arm!(ptr, ctx, ret, args, [i, u, u]),
        P::A3IUF => dispatch_arm!(ptr, ctx, ret, args, [i, u, f]),
        P::A3IFI => dispatch_arm!(ptr, ctx, ret, args, [i, f, i]),
        P::A3IFU => dispatch_arm!(ptr, ctx, ret, args, [i, f, u]),
        P::A3IFF => dispatch_arm!(ptr, ctx, ret, args, [i, f, f]),
        P::A3UII => dispatch_arm!(ptr, ctx, ret, args, [u, i, i]),
        P::A3UIU => dispatch_arm!(ptr, ctx, ret, args, [u, i, u]),
        P::A3UIF => dispatch_arm!(ptr, ctx, ret, args, [u, i, f]),
        P::A3UUI => dispatch_arm!(ptr, ctx, ret, args, [u, u, i]),
        P::A3UUU => dispatch_arm!(ptr, ctx, ret, args, [u, u, u]),
        P::A3UUF => dispatch_arm!(ptr, ctx, ret, args, [u, u, f]),
        P::A3UFI => dispatch_arm!(ptr, ctx, ret, args, [u, f, i]),
        P::A3UFU => dispatch_arm!(ptr, ctx, ret, args, [u, f, u]),
        P::A3UFF => dispatch_arm!(ptr, ctx, ret, args, [u, f, f]),
        P::A3FII => dispatch_arm!(ptr, ctx, ret, args, [f, i, i]),
        P::A3FIU => dispatch_arm!(ptr, ctx, ret, args, [f, i, u]),
        P::A3FIF => dispatch_arm!(ptr, ctx, ret, args, [f, i, f]),
        P::A3FUI => dispatch_arm!(ptr, ctx, ret, args, [f, u, i]),
        P::A3FUU => dispatch_arm!(ptr, ctx, ret, args, [f, u, u]),
        P::A3FUF => dispatch_arm!(ptr, ctx, ret, args, [f, u, f]),
        P::A3FFI => dispatch_arm!(ptr, ctx, ret, args, [f, f, i]),
        P::A3FFU => dispatch_arm!(ptr, ctx, ret, args, [f, f, u]),
        P::A3FFF => dispatch_arm!(ptr, ctx, ret, args, [f, f, f]),

        P::A4UIIU => dispatch_arm!(ptr, ctx, ret, args, [u, i, i, u]),
        P::A4UIIF => dispatch_arm!(ptr, ctx, ret, args, [u, i, i, f]),
        P::A4UIII => dispatch_arm!(ptr, ctx, ret, args, [u, i, i, i]),
        P::A4UUII => dispatch_arm!(ptr, ctx, ret, args, [u, u, i, i]),
        P::A4UIUU => dispatch_arm!(ptr, ctx, ret, args, [u, i, u, u]),
        P::A4UUUU => dispatch_arm!(ptr, ctx, ret, args, [u, u, u, u]),
        P::A4UUIU => dispatch_arm!(ptr, ctx, ret, args, [u, u, i, u]),
        P::A4UUFU => dispatch_arm!(ptr, ctx, ret, args, [u, u, f, u]),
        P::A4UFUU => dispatch_arm!(ptr, ctx, ret, args, [u, f, u, u]),
        P::A4IUUU => dispatch_arm!(ptr, ctx, ret, args, [i, u, u, u]),
        P::A4FFFU => dispatch_arm!(ptr, ctx, ret, args, [f, f, f, u]),
        P::A4UIFU => dispatch_arm!(ptr, ctx, ret, args, [u, i, f, u]),
        P::A4FUUU => dispatch_arm!(ptr, ctx, ret, args, [f, u, u, u]),
        P::A4UIUI => dispatch_arm!(ptr, ctx, ret, args, [u, i, u, i]),
        P::A4IIUU => dispatch_arm!(ptr, ctx, ret, args, [i, i, u, u]),
        P::A4IIIU => dispatch_arm!(ptr, ctx, ret, args, [i, i, i, u]),

        P::A5UUUII => dispatch_arm!(ptr, ctx, ret, args, [u, u, u, i, i]),
        P::A5UIUUU => dispatch_arm!(ptr, ctx, ret, args, [u, i, u, u, u]),
        P::A5UUUUU => dispatch_arm!(ptr, ctx, ret, args, [u, u, u, u, u]),
        P::A5UIIUU => dispatch_arm!(ptr, ctx, ret, args, [u, i, i, u, u]),
        P::A5UUIIU => dispatch_arm!(ptr, ctx, ret, args, [u, u, i, i, u]),
        P::A5UUUIU => dispatch_arm!(ptr, ctx, ret, args, [u, u, u, i, u]),
        P::A5UUIUU => dispatch_arm!(ptr, ctx, ret, args, [u, u, i, u, u]),
        P::A5UIIFU => dispatch_arm!(ptr, ctx, ret, args, [u, i, i, f, u]),
        P::A5UUFUU => dispatch_arm!(ptr, ctx, ret, args, [u, u, f, u, u]),
        P::A5IUIUU => dispatch_arm!(ptr, ctx, ret, args, [i, u, i, u, u]),
        P::A5UUUUI => dispatch_arm!(ptr, ctx, ret, args, [u, u, u, u, i]),
        P::A5FFUUU => dispatch_arm!(ptr, ctx, ret, args, [f, f, u, u, u]),
        P::A5IUUUU => dispatch_arm!(ptr, ctx, ret, args, [i, u, u, u, u]),
        P::A5FUUUU => dispatch_arm!(ptr, ctx, ret, args, [f, u, u, u, u]),
        P::A5UIIUI => dispatch_arm!(ptr, ctx, ret, args, [u, i, i, u, i]),
        P::A5UIIIU => dispatch_arm!(ptr, ctx, ret, args, [u, i, i, i, u]),
        P::A5IIIIU => dispatch_arm!(ptr, ctx, ret, args, [i, i, i, i, u]),

        P::A6UUUUUI => dispatch_arm!(ptr, ctx, ret, args, [u, u, u, u, u, i]),
        P::A6UIIIIU => dispatch_arm!(ptr, ctx, ret, args, [u, i, i, i, i, u]),
        P::A6UUUIIU => dispatch_arm!(ptr, ctx, ret, args, [u, u, u, i, i, u]),
        P::A6UIIUII => dispatch_arm!(ptr, ctx, ret, args, [u, i, i, u, i, i]),
        P::A6UUUUUU => dispatch_arm!(ptr, ctx, ret, args, [u, u, u, u, u, u]),
        P::A6UUUUIU => dispatch_arm!(ptr, ctx, ret, args, [u, u, u, u, i, u]),
        P::A6UUUIUU => dispatch_arm!(ptr, ctx, ret, args, [u, u, u, i, u, u]),
        P::A6UUFIIU => dispatch_arm!(ptr, ctx, ret, args, [u, u, f, i, i, u]),
        P::A6UUIIUU => dispatch_arm!(ptr, ctx, ret, args, [u, u, i, i, u, u]),
        P::A6UUIFUU => dispatch_arm!(ptr, ctx, ret, args, [u, u, i, f, u, u]),
        P::A6UIIFUU => dispatch_arm!(ptr, ctx, ret, args, [u, i, i, f, u, u]),
        P::A6UUIIIU => dispatch_arm!(ptr, ctx, ret, args, [u, u, i, i, i, u]),
        P::A6UUIUIU => dispatch_arm!(ptr, ctx, ret, args, [u, u, i, u, i, u]),
        P::A6IIIIIU => dispatch_arm!(ptr, ctx, ret, args, [i, i, i, i, i, u]),

        P::A7UUUUUIU => dispatch_arm!(ptr, ctx, ret, args, [u, u, u, u, u, i, u]),
        P::A7UUUUUUI => dispatch_arm!(ptr, ctx, ret, args, [u, u, u, u, u, u, i]),
        P::A7UIIUIIU => dispatch_arm!(ptr, ctx, ret, args, [u, i, i, u, i, i, u]),
        P::A7UUUUUUU => dispatch_arm!(ptr, ctx, ret, args, [u, u, u, u, u, u, u]),
        P::A7UUUIIUU => dispatch_arm!(ptr, ctx, ret, args, [u, u, u, i, i, u, u]),
        P::A7UUIUUII => dispatch_arm!(ptr, ctx, ret, args, [u, u, i, u, u, i, i]),
        P::A7UUUUIIU => dispatch_arm!(ptr, ctx, ret, args, [u, u, u, u, i, i, u]),
        P::A7UIIUUII => dispatch_arm!(ptr, ctx, ret, args, [u, i, i, u, u, i, i]),

        P::A8UUUUUUUI => dispatch_arm!(ptr, ctx, ret, args, [u, u, u, u, u, u, u, i]),
        P::A8UUUUUUIU => dispatch_arm!(ptr, ctx, ret, args, [u, u, u, u, u, u, i, u]),
        P::A8UUIIUIIU => dispatch_arm!(ptr, ctx, ret, args, [u, u, i, i, u, i, i, u]),
        P::A8UUUUUUUU => dispatch_arm!(ptr, ctx, ret, args, [u, u, u, u, u, u, u, u]),
        P::A8UIIUIIUU => dispatch_arm!(ptr, ctx, ret, args, [u, i, i, u, i, i, u, u]),
        P::A8UUUIIUII => dispatch_arm!(ptr, ctx, ret, args, [u, u, u, i, i, u, i, i]),

        P::A9UUUUUIIIU => dispatch_arm!(ptr, ctx, ret, args, [u, u, u, u, u, i, i, i, u]),
        P::A19IIIIIIIIIIIIIIIIIIU => dispatch_arm!(
            ptr,
            ctx,
            ret,
            args,
            [i, i, i, i, i, i, i, i, i, i, i, i, i, i, i, i, i, i, u]
        ),
    }
}

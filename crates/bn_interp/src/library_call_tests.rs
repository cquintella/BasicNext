// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

use super::LibraryCall;
use crate::HostEnv;
use bn_rt::policy::{POLICY_CONSOLE, POLICY_FILESYSTEM};

#[test]
fn a_narrowed_policy_keeps_console_bytes_and_refuses_files() {
    let host = HostEnv::system(Vec::new()).without_filesystem();
    let policy = host.policy().clone();
    assert!(policy.allows(POLICY_CONSOLE));
    assert!(!policy.allows(POLICY_FILESYSTEM));
    let mut output = Vec::new();
    {
        let mut call = LibraryCall::new(&mut output, policy, 1_700_000_000_000);
        call.set_owner(crate::LibraryOwner::from(&b"bn_test"[..]));
        call.console(b"hi").expect("console write");
        assert!(call.allows("Console"));
        assert!(!call.allows("FileSystem"));
        assert!(!call.allows("Other"));
        assert!(
            call.open_append(std::path::Path::new("denied.log"))
                .is_err()
        );
        assert_eq!(call.timestamp_ms(), 1_700_000_000_000);

        let missing = std::env::temp_dir()
            .join(format!("bn-libcall-missing-{}", std::process::id()))
            .join("nested.log");
        let missing_c = std::ffi::CString::new(missing.to_string_lossy().as_bytes()).expect("cstr");
        let open_status = call.with_context(|ctx| call_file_open_append(ctx, &missing_c));
        assert_ne!(open_status, bn_abi::BN_OK);
        assert_eq!(
            bn_abi::io_error_from_host_status(open_status, std::io::ErrorKind::Other).kind(),
            std::io::ErrorKind::PermissionDenied
        );
    }
    {
        let allowed_policy = HostEnv::system(Vec::new()).policy().clone();
        let mut call = LibraryCall::new(&mut output, allowed_policy, 1_700_000_000_000);
        call.set_owner(crate::LibraryOwner::from(&b"bn_test"[..]));
        let missing = std::env::temp_dir()
            .join(format!("bn-libcall-notfound-{}", std::process::id()))
            .join("nested.log");
        let missing_c = std::ffi::CString::new(missing.to_string_lossy().as_bytes()).expect("cstr");
        let open_status = call.with_context(|ctx| call_file_open_append(ctx, &missing_c));
        assert_ne!(open_status, bn_abi::BN_OK);
        assert_eq!(
            bn_abi::io_error_from_host_status(open_status, std::io::ErrorKind::PermissionDenied)
                .kind(),
            std::io::ErrorKind::NotFound
        );
    }
    {
        let mut call = LibraryCall::new(&mut output, host.policy().clone(), 1_700_000_000_000);
        call.set_owner(crate::LibraryOwner::from(&b"bn_test"[..]));

        let mut outcome = 0;
        let args = [42u64];
        call.with_context(|ctx| {
            outcome = call_invoke(ctx, 101, &args);
        });
        assert_eq!(outcome, bn_rt::host_table_abi::HOST_REFUSED);

        let received = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
        let rec = std::sync::Arc::clone(&received);
        call.set_invoker(move |callback, arguments| {
            rec.store(callback + arguments[0], std::sync::atomic::Ordering::SeqCst);
            bn_abi::BN_OK
        });
        call.with_context(|ctx| {
            outcome = call_invoke(ctx, 101, &args);
        });
        assert_eq!(outcome, bn_abi::BN_OK);
        assert_eq!(received.load(std::sync::atomic::Ordering::SeqCst), 143);
    }
    assert_eq!(output, b"hi");
}

#[test]
fn reentrant_invoke_can_call_host_without_aliasing() {
    let host = HostEnv::system(Vec::new());
    let policy = host.policy().clone();
    let mut output = Vec::new();
    {
        let mut call = LibraryCall::new(&mut output, policy, 1_700_000_000_000);
        call.set_owner(crate::LibraryOwner::from(&b"bn_test"[..]));
        let mut ctx_ptr: *const bn_abi::bn_ctx = std::ptr::null();
        call.with_context(|ctx| {
            ctx_ptr = std::ptr::from_ref(ctx);
        });
        call.set_invoker(move |_callback, _arguments| {
            // Reentrantly call console_write on the same host_context while invoke is active.
            call_console_write(ctx_ptr, b"reentrant")
        });
        let mut outcome = 0;
        call.with_context(|ctx| {
            outcome = call_invoke(ctx, 1, &[]);
        });
        assert_eq!(outcome, bn_abi::BN_OK);
    }
    assert_eq!(output, b"reentrant");
}

#[allow(
    unsafe_code,
    reason = "test helper invokes console_write through C ABI table"
)]
fn call_console_write(ctx: *const bn_abi::bn_ctx, bytes: &[u8]) -> i32 {
    // SAFETY: `ctx` is a valid `bn_ctx` from `with_context`.
    let host = unsafe { (*ctx).host };
    // SAFETY: `host` is a valid `bn_host_v1` published by `LibraryCall`.
    let func = unsafe { (*host).console_write };
    // SAFETY: `ctx` is a valid `bn_ctx` from `with_context`.
    let host_context = unsafe { (*ctx).host_context };
    func(
        host_context,
        bytes.as_ptr(),
        i64::try_from(bytes.len()).expect("len"),
    )
}

#[allow(unsafe_code, reason = "test helper invokes through C ABI table")]
fn call_invoke(ctx: &bn_abi::bn_ctx, callback: u64, args: &[u64]) -> i32 {
    // SAFETY: `ctx` is a valid `bn_ctx` from `with_context`.
    unsafe {
        let func = (*ctx.host).invoke;
        func(
            ctx.host_context,
            callback,
            args.as_ptr(),
            i64::try_from(args.len()).expect("len"),
        )
    }
}

#[allow(
    unsafe_code,
    reason = "test helper invokes file_open_append through C ABI table"
)]
fn call_file_open_append(ctx: &bn_abi::bn_ctx, path: &std::ffi::CString) -> i32 {
    let mut handle = 0u64;
    // SAFETY: `ctx` is a valid `bn_ctx` from `with_context`.
    let func = unsafe { (*ctx.host).file_open_append };
    func(ctx.host_context, path.as_ptr(), &raw mut handle)
}

#[allow(
    unsafe_code,
    reason = "tests interpreter LibraryCall ARC host slots across the C ABI"
)]
#[test]
fn library_call_arc_services_destroy_payload_once_and_refuse_invalid_class_or_dead_handle() {
    use std::sync::atomic::{AtomicUsize, Ordering};

    extern "C" fn count_destroy(payload: *mut std::ffi::c_void) {
        if !payload.is_null() {
            // SAFETY: `payload` points to the test's `AtomicUsize` counter alive until test exit.
            let counter = unsafe { &*payload.cast::<AtomicUsize>() };
            counter.fetch_add(1, Ordering::AcqRel);
        }
    }

    let mut out = Vec::new();
    let mut arc = bn_rt::arc::ArcCore::new();
    let mut call = LibraryCall::new(&mut out, bn_rt::Policy::unrestricted(), 0);
    call.set_owner(crate::LibraryOwner::from(&b"bn_test"[..]));
    call.set_arc(&mut arc);

    let destroyed = AtomicUsize::new(0);
    let payload = std::ptr::from_ref(&destroyed)
        .cast_mut()
        .cast::<std::ffi::c_void>();

    call.with_context(|ctx| {
        // SAFETY: `ctx.host` is published by `LibraryCall::with_context`.
        let table = unsafe { *ctx.host };
        assert_eq!(
            (table.arc_register)(
                ctx.host_context,
                std::ptr::null(),
                payload,
                Some(count_destroy)
            ),
            0,
            "null class must be refused"
        );
        assert_eq!(
            (table.arc_register)(ctx.host_context, c"".as_ptr(), payload, Some(count_destroy)),
            0,
            "empty class must be refused"
        );
        let handle = (table.arc_register)(
            ctx.host_context,
            c"Test.Box".as_ptr(),
            payload,
            Some(count_destroy),
        );
        assert_ne!(handle, 0, "valid registration returns non-zero handle");
        assert_eq!(
            (table.arc_resolve)(ctx.host_context, handle, c"Test.Box".as_ptr()),
            payload,
            "matching class resolves payload"
        );
        assert!(
            (table.arc_resolve)(ctx.host_context, handle, c"Test.Other".as_ptr()).is_null(),
            "wrong class must return null"
        );
        assert_eq!((table.arc_retain)(ctx.host_context, handle), 0);
        assert_eq!((table.arc_release)(ctx.host_context, handle), 0);
        assert_eq!(destroyed.load(Ordering::Acquire), 0);
        assert_eq!((table.arc_release)(ctx.host_context, handle), 0);
        assert_eq!(destroyed.load(Ordering::Acquire), 1);
        assert!(
            (table.arc_resolve)(ctx.host_context, handle, c"Test.Box".as_ptr()).is_null(),
            "released handle must resolve to null"
        );
        assert_eq!((table.arc_release)(ctx.host_context, handle), -1);
        assert_eq!(destroyed.load(Ordering::Acquire), 1);
    });
}

#[allow(
    unsafe_code,
    reason = "tests interpreter LibraryCall file_open and file_read slots under policy"
)]
#[test]
fn library_call_file_open_and_read_obey_policy_without_leaking_handles() {
    let dir = std::env::temp_dir().join(format!("bn-interp-fs-policy-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create temp dir");
    let target = dir.join("sample.txt");
    std::fs::write(&target, "hello").expect("seed file");
    let path_cstr = std::ffi::CString::new(target.to_string_lossy().as_bytes()).expect("cstr path");

    // Read-only policy allows read and refuses write/append with handle cleared to 0.
    let mut ro_policy = bn_rt::Policy::unrestricted();
    ro_policy.fs_mut().set_read_only();
    let mut out = Vec::new();
    let mut call = LibraryCall::new(&mut out, ro_policy, 0);
    call.set_owner(crate::LibraryOwner::from(&b"bn_test"[..]));
    call.with_context(|ctx| {
        // SAFETY: `ctx.host` is published by `LibraryCall::with_context`.
        let table = unsafe { *ctx.host };
        let mut handle = 0_u64;
        assert_eq!(
            (table.file_open)(
                ctx.host_context,
                path_cstr.as_ptr(),
                bn_abi::BN_FILE_OPEN_READ,
                &raw mut handle
            ),
            bn_abi::BN_OK
        );
        assert_ne!(handle, 0);
        let mut buf = [0_u8; 16];
        let mut read_count = -1_i64;
        assert_eq!(
            (table.file_read)(
                ctx.host_context,
                handle,
                buf.as_mut_ptr(),
                16,
                &raw mut read_count
            ),
            bn_abi::BN_OK
        );
        assert_eq!(read_count, 5);
        assert_eq!(&buf[..5], b"hello");
        assert_eq!((table.file_close)(ctx.host_context, handle), bn_abi::BN_OK);

        for mode in [bn_abi::BN_FILE_OPEN_WRITE, bn_abi::BN_FILE_OPEN_APPEND] {
            handle = 777;
            assert_eq!(
                (table.file_open)(ctx.host_context, path_cstr.as_ptr(), mode, &raw mut handle),
                bn_abi::HOST_ERR_PERMISSION_DENIED
            );
            assert_eq!(handle, 0);
        }
    });
    assert_eq!(std::fs::read_to_string(&target).expect("read"), "hello");
    let _ = std::fs::remove_dir_all(&dir);
}

#[allow(
    unsafe_code,
    reason = "tests interpreter LibraryCall console_write and console_flush under denied POLICY_CONSOLE"
)]
#[test]
fn library_call_console_write_and_flush_refuse_when_console_policy_is_denied() {
    let mut policy = bn_rt::Policy::unrestricted();
    policy.deny_console();
    let mut out = Vec::new();
    let mut call = LibraryCall::new(&mut out, policy, 0);
    call.set_owner(crate::LibraryOwner::from(&b"bn_test"[..]));
    assert!(!call.allows("Console"));
    call.with_context(|ctx| {
        // SAFETY: `ctx.host` is published by `LibraryCall::with_context`.
        let table = unsafe { *ctx.host };
        assert_eq!(
            (table.console_write)(ctx.host_context, b"blocked".as_ptr(), 7),
            bn_abi::HOST_ERR_PERMISSION_DENIED
        );
        assert_eq!(
            (table.console_flush)(ctx.host_context),
            bn_abi::HOST_ERR_PERMISSION_DENIED
        );
    });
    drop(call);
    assert!(out.is_empty());
}

#[allow(
    unsafe_code,
    reason = "test helper releases a handle through the C ABI table"
)]
fn call_arc_release(ctx: &bn_abi::bn_ctx, handle: u64) -> i32 {
    // SAFETY: `ctx.host` is the table `LibraryCall` published for this call.
    let release = unsafe { (*ctx.host).arc_release };
    release(ctx.host_context, handle)
}

#[test]
fn a_task_panic_fails_the_task_and_await_returns_its_error() {
    const TASK: &str = "a_task_panic_probe";
    super::callbacks::panic_test::arm(TASK);
    let callback = super::build_async_callback(
        bn_ir::validate_module(bn_ir::Module::default()).expect("a valid module"),
        TASK.to_owned(),
        Vec::new(),
        &bn_rt::arc::ArcCore::new(),
        HostEnv::system(Vec::new()),
        None,
        None,
    );
    let mut output = Vec::new();
    let mut arc = bn_rt::arc::ArcCore::new();
    let mut frame = LibraryCall::with_lazy_clock(
        &mut output,
        HostEnv::system(Vec::new()).policy().clone(),
        crate::LibraryFiles::default(),
    );
    frame.set_owner(crate::LibraryOwner::from(&b"bn_test"[..]));
    frame.set_arc(&mut arc);
    let mut task = 0_u64;
    let submitted = frame.with_context(|ctx| {
        bn_rt::task_abi::bn_rt_core_async_submit(
            ctx,
            callback.task,
            callback.context,
            callback.drop_context,
            callback.arguments,
            callback.argument_count,
            &raw mut task,
        )
    });
    assert_eq!(submitted, 0, "the task was accepted");
    let mut result = bn_abi::callback::BnCallbackValue::null();
    let mut error = bn_abi::callback::BnCallbackError::empty();
    let status = frame.with_context(|ctx| {
        bn_rt::task_abi::bn_rt_core_async_await(ctx, task, 10_000, &raw mut result, &raw mut error)
    });
    assert_eq!(
        status,
        bn_rt::task_abi::STATUS_TASK_FAILED,
        "a panicked task fails"
    );
    let awaited = crate::library_call::core_task_error_value(&frame.report_texts(), status);
    let bn_value::Value::Error { code, message, .. } = awaited else {
        panic!("AWAIT returns an Error");
    };
    assert_eq!(code, bn_rt::task_abi::STATUS_TASK_FAILED);
    assert_eq!(
        message.as_ref(),
        bn_catalog::text("frontend", "msg.core_task_failed")
    );
    assert_eq!(frame.with_context(|ctx| call_arc_release(ctx, task)), 0);
}

#[allow(
    unsafe_code,
    reason = "tests interpreter LibraryCall file_create_private and file_discard slots"
)]
#[test]
fn library_call_private_files_are_owner_only_and_discarded_but_never_by_close() {
    let dir = std::env::temp_dir().join(format!("bn-interp-private-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create temp dir");
    let cstr = |name: &str| {
        std::ffi::CString::new(dir.join(name).to_string_lossy().as_bytes()).expect("cstr path")
    };
    let existing = dir.join("existing.txt");
    std::fs::write(&existing, "keep").expect("seed file");
    #[cfg(unix)]
    std::os::unix::fs::symlink(&existing, dir.join("link.txt")).expect("symlink");

    let mut out = Vec::new();
    let mut call = LibraryCall::new(&mut out, bn_rt::Policy::unrestricted(), 0);
    call.set_owner(crate::LibraryOwner::from(&b"bn_test"[..]));
    call.set_owner(crate::LibraryOwner::from(&b"bn_crypto"[..]));
    call.with_context(|ctx| {
        // SAFETY: `ctx.host` is published by `LibraryCall::with_context`.
        let table = unsafe { *ctx.host };
        let host = ctx.host_context;

        // A new file: created, owner-only, writable, then discarded.
        let mut handle = 777_u64;
        let path = cstr("new.bin");
        assert_eq!(
            (table.file_create_private)(host, path.as_ptr(), &raw mut handle),
            bn_abi::BN_OK
        );
        assert_ne!(handle, 0);
        assert!(!dir.join("new.bin").exists(), "not yet published");
        assert_eq!(
            (table.file_write)(host, handle, b"partial".as_ptr(), 7),
            bn_abi::BN_OK
        );
        assert_eq!((table.file_discard)(host, handle), bn_abi::BN_OK);
        assert!(!dir.join("new.bin").exists(), "discard removes the file");
        // The discarded handle is gone: a second discard and a write refuse.
        assert_eq!(
            (table.file_discard)(host, handle),
            bn_abi::HOST_ERR_BROKEN_PIPE
        );
        assert_eq!(
            (table.file_write)(host, handle, b"x".as_ptr(), 1),
            bn_abi::HOST_ERR_BROKEN_PIPE
        );

        let taken = cstr("existing.txt");

        // A handle from file_open is never discarded, and the file stays.
        let mut opened = 0_u64;
        assert_eq!(
            (table.file_open)(
                host,
                taken.as_ptr(),
                bn_abi::BN_FILE_OPEN_READ,
                &raw mut opened
            ),
            bn_abi::BN_OK
        );
        assert_eq!(
            (table.file_discard)(host, opened),
            bn_abi::HOST_ERR_BROKEN_PIPE
        );
        assert_eq!((table.file_close)(host, opened), bn_abi::BN_OK);
        // Unknown handle.
        assert_eq!(
            (table.file_discard)(host, 9_999),
            bn_abi::HOST_ERR_BROKEN_PIPE
        );

        // file_close on a private file keeps it.
        let closed = cstr("closed.bin");
        assert_eq!(
            (table.file_create_private)(host, closed.as_ptr(), &raw mut handle),
            bn_abi::BN_OK
        );
        assert_eq!((table.file_close)(host, handle), bn_abi::BN_OK);
        assert_eq!(
            (table.file_discard)(host, handle),
            bn_abi::HOST_ERR_BROKEN_PIPE
        );
    });
    assert!(
        dir.join("closed.bin").exists(),
        "file_close keeps a private file"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = std::fs::metadata(dir.join("closed.bin"))
            .expect("published metadata")
            .permissions()
            .mode();
        assert_eq!(mode & 0o077, 0, "owner-only file");
    }
    assert_eq!(std::fs::read_to_string(&existing).expect("read"), "keep");
    let _ = std::fs::remove_dir_all(&dir);
}

#[allow(
    unsafe_code,
    reason = "tests interpreter LibraryCall file_discard across library owners"
)]
#[test]
fn library_call_private_file_is_discarded_only_by_the_library_that_created_it() {
    let dir = std::env::temp_dir().join(format!("bn-interp-private-owner-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create temp dir");
    let held = std::ffi::CString::new(dir.join("held.bin").to_string_lossy().as_bytes())
        .expect("cstr path");
    let mut out = Vec::new();
    let mut call = LibraryCall::new(&mut out, bn_rt::Policy::unrestricted(), 0);
    call.set_owner(crate::LibraryOwner::from(&b"bn_test"[..]));
    let mut kept = 0_u64;
    call.set_owner(crate::LibraryOwner::from(&b"bn_crypto"[..]));
    call.with_context(|ctx| {
        // SAFETY: `ctx.host` is published by `LibraryCall::with_context`.
        let table = unsafe { *ctx.host };
        assert_eq!(
            (table.file_create_private)(ctx.host_context, held.as_ptr(), &raw mut kept),
            bn_abi::BN_OK
        );
    });
    // Another library cannot discard it.
    call.set_owner(crate::LibraryOwner::from(&b"bn_other"[..]));
    call.with_context(|ctx| {
        // SAFETY: `ctx.host` is published by `LibraryCall::with_context`.
        let table = unsafe { *ctx.host };
        assert_eq!(
            (table.file_discard)(ctx.host_context, kept),
            bn_abi::HOST_ERR_BROKEN_PIPE
        );
    });
    assert!(
        !dir.join("held.bin").exists(),
        "the destination stays private"
    );
    call.set_owner(crate::LibraryOwner::from(&b"bn_crypto"[..]));
    call.with_context(|ctx| {
        // SAFETY: `ctx.host` is published by `LibraryCall::with_context`.
        let table = unsafe { *ctx.host };
        assert_eq!(
            (table.file_write)(ctx.host_context, kept, b"ok".as_ptr(), 2),
            bn_abi::BN_OK
        );
        assert_eq!((table.file_close)(ctx.host_context, kept), bn_abi::BN_OK);
    });
    assert_eq!(
        std::fs::read_to_string(dir.join("held.bin")).expect("published output"),
        "ok"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[allow(
    unsafe_code,
    reason = "tests interpreter LibraryCall file_create_private under write refusal"
)]
#[test]
fn library_call_private_file_creation_obeys_the_write_policy() {
    let dir = std::env::temp_dir().join(format!("bn-interp-private-ro-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create temp dir");
    let path = std::ffi::CString::new(dir.join("new.bin").to_string_lossy().as_bytes())
        .expect("cstr path");
    let mut read_only = bn_rt::Policy::unrestricted();
    read_only.fs_mut().set_read_only();
    let mut denied = bn_rt::Policy::unrestricted();
    denied.deny_filesystem();
    for policy in [read_only, denied] {
        let mut out = Vec::new();
        let mut call = LibraryCall::new(&mut out, policy, 0);
        call.set_owner(crate::LibraryOwner::from(&b"bn_test"[..]));
        call.with_context(|ctx| {
            // SAFETY: `ctx.host` is published by `LibraryCall::with_context`.
            let table = unsafe { *ctx.host };
            let mut handle = 777_u64;
            assert_eq!(
                (table.file_create_private)(ctx.host_context, path.as_ptr(), &raw mut handle),
                bn_abi::HOST_ERR_PERMISSION_DENIED
            );
            assert_eq!(handle, 0);
        });
    }
    assert!(!dir.join("new.bin").exists());
    let _ = std::fs::remove_dir_all(&dir);
}

#[allow(
    unsafe_code,
    reason = "tests interpreter LibraryCall file_create_private refusals"
)]
#[test]
fn library_call_private_file_creation_refuses_existing_entries_and_invalid_input() {
    let dir = std::env::temp_dir().join(format!("bn-interp-private-refuse-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create temp dir");
    let cstr = |name: &str| {
        std::ffi::CString::new(dir.join(name).to_string_lossy().as_bytes()).expect("cstr path")
    };
    let existing = dir.join("existing.txt");
    std::fs::write(&existing, "keep").expect("seed file");
    #[cfg(unix)]
    std::os::unix::fs::symlink(&existing, dir.join("link.txt")).expect("symlink");
    let mut out = Vec::new();
    let mut call = LibraryCall::new(&mut out, bn_rt::Policy::unrestricted(), 0);
    call.set_owner(crate::LibraryOwner::from(&b"bn_test"[..]));
    call.with_context(|ctx| {
        // SAFETY: `ctx.host` is published by `LibraryCall::with_context`.
        let table = unsafe { *ctx.host };
        let host = ctx.host_context;
        let mut handle;
        // Exclusive: an existing file and a symbolic link are refused, unchanged.
        handle = 777;
        let taken = cstr("existing.txt");
        assert_eq!(
            (table.file_create_private)(host, taken.as_ptr(), &raw mut handle),
            bn_abi::HOST_ERR_ALREADY_EXISTS
        );
        assert_eq!(handle, 0);
        #[cfg(unix)]
        {
            handle = 777;
            let link = cstr("link.txt");
            assert_eq!(
                (table.file_create_private)(host, link.as_ptr(), &raw mut handle),
                bn_abi::HOST_ERR_ALREADY_EXISTS
            );
            assert_eq!(handle, 0);
        }

        // Invalid input: empty path and a null out slot.
        handle = 777;
        let empty = std::ffi::CString::new("").expect("cstr");
        assert_eq!(
            (table.file_create_private)(host, empty.as_ptr(), &raw mut handle),
            bn_abi::HOST_ERR_INVALID_INPUT
        );
        assert_eq!(handle, 0);
        let other = cstr("other.bin");
        assert_eq!(
            (table.file_create_private)(host, other.as_ptr(), std::ptr::null_mut()),
            bn_abi::HOST_ERR_INVALID_INPUT
        );
        assert!(!dir.join("other.bin").exists());
    });
    assert_eq!(std::fs::read_to_string(&existing).expect("read"), "keep");
    let _ = std::fs::remove_dir_all(&dir);
}

#[allow(
    unsafe_code,
    reason = "tests interpreter LibraryCall path_authorize slot"
)]
#[test]
fn library_call_path_authorize_answers_with_the_call_policy_and_keeps_nothing() {
    let dir = std::env::temp_dir().join(format!("bn-interp-authorize-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let inside = dir.join("inside");
    let outside = dir.join("outside");
    std::fs::create_dir_all(&inside).expect("create inside");
    std::fs::create_dir_all(&outside).expect("create outside");
    #[cfg(unix)]
    std::os::unix::fs::symlink(&outside, inside.join("link")).expect("symlink");
    let cstr = |path: &std::path::Path| {
        std::ffi::CString::new(path.to_string_lossy().as_bytes()).expect("cstr path")
    };
    let database = cstr(&inside.join("app.db"));
    let elsewhere = cstr(&outside.join("app.db"));
    let through_link = cstr(&inside.join("link").join("app.db"));
    let empty = std::ffi::CString::new("").expect("cstr");

    let ask = |policy: bn_rt::Policy, path: &std::ffi::CString, write: i32| {
        let mut out = Vec::new();
        let mut call = LibraryCall::new(&mut out, policy, 0);
        call.set_owner(crate::LibraryOwner::from(&b"bn_test"[..]));
        call.with_context(|ctx| {
            // SAFETY: `ctx.host` is published by `LibraryCall::with_context`.
            let table = unsafe { *ctx.host };
            (table.path_authorize)(ctx.host_context, path.as_ptr(), write)
        })
    };
    let unrestricted = bn_rt::Policy::unrestricted;

    // Unrestricted: read and write allowed; nothing is created.
    assert_eq!(ask(unrestricted(), &database, 0), bn_abi::BN_OK);
    assert_eq!(ask(unrestricted(), &database, 1), bn_abi::BN_OK);
    assert!(!inside.join("app.db").exists());

    // Malformed input.
    assert_eq!(
        ask(unrestricted(), &empty, 0),
        bn_abi::HOST_ERR_INVALID_INPUT
    );
    assert_eq!(
        ask(unrestricted(), &database, 2),
        bn_abi::HOST_ERR_INVALID_INPUT
    );
    assert_eq!(
        ask(unrestricted(), &database, -1),
        bn_abi::HOST_ERR_INVALID_INPUT
    );
    let mut out = Vec::new();
    let mut call = LibraryCall::new(&mut out, unrestricted(), 0);
    call.set_owner(crate::LibraryOwner::from(&b"bn_test"[..]));
    call.with_context(|ctx| {
        // SAFETY: `ctx.host` is published by `LibraryCall::with_context`.
        let table = unsafe { *ctx.host };
        assert_eq!(
            (table.path_authorize)(ctx.host_context, std::ptr::null(), 0),
            bn_abi::HOST_ERR_INVALID_INPUT
        );
    });

    // Read-only: reads allowed, writes refused.
    let mut read_only = unrestricted();
    read_only.fs_mut().set_read_only();
    assert_eq!(ask(read_only.clone(), &database, 0), bn_abi::BN_OK);
    assert_eq!(
        ask(read_only, &database, 1),
        bn_abi::HOST_ERR_PERMISSION_DENIED
    );

    // No file-system access: every path refused.
    let mut denied = unrestricted();
    denied.deny_filesystem();
    assert_eq!(
        ask(denied, &database, 0),
        bn_abi::HOST_ERR_PERMISSION_DENIED
    );

    // Roots: inside allowed, outside refused, a link out of the root refused.
    let rooted = || {
        let mut policy = unrestricted();
        *policy.fs_mut() = bn_rt::FsPolicy::rooted(
            vec![bn_rt::secure_fs::RootedDir::new(&inside).expect("read root")],
            vec![bn_rt::secure_fs::RootedDir::new(&inside).expect("write root")],
        );
        policy
    };
    assert_eq!(ask(rooted(), &database, 1), bn_abi::BN_OK);
    assert_eq!(
        ask(rooted(), &elsewhere, 0),
        bn_abi::HOST_ERR_PERMISSION_DENIED
    );
    #[cfg(unix)]
    assert_eq!(
        ask(rooted(), &through_link, 1),
        bn_abi::HOST_ERR_PERMISSION_DENIED
    );
    #[cfg(not(unix))]
    drop(through_link);

    let _ = std::fs::remove_dir_all(&dir);
}

#[allow(
    unsafe_code,
    reason = "tests interpreter LibraryCall file_seek, dir_create_all, and file_create_staged slots"
)]
#[test]
#[allow(
    clippy::disallowed_methods,
    reason = "the test reads what the policy let the host write"
)]
fn library_call_file_seek_dir_create_all_and_staged_replace_work() {
    let dir = std::env::temp_dir().join(format!("bn-interp-file-slots-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create temp dir");
    let cstr = |path: &std::path::Path| {
        std::ffi::CString::new(path.to_string_lossy().as_bytes()).expect("cstr path")
    };
    let nested = dir.join("sub").join("tree");
    let target = nested.join("out.bin");
    let nested_c = cstr(&nested);
    let target_c = cstr(&target);

    let mut out = Vec::new();
    let mut call = LibraryCall::new(&mut out, bn_rt::Policy::unrestricted(), 0);
    call.set_owner(crate::LibraryOwner::from(&b"bn_test"[..]));
    call.with_context(|ctx| {
        // SAFETY: `ctx.host` is published by `LibraryCall::with_context`.
        let table = unsafe { *ctx.host };
        let host = ctx.host_context;

        assert_eq!(
            (table.dir_create_all)(host, nested_c.as_ptr()),
            bn_abi::BN_OK
        );
        assert!(nested.is_dir());

        let mut handle = 0u64;
        assert_eq!(
            (table.file_create_staged)(host, target_c.as_ptr(), 0, &raw mut handle),
            bn_abi::BN_OK
        );
        let data = b"0123456789";
        assert_eq!(
            (table.file_write)(
                host,
                handle,
                data.as_ptr(),
                i64::try_from(data.len()).expect("a short buffer")
            ),
            bn_abi::BN_OK
        );
        let mut pos = 0u64;
        assert_eq!(
            (table.file_seek)(host, handle, 4, bn_abi::BN_SEEK_START, &raw mut pos),
            bn_abi::BN_OK
        );
        assert_eq!(pos, 4);
        let mut buf = [0u8; 3];
        let mut got = 0i64;
        assert_eq!(
            (table.file_read)(host, handle, buf.as_mut_ptr(), 3, &raw mut got),
            bn_abi::BN_OK
        );
        assert_eq!(got, 3);
        assert_eq!(&buf, b"456");
        assert_eq!((table.file_close)(host, handle), bn_abi::BN_OK);

        // Replace = 1 atomically replaces the file.
        let mut handle2 = 0u64;
        assert_eq!(
            (table.file_create_staged)(host, target_c.as_ptr(), 1, &raw mut handle2),
            bn_abi::BN_OK
        );
        let updated = b"UPDATED";
        assert_eq!(
            (table.file_write)(
                host,
                handle2,
                updated.as_ptr(),
                i64::try_from(updated.len()).expect("a short buffer")
            ),
            bn_abi::BN_OK
        );
        assert_eq!((table.file_close)(host, handle2), bn_abi::BN_OK);
    });
    drop(call);
    assert_eq!(std::fs::read(&target).expect("read"), b"UPDATED");

    // Read-only policy refuses dir_create_all and file_create_staged.
    let mut ro = bn_rt::Policy::unrestricted();
    ro.fs_mut().set_read_only();
    let mut call_ro = LibraryCall::new(&mut out, ro, 0);
    call_ro.set_owner(crate::LibraryOwner::from(&b"bn_test"[..]));
    call_ro.with_context(|ctx| {
        // SAFETY: `ctx.host` is published by `LibraryCall::with_context`.
        let table = unsafe { *ctx.host };
        let host = ctx.host_context;
        let denied = cstr(&dir.join("nope"));
        assert_eq!(
            (table.dir_create_all)(host, denied.as_ptr()),
            bn_abi::HOST_ERR_PERMISSION_DENIED
        );
        let mut handle = 42u64;
        assert_eq!(
            (table.file_create_staged)(host, target_c.as_ptr(), 1, &raw mut handle),
            bn_abi::HOST_ERR_PERMISSION_DENIED
        );
        assert_eq!(handle, 0);
    });

    let _ = std::fs::remove_dir_all(&dir);
}

/// The directory a library looks in is that of the entry `.bn` file, never
/// that of `bni`; source with no file has none.
#[test]
fn a_program_directory_is_that_of_the_entry_file() {
    let directory = std::env::temp_dir().join(format!("bn-program-dir-{}", std::process::id()));
    std::fs::create_dir_all(&directory).expect("create directory");
    let file = directory.join("main.bn");
    std::fs::write(&file, "").expect("write main.bn");
    let entry = |argument: &str| crate::HostEnv::fixed(vec![argument.to_owned()], 0, 0);
    assert_eq!(
        entry(&file.display().to_string())
            .policy()
            .program_directory(),
        Some(directory.canonicalize().expect("canonical").as_path())
    );
    assert_eq!(entry("<eval>").policy().program_directory(), None);
    assert_eq!(
        crate::HostEnv::fixed(Vec::new(), 0, 0)
            .policy()
            .program_directory(),
        None
    );
    std::fs::remove_dir_all(&directory).expect("remove directory");
}

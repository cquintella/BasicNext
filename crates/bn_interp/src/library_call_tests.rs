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
        let mut call = LibraryCall::new(&mut output, policy, 1_700_000_000_000, true, true);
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
        let mut call = LibraryCall::new(&mut output, allowed_policy, 1_700_000_000_000, true, true);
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
        let mut call = LibraryCall::new(
            &mut output,
            host.policy().clone(),
            1_700_000_000_000,
            true,
            true,
        );

        let mut outcome = 0;
        let args = [42u64];
        call.with_context(|ctx| {
            outcome = call_invoke(ctx, 101, &args);
        });
        assert_eq!(outcome, super::HOST_REFUSED);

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
        let mut call = LibraryCall::new(&mut output, policy, 1_700_000_000_000, true, false);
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
    let mut call = LibraryCall::new(&mut out, bn_rt::Policy::unrestricted(), 0, true, false);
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

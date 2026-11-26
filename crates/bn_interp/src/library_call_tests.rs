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
        assert_eq!(open_status, super::HOST_REFUSED);
        assert_eq!(
            bn_abi::take_last_host_io_error()
                .expect("preserved io::Error")
                .kind(),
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
        assert_eq!(open_status, super::HOST_REFUSED);
        assert_eq!(
            bn_abi::take_last_host_io_error()
                .expect("preserved NotFound io::Error")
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

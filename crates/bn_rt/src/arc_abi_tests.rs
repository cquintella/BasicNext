use super::*;

#[test]
fn the_c_abi_counts_and_reports_a_broken_invariant() {
    let class = c"Box";
    let mut object = 0_u8;
    let address = (&raw mut object).cast::<c_void>();
    let id = bn_rt_arc_register(class.as_ptr(), address, 1, 1);
    assert_eq!(
        bn_rt_arc_address(id),
        address,
        "a weak binding reads the live object"
    );
    assert_ne!(id, 0);
    assert!(with_core(|core| core.alive(ObjectId::from_bits(id))));
    assert_eq!(bn_rt_arc_retain(id, 1, 1), 0);
    assert_eq!(bn_rt_arc_release(id, 1, 1), 0);
    assert_eq!(bn_rt_arc_release(id, 1, 1), 1);
    assert!(
        !with_core(|core| core.alive(ObjectId::from_bits(id))),
        "a weak binding reads NULL"
    );
    assert!(bn_rt_arc_address(id).is_null(), "from the destructor on");
    assert_eq!(
        bn_rt_arc_retain(id, 1, 1),
        -1,
        "ownership acquisition fails before the caller can publish the reference"
    );
    assert_eq!(
        bn_rt_arc_release(id, 1, 1),
        0,
        "frozen while the destructor runs"
    );
    assert_eq!(bn_rt_arc_finish_destroy(id), 0);
    assert_eq!(
        bn_rt_arc_release(id, 1, 1),
        -1,
        "a dead object is an invariant failure"
    );
}

/// Each module copy has its own core: an object of the program's core is
/// not alive in a worker's, so an operation from the wrong thread is an
/// invariant failure, never a count on another copy's object.
#[test]
fn each_thread_counts_only_its_own_objects() {
    let class = c"Box";
    let mut object = 0_u8;
    let id = bn_rt_arc_register(class.as_ptr(), (&raw mut object).cast(), 1, 1);
    std::thread::scope(|scope| {
        scope.spawn(|| assert_eq!(bn_rt_arc_retain(id, 1, 1), -1));
    });
    assert_eq!(bn_rt_arc_retain(id, 1, 1), 0);
    assert_eq!(bn_rt_arc_release(id, 1, 1), 0);
}

/// A task runs on a fresh core; what it still holds at its end is freed,
/// and the thread's own core and objects come back untouched.
#[test]
#[allow(unsafe_code)] // Allocates the block the task leaves behind.
fn a_task_core_frees_what_the_task_left_and_restores_the_outer_core() {
    let class = c"Box";
    let mut outer_object = 0_u8;
    let outer = bn_rt_arc_register(class.as_ptr(), (&raw mut outer_object).cast(), 1, 1);
    let inner = run_in_fresh_core(|| {
        // SAFETY: a fresh 16-byte block, as emitted code allocates one.
        let block = unsafe { libc::calloc(1, 16) };
        assert!(!block.is_null());
        let id = bn_rt_arc_register(class.as_ptr(), block, 1, 1);
        assert!(with_core(|core| core.alive(ObjectId::from_bits(id))));
        assert!(!with_core(|core| core.alive(ObjectId::from_bits(outer))));
        id
    });
    assert!(with_core(|core| core.alive(ObjectId::from_bits(outer))));
    assert_eq!(
        bn_rt_arc_retain(inner, 1, 1),
        -1,
        "the task's object is gone"
    );
}

#[test]
#[allow(unsafe_code)] // Reads the C-layout header box fields back to verify layout.
fn library_box_is_unique_per_handle_serves_weak_and_frees_on_release() {
    use std::sync::atomic::{AtomicUsize, Ordering};

    static DESTROYS: AtomicUsize = AtomicUsize::new(0);
    extern "C" fn count_destroy(_payload: *mut c_void) {
        DESTROYS.fetch_add(1, Ordering::SeqCst);
    }

    let before = DESTROYS.load(Ordering::SeqCst);
    let class = c"#2.Counter";
    let mut payload = 42_i64;
    let id = bn_rt_arc_register_library(
        class.as_ptr(),
        (&raw mut payload).cast::<c_void>(),
        Some(count_destroy),
    );
    assert_ne!(id, 0);
    assert!(bn_rt_arc_box_library(0, class.as_ptr()).is_null());
    assert!(bn_rt_arc_box_library(id, std::ptr::null()).is_null());
    assert!(
        bn_rt_arc_address(id).is_null(),
        "an unboxed library handle exposes no raw payload address to WEAK"
    );

    let first = bn_rt_arc_box_library(id, class.as_ptr());
    assert!(!first.is_null());
    let second = bn_rt_arc_box_library(id, class.as_ptr());
    assert_eq!(first, second, "aliasing returns the same 16-byte box");
    let other_class = c"#2.Other";
    assert!(
        bn_rt_arc_box_library(id, other_class.as_ptr()).is_null(),
        "a mismatched class constant for an already-boxed handle is refused"
    );
    assert_eq!(
        bn_rt_arc_address(id),
        first,
        "WEAK reads the compiled header box while alive"
    );
    // SAFETY: `first` was just allocated as a valid `LibraryHeaderBox` and `id` is alive.
    let (stored_class, stored_id) = unsafe {
        let header = first.cast::<LibraryHeaderBox>().read();
        (header.class, header.id)
    };
    assert_eq!(stored_class, class.as_ptr());
    assert_eq!(stored_id, id);

    assert_eq!(bn_rt_arc_retain(id, 1, 1), 0);
    assert_eq!(bn_rt_arc_release(id, 1, 1), 0);
    assert_eq!(DESTROYS.load(Ordering::SeqCst), before);
    assert_eq!(bn_rt_arc_release(id, 1, 1), 0);
    assert_eq!(DESTROYS.load(Ordering::SeqCst), before + 1);
    assert!(
        bn_rt_arc_address(id).is_null(),
        "WEAK reads NULL after release"
    );
    assert!(
        bn_rt_arc_box_library(id, class.as_ptr()).is_null(),
        "dead handle refuses boxing"
    );
}

#[test]
#[allow(unsafe_code)] // Exercises boxed alloc/retain/release C ABI and frees the retired box.
fn core_arc_1_boxed_aggregate_counts_reject_overflow_and_non_positive() {
    assert_eq!(bn_rt_boxed_retain(std::ptr::null_mut()), -1);
    assert_eq!(bn_rt_boxed_release(std::ptr::null_mut()), -1);

    // Forged / unregistered stack pointer is rejected before dereferencing.
    let mut stack_count = 1_i64;
    assert_eq!(bn_rt_boxed_retain(&raw mut stack_count), -1);
    assert_eq!(bn_rt_boxed_release(&raw mut stack_count), -1);
    assert_eq!(stack_count, 1);

    // Properly allocated live box enforces non-positive, overflow, and post-retire checks.
    let raw = bn_rt_boxed_alloc(16).cast::<i64>();
    assert!(!raw.is_null());

    // Cross-thread access is rejected before dereferencing (no data race).
    let raw_addr = raw.addr();
    let foreign_result = std::thread::spawn(move || {
        let foreign_ptr = std::ptr::with_exposed_provenance_mut::<i64>(raw_addr);
        (
            bn_rt_boxed_retain(foreign_ptr),
            bn_rt_boxed_release(foreign_ptr),
        )
    })
    .join()
    .expect("join thread");
    assert_eq!(foreign_result, (-1, -1));

    // SAFETY: `raw` is a live box owned by this thread.
    unsafe { raw.write(0) };
    assert_eq!(bn_rt_boxed_retain(raw), -1);
    assert_eq!(bn_rt_boxed_release(raw), -1);

    // SAFETY: `raw` is a live box owned by this thread.
    unsafe { raw.write(i64::MAX) };
    assert_eq!(bn_rt_boxed_retain(raw), -1);

    // SAFETY: `raw` is a live box owned by this thread.
    unsafe { raw.write(1) };
    assert_eq!(bn_rt_boxed_retain(raw), 0);
    assert_eq!(bn_rt_boxed_release(raw), 0);
    assert_eq!(bn_rt_boxed_release(raw), 1);
    // Retired box is rejected without dereferencing even before/after free.
    // SAFETY: `raw` was allocated by `bn_rt_boxed_alloc` and retired above.
    unsafe { libc::free(raw.cast()) };
    assert_eq!(bn_rt_boxed_release(raw), -1);
    assert_eq!(bn_rt_boxed_retain(raw), -1);
}

#[test]
fn core_arc_2_reentrant_borrow_returns_defined_error_without_panic() {
    let class = c"Node";
    let mut obj = 0_u8;
    let id = bn_rt_arc_register(class.as_ptr(), (&raw mut obj).cast(), 1, 1);
    assert_ne!(id, 0);

    CORE.with(|thread| {
        let _guard = thread.core.borrow_mut();
        assert_eq!(bn_rt_arc_retain(id, 1, 1), -1);
        assert_eq!(bn_rt_arc_release(id, 1, 1), -1);
        assert_eq!(bn_rt_arc_finish_destroy(id), -1);
        assert_eq!(
            bn_rt_arc_register_library(class.as_ptr(), (&raw mut obj).cast(), None),
            0
        );
        assert!(bn_rt_arc_address(id).is_null());
        assert!(bn_rt_arc_resolve_library(id, class.as_ptr()).is_null());
        assert!(bn_rt_arc_box_library(id, class.as_ptr()).is_null());
        assert!(!is_object_alive(id));
    });

    assert_eq!(bn_rt_arc_release(id, 1, 1), 1);
    assert_eq!(bn_rt_arc_finish_destroy(id), 0);
}

#[test]
fn core_arc_2_fresh_core_restores_outer_core_on_panic_and_runs_destructors_before_restore() {
    use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};

    static OUTER_ID: AtomicU64 = AtomicU64::new(0);
    static DESTROYED: AtomicUsize = AtomicUsize::new(0);
    static SAW_OUTER_ALIVE: AtomicBool = AtomicBool::new(false);

    extern "C" fn task_destructor(_payload: *mut c_void) {
        DESTROYED.fetch_add(1, Ordering::SeqCst);
        let outer = OUTER_ID.load(Ordering::SeqCst);
        if is_object_alive(outer) {
            SAW_OUTER_ALIVE.store(true, Ordering::SeqCst);
        }
    }

    let class = c"Outer";
    let mut outer_obj = 0_u8;
    let outer = bn_rt_arc_register(class.as_ptr(), (&raw mut outer_obj).cast(), 1, 1);
    OUTER_ID.store(outer, Ordering::SeqCst);
    SAW_OUTER_ALIVE.store(false, Ordering::SeqCst);
    let before = DESTROYED.load(Ordering::SeqCst);

    let outcome = std::panic::catch_unwind(|| {
        run_in_fresh_core(|| {
            let lib_class = c"#2.TaskResource";
            let mut payload = 7_i64;
            let lib_id = bn_rt_arc_register_library(
                lib_class.as_ptr(),
                (&raw mut payload).cast(),
                Some(task_destructor),
            );
            assert_ne!(lib_id, 0);
            let _ = bn_rt_arc_box_library(lib_id, lib_class.as_ptr());
            panic!("simulated task unwind");
        });
    });
    assert!(outcome.is_err());
    assert_eq!(DESTROYED.load(Ordering::SeqCst), before + 1);
    assert!(
        !SAW_OUTER_ALIVE.load(Ordering::SeqCst),
        "library destructor must run before outer core is restored"
    );
    assert!(
        is_object_alive(outer),
        "outer core must be restored after panic unwind"
    );
    assert_eq!(bn_rt_arc_release(outer, 1, 1), 1);
    assert_eq!(bn_rt_arc_finish_destroy(outer), 0);
}

#[test]
fn core_arc_2_box_library_compares_class_name_contents_across_pointers() {
    let class_a = std::ffi::CString::new("#2.Counter").expect("cstring");
    let class_b = std::ffi::CString::new("#2.Counter").expect("cstring");
    assert_ne!(class_a.as_ptr(), class_b.as_ptr());

    let mut payload = 9_i64;
    let id = bn_rt_arc_register_library(class_a.as_ptr(), (&raw mut payload).cast(), None);
    assert_ne!(id, 0);

    let first = bn_rt_arc_box_library(id, class_a.as_ptr());
    assert!(!first.is_null());
    let second = bn_rt_arc_box_library(id, class_b.as_ptr());
    assert_eq!(
        first, second,
        "equal C string class names across distinct pointers must share the header box"
    );
    assert_eq!(bn_rt_arc_release(id, 1, 1), 0);
}

#[test]
fn core_native_1_alloc_checked_reports_allocation_too_large_on_overflow() {
    const CHILD: &str = "BN_ALLOC_CHECKED_OVERFLOW_CHILD";
    if std::env::var_os(CHILD).is_some() {
        let _ = bn_rt_alloc_checked(u64::MAX);
        return;
    }
    let exe = std::env::current_exe().expect("test executable");
    let output = std::process::Command::new(exe)
        .arg("--exact")
        .arg("arc_abi::tests::core_native_1_alloc_checked_reports_allocation_too_large_on_overflow")
        .env(CHILD, "1")
        .output()
        .expect("spawn child");
    assert!(!output.status.success(), "expected non-zero exit");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("ALLOCATION_TOO_LARGE"),
        "expected ALLOCATION_TOO_LARGE in stderr, got: {stderr}"
    );
}

#[test]
fn core_verify_1_exit_verifier_covers_all_arc_domains_when_enabled() {
    let class = c"Node";
    let mut obj = 0_u8;
    let id = bn_rt_arc_register(class.as_ptr(), (&raw mut obj).cast(), 1, 1);
    assert_ne!(id, 0);

    let default_live = CORE.with(|thread| thread.unaccounted_live_objects(false));
    assert!(
        !default_live.iter().any(|info| info.id.bits() == id),
        "default mode only reports library objects"
    );
    let all_live = CORE.with(|thread| thread.unaccounted_live_objects(true));
    assert!(
        all_live.iter().any(|info| info.id.bits() == id),
        "all-domains verification must report unaccounted class objects"
    );

    assert_eq!(bn_rt_arc_release(id, 1, 1), 1);
    assert_eq!(bn_rt_arc_finish_destroy(id), 0);
    let after = CORE.with(|thread| thread.unaccounted_live_objects(true));
    assert!(!after.iter().any(|info| info.id.bits() == id));
}

#[test]
fn bn_rt_arc_register_traps_on_invalid_class_name() {
    const CHILD: &str = "BN_ARC_REGISTER_INVALID_CLASS_CHILD";
    if std::env::var_os(CHILD).is_some() {
        let mut obj = 0_u8;
        let _ = bn_rt_arc_register(std::ptr::null(), (&raw mut obj).cast(), 1, 1);
        return;
    }
    let exe = std::env::current_exe().expect("test executable");
    let output = std::process::Command::new(exe)
        .arg("--exact")
        .arg("arc_abi::tests::bn_rt_arc_register_traps_on_invalid_class_name")
        .env(CHILD, "1")
        .output()
        .expect("spawn child");
    assert!(!output.status.success(), "expected non-zero exit");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("INVALID_IR"),
        "expected INVALID_IR in stderr, got: {stderr}"
    );
}

#[test]
fn bn_rt_arc_box_library_rejects_mismatched_class_on_first_call() {
    let class = c"#2.Counter";
    let wrong_class = c"#2.Other";
    let mut payload = 7_i64;
    let id = bn_rt_arc_register_library(class.as_ptr(), (&raw mut payload).cast(), None);
    assert_ne!(id, 0);

    assert!(
        bn_rt_arc_box_library(id, wrong_class.as_ptr()).is_null(),
        "first boxing call with a mismatched class must be rejected"
    );
    assert!(
        bn_rt_arc_address(id).is_null(),
        "rejected first call must not allocate a header box"
    );

    let boxed = bn_rt_arc_box_library(id, class.as_ptr());
    assert!(!boxed.is_null(), "matching class must box cleanly");
    assert_eq!(bn_rt_arc_release(id, 1, 1), 0);
}

#[test]
fn bn_rt_arc_is_library_handle_distinguishes_library_handles_from_objects() {
    assert_eq!(bn_rt_arc_is_library_handle(0), 0);

    let lib_class = c"#2.Int32";
    let mut payload = 42_i64;
    let lib_id = bn_rt_arc_register_library(lib_class.as_ptr(), (&raw mut payload).cast(), None);
    assert_ne!(lib_id, 0);
    assert_eq!(bn_rt_arc_is_library_handle(lib_id), 1);

    let obj_class = c"Mine";
    let mut obj_storage = [0_u64; 2];
    let obj_id = bn_rt_arc_register(obj_class.as_ptr(), (&raw mut obj_storage).cast(), 1, 1);
    assert_ne!(obj_id, 0);
    assert_eq!(bn_rt_arc_is_library_handle(obj_id), 0);

    assert_eq!(bn_rt_arc_release(lib_id, 1, 1), 0);
    assert_eq!(bn_rt_arc_is_library_handle(lib_id), 0);

    assert_eq!(bn_rt_arc_release(obj_id, 1, 1), 1);
    assert_eq!(bn_rt_arc_finish_destroy(obj_id), 0);
}

#[test]
#[allow(unsafe_code)] // Frees the outer retired box allocated by bn_rt_boxed_alloc.
fn fresh_core_restores_outer_boxes_and_frees_leaked_inner_boxes() {
    let outer_box = bn_rt_boxed_alloc(16).cast::<i64>();
    assert!(!outer_box.is_null());

    let inner_addr = std::panic::catch_unwind(|| {
        run_in_fresh_core(|| {
            // Outer box is not live in the inner task core.
            assert_eq!(bn_rt_boxed_retain(outer_box), -1);
            let inner_box = bn_rt_boxed_alloc(16).cast::<i64>();
            assert!(!inner_box.is_null());
            let addr = inner_box.addr();
            // Unwind with inner_box still live; FreshCoreGuard must free it and restore outer_boxes.
            panic!("simulated inner task unwind with box {addr}");
        });
    });
    assert!(inner_addr.is_err());

    // Outer box is still live and releasable after inner task teardown.
    assert_eq!(bn_rt_boxed_retain(outer_box), 0);
    assert_eq!(bn_rt_boxed_release(outer_box), 0);
    assert_eq!(bn_rt_boxed_release(outer_box), 1);
    // SAFETY: `outer_box` was allocated by `bn_rt_boxed_alloc` and retired above.
    unsafe { libc::free(outer_box.cast()) };
}

#[test]
fn exit_verifier_reports_leaked_live_boxes_when_enabled() {
    const CHILD: &str = "BN_ARC_VERIFY_BOX_LEAK_CHILD";
    if std::env::var_os(CHILD).is_some() {
        let raw = bn_rt_boxed_alloc(16);
        assert!(!raw.is_null());
        // Intentionally leak `raw` so the atexit verifier sees it under BN_ARC_VERIFY=1.
        return;
    }
    let exe = std::env::current_exe().expect("test executable");
    let output = std::process::Command::new(exe)
        .arg("--exact")
        .arg("arc_abi::tests::exit_verifier_reports_leaked_live_boxes_when_enabled")
        .env(CHILD, "1")
        .env("BN_ARC_VERIFY", "1")
        .output()
        .expect("spawn child");
    assert!(!output.status.success(), "expected non-zero exit");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("INVALID_IR") && stderr.contains("boxed aggregates still live=1"),
        "expected INVALID_IR boxed leak diagnostic in stderr, got: {stderr}"
    );
}

#[test]
#[allow(clippy::cast_ptr_alignment)] // Intentionally constructs a misaligned pointer to test rejection.
fn arc_audit_abi_rejects_unaligned_and_overflow_inputs() {
    let mut raw_buf = [0_u8; 64];
    // Unaligned out_task to bn_rt_core_async_submit is rejected.
    let unaligned_u64 = raw_buf.as_mut_ptr().wrapping_add(1).cast::<u64>();
    let status = crate::task_abi::bn_rt_core_async_submit(
        std::ptr::null(),
        None,
        std::ptr::null_mut(),
        None,
        std::ptr::null(),
        0,
        unaligned_u64,
    );
    assert_ne!(status, 0);

    // bn_rt_error_set_report accepts null and bounded texts without panicking.
    crate::error_abi::bn_rt_error_set_report(
        1,
        std::ptr::null(),
        c"bounded msg".as_ptr(),
        std::ptr::null(),
    );
    let (code, op, msg, cause) = crate::error_abi::take_error_report();
    assert_eq!(
        (code, op.as_str(), msg.as_str(), cause.as_str()),
        (1, "", "bounded msg", "")
    );
}

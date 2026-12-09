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
fn core_arc_1_boxed_aggregate_counts_reject_overflow_and_non_positive() {
    assert_eq!(bn_rt_boxed_retain(std::ptr::null_mut()), -1);
    assert_eq!(bn_rt_boxed_release(std::ptr::null_mut()), -1);

    let mut zero = 0_i64;
    assert_eq!(bn_rt_boxed_retain(&raw mut zero), -1);
    assert_eq!(bn_rt_boxed_release(&raw mut zero), -1);

    let mut negative = -5_i64;
    assert_eq!(bn_rt_boxed_retain(&raw mut negative), -1);
    assert_eq!(bn_rt_boxed_release(&raw mut negative), -1);

    let mut max = i64::MAX;
    assert_eq!(bn_rt_boxed_retain(&raw mut max), -1);
    assert_eq!(max, i64::MAX);

    let mut count = 1_i64;
    assert_eq!(bn_rt_boxed_retain(&raw mut count), 0);
    assert_eq!(count, 2);
    assert_eq!(bn_rt_boxed_release(&raw mut count), 0);
    assert_eq!(count, 1);
    assert_eq!(bn_rt_boxed_release(&raw mut count), 1);
    assert_eq!(count, 0);
    assert_eq!(bn_rt_boxed_release(&raw mut count), -1);
}

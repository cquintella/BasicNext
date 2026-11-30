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

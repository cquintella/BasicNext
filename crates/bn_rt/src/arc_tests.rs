use super::*;

#[test]
fn library_box_rejects_homonymous_class_from_another_module() {
    let mut core = ArcCore::default();
    let id = core.register_library(Cow::Borrowed("#2.Counter"), 0, None, Site::default());
    assert_eq!(core.library_box_for_class(id, "#3.Counter"), None);
}

#[test]
fn an_object_dies_with_its_last_strong_reference() {
    let mut core = ArcCore::default();
    let id = core.register("Box", 0, Site::default());
    assert_eq!(core.retain(id, Site::default()), Ok(2));
    assert_eq!(core.release(id, Site::default()), Ok(false));
    assert!(core.alive(id));
    assert_eq!(core.release(id, Site::default()), Ok(true));
    assert!(!core.alive(id));
    assert_eq!(core.finish_destroy(id), Ok(()));
}

#[test]
fn a_weak_id_reads_the_address_only_while_its_object_lives() {
    let mut core = ArcCore::default();
    let first = core.register("Box", 0x1000, Site::default());
    assert_eq!(core.address(first), 0x1000);
    assert_eq!(core.release(first, Site::default()), Ok(true));
    assert_eq!(core.address(first), 0, "NULL once the destructor starts");
    core.finish_destroy(first).expect("destroyed");
    let second = core.register("Box", 0x2000, Site::default());
    assert_eq!(core.address(second), 0x2000);
    assert_eq!(
        core.address(first),
        0,
        "a reused slot never answers an old id"
    );
}

#[test]
fn the_count_is_frozen_while_the_destructor_runs() {
    let mut core = ArcCore::default();
    let id = core.register("Box", 0, Site::default());
    assert_eq!(
        core.release(id, Site::default()),
        Ok(true),
        "the last reference starts the destruction"
    );
    assert!(!core.alive(id), "a weak binding reads NULL from now on");
    assert_eq!(
        core.retain(id, Site::default()),
        Err(ArcError::Destroying(id)),
        "a new strong reference cannot be acquired during destruction"
    );
    assert_eq!(
        core.release(id, Site::default()),
        Ok(false),
        "is not destroyed twice"
    );
    assert_eq!(core.finish_destroy(id), Ok(()));
    assert_eq!(
        core.retain(id, Site::default()),
        Err(ArcError::NotAlive(id))
    );
    assert_eq!(core.finish_destroy(id), Err(ArcError::NotAlive(id)));
}

#[test]
fn no_operation_reaches_a_dead_object() {
    let mut core = ArcCore::default();
    let id = core.register("Box", 0, Site::default());
    assert_eq!(core.release(id, Site::default()), Ok(true));
    core.finish_destroy(id).expect("destroyed");
    assert_eq!(
        core.retain(id, Site::default()),
        Err(ArcError::NotAlive(id))
    );
    assert_eq!(
        core.release(id, Site::default()),
        Err(ArcError::NotAlive(id))
    );
    assert_eq!(
        core.release(ObjectId::from_bits(0), Site::default()),
        Err(ArcError::NotAlive(ObjectId::from_bits(0)))
    );
}

#[test]
fn a_reused_slot_does_not_revive_old_weak_ids() {
    let mut core = ArcCore::default();
    let first = core.register("Box", 0, Site::default());
    assert_eq!(core.release(first, Site::default()), Ok(true));
    core.finish_destroy(first).expect("destroyed");
    let second = core.register("Node", 0, Site::default());
    assert_ne!(first, second, "the slot comes back with a new generation");
    assert!(
        !core.alive(first),
        "a weak id of the first object reads NULL"
    );
    assert!(core.alive(second));
    assert_eq!(
        core.info(second).map(|info| info.class),
        Some("Node".into())
    );
}

#[test]
fn ids_are_never_zero_and_round_trip_through_bits() {
    let mut core = ArcCore::default();
    let id = core.register("Box", 0, Site::default());
    assert_ne!(id.bits(), 0);
    assert_eq!(ObjectId::from_bits(id.bits()), id);
}

#[test]
fn the_snapshot_lists_live_objects_with_their_counts() {
    let mut core = ArcCore::default();
    let a = core.register("A", 0, Site::default());
    let b = core.register("B", 0, Site::default());
    core.retain(b, Site::default()).expect("live");
    let c = core.register("C", 0, Site::default());
    assert_eq!(core.release(c, Site::default()), Ok(true));
    core.finish_destroy(c).expect("destroyed");
    assert_eq!(
        core.snapshot(),
        vec![
            ObjectInfo {
                id: a,
                class: "A".into(),
                strong: 1
            },
            ObjectInfo {
                id: b,
                class: "B".into(),
                strong: 2
            },
        ]
    );
}

#[test]
fn the_trace_line_names_the_event_object_count_and_source() {
    let mut core = ArcCore::default();
    let id = core.register("Box", 0, Site::default());
    assert_eq!(
        trace_line(
            "release",
            "Box",
            id,
            0,
            Site {
                line: 14,
                column: 5
            }
        ),
        "arc release Box#0 strong=0 at 14:5"
    );
    assert!(trace_enabled(Some("1")));
    assert!(!trace_enabled(Some("0")));
    assert!(!trace_enabled(Some("")));
    assert!(!trace_enabled(None));
}

#[test]
fn live_addresses_are_the_objects_not_yet_destroyed() {
    let mut core = ArcCore::default();
    let held = core.register("Node", 200, Site::default());
    let cycle = core.register("Node", 300, Site::default());
    let gone = core.register("Node", 400, Site::default());
    assert_eq!(core.retain(cycle, Site::default()), Ok(2));
    assert_eq!(core.release(gone, Site::default()), Ok(true));
    // An object whose destruction runs is left to its destruction.
    assert_eq!(core.live_addresses(), vec![200, 300]);
    assert_eq!(core.finish_destroy(gone), Ok(()));
    assert_eq!(core.release(held, Site::default()), Ok(true));
    assert_eq!(core.finish_destroy(held), Ok(()));
    assert_eq!(core.live_addresses(), vec![300]);
}

#[test]
fn core_arc_1_retain_overflow_returns_defined_error_without_panic() {
    let mut core = ArcCore::default();
    let id = core.register("Box", 0, Site::default());
    core.set_strong_for_test(id, u64::MAX);
    assert_eq!(
        core.retain(id, Site::default()),
        Err(ArcError::RetainOverflow(id))
    );
    assert_eq!(core.info(id).map(|info| info.strong), Some(u64::MAX));
}

#[test]
fn core_arc_1_slot_exhaustion_returns_defined_error_without_panic() {
    let mut core = ArcCore::default().with_max_slots(2);
    let first = core
        .try_register("A", 1, Site::default())
        .expect("first slot");
    let _second = core
        .try_register("B", 2, Site::default())
        .expect("second slot");
    assert_eq!(
        core.try_register("C", 3, Site::default()),
        Err(ArcError::SlotsExhausted)
    );
    assert_eq!(core.release(first, Site::default()), Ok(true));
    core.finish_destroy(first).expect("destroyed");
    let reused = core
        .try_register("D", 4, Site::default())
        .expect("freed slot can be reused");
    assert_eq!(reused.slot(), first.slot());
    assert_ne!(reused, first);
}

#[test]
fn core_arc_1_retired_slot_never_wraps_or_aliases_previous_id() {
    let mut core = ArcCore::with_generation_range(u32::MAX - 1, u32::MAX);
    let first = core.register("Node", 10, Site::default());
    assert_eq!(first.generation(), u32::MAX - 1);
    assert_eq!(core.release(first, Site::default()), Ok(true));
    core.finish_destroy(first).expect("advance to max");

    let second = core.register("Node", 20, Site::default());
    assert_eq!(second.slot(), first.slot());
    assert_eq!(second.generation(), u32::MAX);
    assert_eq!(core.release(second, Site::default()), Ok(true));
    core.finish_destroy(second).expect("retire slot at max");

    let third = core.register("Node", 30, Site::default());
    assert_ne!(
        third.slot(),
        first.slot(),
        "retired slot must not be reused or wrap generation"
    );
    assert!(!core.alive(first));
    assert!(!core.alive(second));
    assert_eq!(core.address(first), 0);
    assert_eq!(core.address(second), 0);
}

#[test]
fn core_arc_1_cross_core_identities_never_collide_even_after_destroy() {
    let mut core_a = ArcCore::with_generation_range(0x0000_0001, 0x0000_FFFF);
    let mut core_b = ArcCore::with_generation_range(0x0001_0001, 0x0001_FFFF);

    let a_id = core_a.register("Node", 100, Site::default());
    let b_id = core_b.register("Node", 200, Site::default());

    assert!(!core_a.alive(b_id));
    assert!(!core_b.alive(a_id));
    assert_eq!(
        core_a.retain(b_id, Site::default()),
        Err(ArcError::NotAlive(b_id))
    );
    assert_eq!(
        core_b.retain(a_id, Site::default()),
        Err(ArcError::NotAlive(a_id))
    );

    // Even a core starting at the top of the 32-bit space retires instead of
    // wrapping back to generation 1 (core_a's partition).
    let mut core_top = ArcCore::with_generation_range(0xFFFF_FFFF, 0xFFFF_FFFF);
    let top_id = core_top.register("Node", 300, Site::default());
    assert_eq!(core_top.release(top_id, Site::default()), Ok(true));
    core_top.finish_destroy(top_id).expect("retire top slot");
    assert!(!core_top.alive(a_id));
    assert!(!core_a.alive(top_id));
}

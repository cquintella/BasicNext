// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

use std::ffi::c_void;
use std::sync::Barrier;
use std::sync::atomic::AtomicUsize;

use super::*;

/// A payload that counts its ends.
#[allow(unsafe_code, reason = "reads the test payload its destructor is given")]
extern "C" fn count_end(payload: *mut c_void) {
    // SAFETY: every payload of these tests is an `AtomicUsize` that outlives it.
    unsafe { &*payload.cast::<AtomicUsize>() }.fetch_add(1, Ordering::SeqCst);
}

fn register(core: &mut ArcCore, ends: &AtomicUsize) -> ObjectId {
    let address = std::ptr::from_ref(ends).expose_provenance();
    core.register_library(
        Cow::Borrowed("Library.Class"),
        u64::try_from(address).expect("address"),
        Some(count_end),
        Site::default(),
    )
}

/// Gives up the last reference of `id`, as a release on either backend does.
fn end(core: &mut ArcCore, id: ObjectId) {
    assert_eq!(core.release(id, Site::default()), Ok(true));
    let (destructor, payload) = core.end_library_object(id).expect("library object");
    bn_abi::run_library_destructor(destructor, payload);
    core.finish_destroy(id).expect("destroyed");
}

#[test]
fn the_payload_ends_with_its_last_holder_whatever_the_order() {
    for program_first in [true, false] {
        let ends = AtomicUsize::new(0);
        let (mut program, mut task) = (ArcCore::new(), ArcCore::new());
        let own = register(&mut program, &ends);
        let share = program.share_library(own).expect("live");
        let adopted = task.adopt_library(&share, Site::default()).expect("slot");
        assert_eq!(
            task.resolve_library(adopted, "Library.Class"),
            program.resolve_library(own, "Library.Class"),
            "one object"
        );
        drop(share);
        if program_first {
            end(&mut program, own);
            assert_eq!(ends.load(Ordering::SeqCst), 0, "the task holds it");
            end(&mut task, adopted);
        } else {
            for (destructor, payload) in task.drain_live_library_objects() {
                bn_abi::run_library_destructor(destructor, payload);
            }
            assert_eq!(ends.load(Ordering::SeqCst), 0, "the program holds it");
            end(&mut program, own);
        }
        assert_eq!(ends.load(Ordering::SeqCst), 1);
    }
}

#[test]
fn the_share_of_a_task_that_never_runs_gives_the_object_up() {
    let ends = AtomicUsize::new(0);
    let mut program = ArcCore::new();
    let own = register(&mut program, &ends);
    let share = program.share_library(own).expect("live");
    end(&mut program, own);
    assert_eq!(ends.load(Ordering::SeqCst), 0, "the task may still run");
    drop(share);
    assert_eq!(ends.load(Ordering::SeqCst), 1);
}

#[test]
fn only_a_live_library_object_is_shared() {
    let ends = AtomicUsize::new(0);
    let mut core = ArcCore::new();
    let object = core.register("Box", 0, Site::default());
    assert!(core.share_library(object).is_none());
    assert!(core.share_library(ObjectId::from_bits(0)).is_none());
    let library = register(&mut core, &ends);
    end(&mut core, library);
    assert!(core.share_library(library).is_none());
}

#[test]
fn a_core_without_slots_adopts_nothing_and_ends_nothing() {
    let ends = AtomicUsize::new(0);
    let mut program = ArcCore::new();
    let own = register(&mut program, &ends);
    let share = program.share_library(own).expect("live");
    let mut full = ArcCore::new().with_max_slots(0);
    assert_eq!(
        full.adopt_library(&share, Site::default()),
        Err(ArcError::SlotsExhausted)
    );
    drop(share);
    assert_eq!(ends.load(Ordering::SeqCst), 0);
    end(&mut program, own);
    assert_eq!(ends.load(Ordering::SeqCst), 1);
}

#[test]
fn a_copied_core_is_not_one_more_holder() {
    let ends = AtomicUsize::new(0);
    let mut core = ArcCore::new();
    let own = register(&mut core, &ends);
    let backup = core.clone();
    end(&mut core, own);
    assert_eq!(ends.load(Ordering::SeqCst), 1);
    drop(backup);
    assert_eq!(ends.load(Ordering::SeqCst), 1);
}

#[test]
fn holders_that_leave_together_end_the_payload_once() {
    const TASKS: usize = 8;
    for _ in 0..200 {
        let ends = AtomicUsize::new(0);
        let mut program = ArcCore::new();
        let own = register(&mut program, &ends);
        let start = Barrier::new(TASKS + 1);
        std::thread::scope(|scope| {
            for _ in 0..TASKS {
                let share = program.share_library(own).expect("live");
                let start = &start;
                scope.spawn(move || {
                    let mut task = ArcCore::new();
                    let adopted = task.adopt_library(&share, Site::default()).expect("slot");
                    start.wait();
                    drop(share);
                    end(&mut task, adopted);
                });
            }
            start.wait();
            end(&mut program, own);
        });
        assert_eq!(ends.load(Ordering::SeqCst), 1);
    }
}

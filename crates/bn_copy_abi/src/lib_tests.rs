use super::*;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

#[derive(Default)]
struct Counter(Mutex<u32>);

static DROPPED: AtomicUsize = AtomicUsize::new(0);

#[derive(Default)]
struct Resource;

impl Drop for Resource {
    fn drop(&mut self) {
        DROPPED.fetch_add(1, Ordering::Relaxed);
    }
}

#[test]
fn a_task_copy_starts_empty_and_its_tables_end_with_it() {
    *table::<Counter>().0.lock().unwrap() = 7;
    let inner = run(|| {
        let fresh = *table::<Counter>().0.lock().unwrap();
        let _resource = table::<Resource>();
        *table::<Counter>().0.lock().unwrap() = 9;
        fresh
    });
    assert_eq!(inner, 0, "the task's copy starts with no table");
    assert_eq!(
        *table::<Counter>().0.lock().unwrap(),
        7,
        "the outer copy is back"
    );
    assert_eq!(
        DROPPED.load(Ordering::Relaxed),
        1,
        "the task's resource ended"
    );
}

#[test]
fn each_thread_runs_its_own_copy() {
    *table::<Counter>().0.lock().unwrap() = 3;
    let other = std::thread::spawn(|| *table::<Counter>().0.lock().unwrap())
        .join()
        .unwrap();
    assert_eq!(other, 0);
}

#[test]
fn a_copy_keeps_one_id_that_no_other_copy_gets() {
    let program = bn_copy_abi_id();
    assert_ne!(program, 0);
    assert_eq!(bn_copy_abi_id(), program);
    let (first, nested) = run(|| {
        let own = bn_copy_abi_id();
        let nested = run(|| bn_copy_abi_id());
        assert_eq!(bn_copy_abi_id(), own, "the nested copy gave the id back");
        (own, nested)
    });
    let second = run(|| bn_copy_abi_id());
    let elsewhere = std::thread::spawn(|| bn_copy_abi_id()).join().unwrap();
    assert_eq!(bn_copy_abi_id(), program);
    let ids = std::collections::BTreeSet::from([program, first, nested, second, elsewhere]);
    assert_eq!(ids.len(), 5, "{ids:?}");
}

static ENDED: Mutex<Vec<u64>> = Mutex::new(Vec::new());

extern "C" fn note_end(data: u64) {
    ENDED.lock().unwrap().push(data);
}

#[test]
fn the_actions_of_a_copy_run_once_when_it_ends_even_by_a_panic() {
    run(|| {
        at_end(note_end, 1);
        run(|| at_end(note_end, 2));
        assert_eq!(*ENDED.lock().unwrap(), [2], "only the inner copy ended");
        at_end(note_end, 3);
    });
    assert_eq!(*ENDED.lock().unwrap(), [2, 3, 1]);
    let unwound = std::panic::catch_unwind(|| {
        run(|| {
            at_end(note_end, 4);
            panic!("the task panics");
        });
    });
    assert!(unwound.is_err());
    assert_eq!(*ENDED.lock().unwrap(), [2, 3, 1, 4]);
}

/// Whether `table::<T>()` unwinds to its caller instead of aborting.
fn refused<T: Default + Send + Sync + 'static>() -> bool {
    std::panic::catch_unwind(|| drop(table::<T>())).is_err()
}

struct Unmade;

impl Default for Unmade {
    fn default() -> Self {
        std::panic::resume_unwind(Box::new("a table that cannot be made"))
    }
}

/// A table that asks for another one while it is made.
struct Nested;

impl Default for Nested {
    fn default() -> Self {
        *table::<Counter>().0.lock().unwrap() += 1;
        Self
    }
}

#[test]
fn a_table_that_cannot_be_made_fails_its_caller_only() {
    assert!(refused::<Unmade>());
    assert!(refused::<Unmade>(), "nothing of the first try was kept");
    *table::<Counter>().0.lock().unwrap() = 3;
    assert!(refused::<Nested>());
    assert_eq!(*table::<Counter>().0.lock().unwrap(), 3);
}

static TABLES_ENDED: AtomicUsize = AtomicUsize::new(0);

#[derive(Default)]
struct EndsBadly;

impl Drop for EndsBadly {
    fn drop(&mut self) {
        TABLES_ENDED.fetch_add(1, Ordering::Relaxed);
        std::panic::resume_unwind(Box::new("a table that cannot be ended"))
    }
}

#[derive(Default)]
struct EndsWell;

impl Drop for EndsWell {
    fn drop(&mut self) {
        TABLES_ENDED.fetch_add(1, Ordering::Relaxed);
    }
}

#[test]
fn a_table_whose_end_panics_does_not_stop_the_end_of_the_copy() {
    *table::<Counter>().0.lock().unwrap() = 5;
    let value = run(|| {
        drop(table::<EndsBadly>());
        drop(table::<EndsWell>());
        1
    });
    assert_eq!(value, 1);
    assert_eq!(TABLES_ENDED.load(Ordering::Relaxed), 2, "both tables ended");
    assert_eq!(
        *table::<Counter>().0.lock().unwrap(),
        5,
        "the outer copy is back"
    );
}

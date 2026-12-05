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

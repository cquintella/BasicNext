use super::*;
use std::collections::HashSet;
use std::sync::atomic::AtomicBool;
use std::thread::{self, ThreadId};
use std::time::Instant;

const WORKERS: usize = 2;
const IN_FLIGHT_MAX: usize = 8;
const CALLS: usize = 1000;
const SHORT: Duration = Duration::from_millis(1);

/// A resolver that does not answer until the test lets it.
struct Silence {
    open: AtomicBool,
    started: Mutex<HashSet<ThreadId>>,
    runs: AtomicUsize,
}

impl Silence {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            open: AtomicBool::new(false),
            started: Mutex::new(HashSet::new()),
            runs: AtomicUsize::new(0),
        })
    }

    fn lookup(self: &Arc<Self>) -> impl FnOnce() -> u32 + Send + use<> {
        let silence = Arc::clone(self);
        move || {
            silence.runs.fetch_add(1, Ordering::SeqCst);
            silence
                .started
                .lock()
                .unwrap()
                .insert(thread::current().id());
            while !silence.open.load(Ordering::Acquire) {
                thread::sleep(Duration::from_millis(1));
            }
            7
        }
    }
}

#[test]
fn many_timeouts_use_the_fixed_threads_and_leave_no_lookup_behind() {
    let pool = LookupPool::new(WORKERS, IN_FLIGHT_MAX).expect("start the pool");
    let silence = Silence::new();
    let mut refused = 0;
    for _ in 0..CALLS {
        match pool.run(SHORT, silence.lookup()) {
            Ok(None) => {}
            Err(Refusal::Full { .. }) => refused += 1,
            outcome => panic!("the resolver does not answer: {outcome:?}"),
        }
        // A cancelled lookup still in the queue holds its place, so the
        // queue never outgrows the ceiling while the workers are stalled.
        let queued = pool.shared.queue.lock().unwrap().len();
        assert!(
            queued <= IN_FLIGHT_MAX && pool.in_flight() <= IN_FLIGHT_MAX,
            "{queued} lookups queued, {} in flight, past the ceiling {IN_FLIGHT_MAX}",
            pool.in_flight()
        );
    }
    assert!(refused > 0, "a stalled resolver must reach the ceiling");
    // Release the silent lookups and let the queue drain.
    silence.open.store(true, Ordering::Release);
    let deadline = Instant::now() + Duration::from_secs(5);
    while pool.in_flight() > 0 && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(pool.in_flight(), 0, "places were not given back");
    // Only lookups that had started ran: at most one per worker was
    // running when its caller gave up; the queued ones were never started.
    assert!(
        silence.started.lock().unwrap().len() <= WORKERS,
        "more threads than workers ran a lookup"
    );
    assert!(
        silence.runs.load(Ordering::SeqCst) <= WORKERS,
        "{} lookups started; cancelled ones must not",
        silence.runs.load(Ordering::SeqCst)
    );
}

#[test]
fn the_ceiling_refuses_lookups_past_the_places_in_flight() {
    const CALLERS: usize = IN_FLIGHT_MAX + 4;
    const PATIENCE: Duration = Duration::from_secs(10);
    let pool = Arc::new(LookupPool::new(WORKERS, IN_FLIGHT_MAX).expect("start the pool"));
    let silence = Silence::new();
    let callers: Vec<_> = (0..CALLERS)
        .map(|_| {
            let pool = Arc::clone(&pool);
            let lookup = silence.lookup();
            thread::spawn(move || pool.run(PATIENCE, lookup))
        })
        .collect();
    // The refused callers return at once; the admitted ones wait.
    let deadline = Instant::now() + Duration::from_secs(5);
    while pool.in_flight() < IN_FLIGHT_MAX && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(pool.in_flight(), IN_FLIGHT_MAX);
    // Open the gate only once every refused caller has returned: a caller that
    // starts late would otherwise find a free place and be admitted.
    while callers.iter().filter(|c| c.is_finished()).count() < CALLERS - IN_FLIGHT_MAX
        && Instant::now() < deadline
    {
        thread::sleep(Duration::from_millis(5));
    }
    silence.open.store(true, Ordering::Release);
    let outcomes: Vec<_> = callers.into_iter().map(|c| c.join().unwrap()).collect();
    let refused = outcomes
            .iter()
            .filter(|outcome| matches!(outcome, Err(Refusal::Full { in_flight_max }) if *in_flight_max == IN_FLIGHT_MAX))
            .count();
    assert_eq!(refused, CALLERS - IN_FLIGHT_MAX);
}

#[test]
fn an_answer_in_time_is_returned_and_gives_its_place_back() {
    let pool = LookupPool::new(WORKERS, IN_FLIGHT_MAX).expect("start the pool");
    assert_eq!(pool.run(Duration::from_secs(5), || 42), Ok(Some(42)));
    let deadline = Instant::now() + Duration::from_secs(5);
    while pool.in_flight() > 0 && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(1));
    }
    // The place is given back when the worker drops the job, just after it
    // sends the answer: wait for that instead of racing it.
    let deadline = Instant::now() + Duration::from_secs(5);
    while pool.in_flight() > 0 && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(pool.in_flight(), 0);
}

#[test]
fn a_panicking_lookup_neither_kills_the_worker_nor_keeps_its_place() {
    let pool = LookupPool::new(1, IN_FLIGHT_MAX).expect("start the pool");
    // A generous deadline: the job panics at once, but unwinding with
    // RUST_BACKTRACE=1 on a loaded host can outlast a short one, which would
    // turn the lost worker into a timeout.
    let outcome = pool.run(Duration::from_secs(5), || -> u32 {
        panic!("a failing resolver");
    });
    assert_eq!(outcome, Err(Refusal::Lost));
    assert_eq!(pool.run(Duration::from_secs(5), || 1), Ok(Some(1)));
    // The second job's place is given back just after its answer is sent.
    let deadline = Instant::now() + Duration::from_secs(5);
    while pool.in_flight() > 0 && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(pool.in_flight(), 0);
}

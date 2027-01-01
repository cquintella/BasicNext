use super::*;
use std::cell::Cell;
use std::ptr::null_mut;

thread_local! {
    static SEEN: RefCell<Vec<(usize, u32, u32)>> = const { RefCell::new(Vec::new()) };
    static NESTED: Cell<bool> = const { Cell::new(false) };
}

fn payload(number: usize) -> *mut c_void {
    std::ptr::without_provenance_mut(number)
}

extern "C" fn record(payload: *mut c_void, line: u32, column: u32) {
    SEEN.with(|seen| seen.borrow_mut().push((payload.addr(), line, column)));
}

/// An object `n` whose fields hold `10 n + 1` and `10 n + 2`.
extern "C" fn object(held: *mut c_void, line: u32, column: u32) {
    record(held, line, column);
    let from = open();
    for field in 1..=2 {
        defer(
            Some(record),
            payload(held.addr() * 10 + field),
            line,
            column,
        );
    }
    close(from);
}

/// What a `DESTRUCTOR` does: a whole destruction inside a step.
extern "C" fn destructor(held: *mut c_void, line: u32, column: u32) {
    let from = open();
    object(payload(9), line, column);
    drain(i64::try_from(from).unwrap());
    record(held, line, column);
}

fn seen() -> Vec<usize> {
    SEEN.with(|seen| seen.take().into_iter().map(|(held, ..)| held).collect())
}

#[test]
fn the_fields_of_the_newest_object_are_released_first() {
    let from = open();
    for held in 1..=3 {
        defer(Some(object), payload(held), 1, 2);
    }
    let from = close(from);
    drain(from);
    assert_eq!(seen(), [1, 11, 12, 2, 21, 22, 3, 31, 32]);
    assert_eq!(open(), 0);
}

#[test]
fn a_destruction_inside_a_step_leaves_what_waits_below_it() {
    let from = open();
    defer(Some(destructor), payload(1), 1, 1);
    defer(Some(record), payload(2), 1, 1);
    drain(close(from));
    assert_eq!(seen(), [9, 91, 92, 1, 2]);
}

#[test]
fn an_object_that_holds_nothing_leaves_nothing_to_drain() {
    let from = open();
    defer(Some(record), null_mut(), 1, 1);
    defer(None, payload(1), 1, 1);
    assert_eq!(close(from), NONE_WAITS);
    assert_eq!(close(u64::MAX), NONE_WAITS);
    assert_eq!(close(from + 7), NONE_WAITS);
    drain(NONE_WAITS);
    assert!(seen().is_empty());
}

extern "C" fn same(expected: *mut c_void, _: u32, _: u32) {
    NESTED.set(crate::trap_abi::current_library_call_site().addr() == expected.addr());
}

#[test]
fn a_step_runs_with_the_call_site_of_its_release_and_gives_it_back() {
    let (inner, outer) = (c"inner".as_ptr(), c"outer".as_ptr());
    let before = crate::trap_abi::bn_rt_library_call_site(inner);
    let from = open();
    defer(Some(same), inner.cast_mut().cast(), 1, 1);
    crate::trap_abi::bn_rt_library_call_site(outer);
    drain(close(from));
    assert!(NESTED.get());
    assert_eq!(crate::trap_abi::bn_rt_library_call_site(before), outer);
}

#[test]
fn a_wide_object_gives_its_room_back() {
    let from = open();
    for held in 1..=KEPT_ENTRIES * 4 {
        defer(Some(record), payload(held), 1, 1);
    }
    drain(close(from));
    assert_eq!(seen().len(), KEPT_ENTRIES * 4);
    WAITING.with(|queue| assert!(queue.borrow().capacity() <= KEPT_ENTRIES));
}

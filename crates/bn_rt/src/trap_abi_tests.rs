use super::{RuntimeFailure, failure_text, fill};

fn unavailable() -> RuntimeFailure {
    RuntimeFailure {
        code: "HOST_CAPABILITY_UNAVAILABLE",
        facts: vec![("detail", "PrintAt requires a TTY".into())],
    }
}

#[test]
fn the_entry_for_the_recorded_code_is_printed() {
    let set = "OUTPUT_ERROR\u{1e}output: \u{1}message\u{2}\u{1d}HOST_CAPABILITY_UNAVAILABLE\u{1e}unavailable: \u{1}detail\u{2}";
    assert_eq!(
        failure_text(set, &unavailable()),
        "unavailable: PrintAt requires a TTY"
    );
}

#[test]
fn a_code_outside_the_set_falls_back_to_the_code_and_facts() {
    let expected = "error[HOST_CAPABILITY_UNAVAILABLE]: PrintAt requires a TTY";
    assert_eq!(
        failure_text("OUTPUT_ERROR\u{1e}output", &unavailable()),
        expected
    );
    assert_eq!(failure_text("", &unavailable()), expected);
}

#[test]
fn named_slots_take_the_recorded_facts() {
    assert_eq!(
        super::fill_named(
            "Index \u{1}index\u{2} is outside \u{1}context\u{2}.",
            &[("index", "(0, 1)".into()), ("context", "the window".into())]
        ),
        "Index (0, 1) is outside the window."
    );
}

#[test]
fn slots_take_the_runtime_facts() {
    assert_eq!(
        fill("Index \u{1}0 is outside vector (bound: \u{1}1).", [5, 3]),
        "Index 5 is outside vector (bound: 3)."
    );
    assert_eq!(fill("no slots", [0, 0]), "no slots");
}

/// The call site this thread has, left as it was.
fn call_site() -> *const std::ffi::c_char {
    let site = super::bn_rt_library_call_site(std::ptr::null());
    super::bn_rt_library_call_site(site);
    site
}

#[test]
fn a_diagnostic_in_a_run_ends_the_innermost_one_only() {
    super::bn_rt_run_enter();
    super::bn_rt_run_enter();
    assert_eq!(super::bn_rt_run_ended(), 0);
    super::report(
        c"error[INVALID_DATE]: Invalid date: x\n --> file".as_ptr(),
        [0; 2],
    );
    assert_eq!(super::bn_rt_run_ended(), 1);
    assert_eq!(
        super::take_ended().as_deref().map(super::diagnostic_cause),
        Some("INVALID_DATE: Invalid date: x".into())
    );
    super::bn_rt_run_leave();
    assert_eq!(super::bn_rt_run_ended(), 0, "the outer run goes on");
    super::bn_rt_run_leave();
    assert!(!super::has_trapped(), "the program goes on");
}

/// A run that ends inside a library member leaves its call site behind.
#[test]
fn a_run_begins_without_a_call_site_and_gives_the_callers_back() {
    let outer = c"outer".as_ptr();
    super::bn_rt_library_call_site(outer);
    super::bn_rt_run_enter();
    assert!(call_site().is_null());
    super::bn_rt_library_call_site(c"inner".as_ptr());
    super::bn_rt_run_leave();
    assert_eq!(call_site(), outer);
    super::bn_rt_library_call_site(std::ptr::null());
}

#[test]
fn a_cause_names_no_source_and_holds_no_terminator() {
    use super::diagnostic_cause;
    assert_eq!(
        diagnostic_cause("error[A]: b: c\0]: d\n --> main.bn:1:1"),
        "A: b: c\\0]: d"
    );
    assert_eq!(diagnostic_cause("no code"), "no code");
    assert_eq!(diagnostic_cause(""), "");
}

#[test]
fn a_task_keeps_the_library_member_captured_at_submission() {
    let launch = c"\x1f  \x1fBNProbe.Launch\x1f".as_ptr();
    super::bn_rt_library_call_site(launch);
    let context = crate::task_abi::bn_rt_task_share(std::ptr::null(), 0);
    assert!(!context.is_null());
    super::bn_rt_library_call_site(std::ptr::null());

    crate::task_abi::bn_rt_library_task_enter(context);
    assert_eq!(super::called_member().as_deref(), Some("BNProbe.Launch"));
    super::bn_rt_run_leave();
    assert!(super::called_member().is_none());
    crate::task_abi::bn_rt_task_share_drop(context);
}

#[test]
fn an_explicit_library_member_takes_priority_over_an_implicit_destructor() {
    super::bn_rt_library_destructor(c"BNProbe.Held.DESTRUCTOR".as_ptr());
    assert_eq!(
        super::called_member().as_deref(),
        Some("BNProbe.Held.DESTRUCTOR")
    );
    super::bn_rt_library_call_site(c"\x1f  \x1fBNProbe.Visit\x1f".as_ptr());
    assert_eq!(super::called_member().as_deref(), Some("BNProbe.Visit"));
    super::bn_rt_library_call_site(std::ptr::null());
    super::bn_rt_library_destructor(std::ptr::null());
}

#[test]
fn panic_boundary_core_trap_entries_answer_a_failure() {
    super::LAST_FAILURE.with(|last| {
        let _held = last.borrow_mut();
        assert_eq!(super::bn_rt_failed(), 1);
        assert_eq!(super::bn_rt_region_length(u64::MAX, -1, 4), 1);
        super::bn_rt_trap_report_failure(std::ptr::null());
    });
    super::RUNS.with(|runs| {
        let _held = runs.borrow_mut();
        super::bn_rt_run_enter();
        super::bn_rt_run_leave();
    });
    super::ENDED.with(|ended| {
        let _held = ended.borrow_mut();
        assert_eq!(super::bn_rt_run_ended(), 0);
        let mut error = super::BnCallbackError::empty();
        assert_eq!(
            super::bn_rt_task_failed(&raw mut error),
            super::STATUS_TASK_FAILED.cast_unsigned()
        );
    });
}

/// A run begun while a diagnostic ends the one around it: what it calls is left
/// out, and the outer diagnostic is still there after it.
#[test]
fn a_diagnostic_that_ends_a_run_survives_a_run_begun_meanwhile() {
    super::bn_rt_run_enter();
    assert!(!super::refuses_callbacks());
    super::report(
        c"error[INVALID_DATE]: Invalid date: x\n --> file".as_ptr(),
        [0; 2],
    );
    assert!(super::refuses_callbacks());
    super::bn_rt_run_enter();
    assert!(super::refuses_callbacks());
    super::bn_rt_run_leave();
    assert_eq!(
        super::take_ended().as_deref().map(super::diagnostic_cause),
        Some("INVALID_DATE: Invalid date: x".into())
    );
    super::bn_rt_run_leave();
    assert!(!super::refuses_callbacks());
}

#[test]
fn callbacks_are_refused_while_a_finished_program_is_taken_down() {
    super::taking_down(|| {
        super::taking_down(|| ());
        assert!(super::refuses_callbacks());
    });
    assert!(!super::refuses_callbacks());
}

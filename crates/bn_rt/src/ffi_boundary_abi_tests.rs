use super::{completes, end_after, guarded};

#[test]
fn a_panic_inside_the_boundary_returns_the_failure_value() {
    let status = guarded(-1, || {
        std::panic::resume_unwind(Box::new("a failing body"));
    });
    assert_eq!(status, -1);
}

#[test]
fn a_body_that_returns_gives_its_own_value() {
    assert_eq!(guarded(-1, || 7), 7);
}

/// A library object whose last reference is gone, and its destructor taken.
fn object_under_destruction() -> (crate::arc::ArcCore, crate::arc::ObjectId) {
    extern "C" fn nothing(_: *mut std::ffi::c_void) {}
    let site = crate::arc::Site::default();
    let mut core = crate::arc::ArcCore::new();
    let id = core.register_library("Probe".into(), 0, Some(nothing), site);
    assert!(core.release(id, site).expect("release the only reference"));
    assert!(core.end_library_object(id).is_some());
    (core, id)
}

#[test]
fn arc_release_panic_completes_destroy() {
    for panics in [false, true] {
        let (mut core, id) = object_under_destruction();
        let ended = end_after(
            || assert!(!panics, "the step before the end"),
            || core.finish_destroy(id).is_ok(),
        );
        assert_eq!(ended, if panics { None } else { Some(true) });
        assert!(
            core.finish_destroy(id).is_err(),
            "the object was ended once (panics: {panics})"
        );
    }
}

#[test]
fn arc_release_panic_completes_destroy_of_the_next_object() {
    let mut ran = Vec::new();
    for step in 0..3 {
        let done = completes(std::panic::AssertUnwindSafe(|| {
            assert!(step != 1, "the second one");
            ran.push(step);
        }));
        assert_eq!(done, step != 1);
    }
    assert_eq!(ran, [0, 2]);
}

#[test]
fn panic_boundary_core_entry_without_a_failure_answer_ends_the_program() {
    const CHILD: &str = "BN_PANIC_BOUNDARY_END_CHILD";
    const NAME: &str = "ffi_boundary_abi::tests::panic_boundary_core_entry_without_a_failure_answer_ends_the_program";
    if std::env::var_os(CHILD).is_some() {
        let length: i32 = super::guarded_or_end(|| panic!("the body of an entry"));
        panic!("an answer was made up: {length}");
    }
    assert_eq!(super::guarded_or_end(|| 7), 7);
    let result = std::process::Command::new(std::env::current_exe().expect("test exe"))
        .args(["--exact", NAME, "--nocapture"])
        .env(CHILD, "1")
        .output()
        .expect("spawn the child");
    let stderr = String::from_utf8_lossy(&result.stderr);
    assert_eq!(result.status.code(), Some(1), "{stderr}");
    assert!(stderr.contains("the body of an entry"), "{stderr}");
    assert!(stderr.contains("error[INVALID_IR]"), "{stderr}");
    assert!(!stderr.contains("made up"), "{stderr}");
}

#[test]
fn panic_boundary_host_entry_records_the_error_its_caller_takes() {
    let _ = crate::take_error_report();
    assert_eq!(super::guarded_or_report(3, || 0), 0);
    assert!(crate::take_error_report().2.is_empty());
    let status = super::guarded_or_report(3, || {
        std::panic::resume_unwind(Box::new("a failing body"));
    });
    assert_eq!(status, 3);
    assert_eq!(
        crate::take_error_report().2,
        bn_catalog::text("memory", "runtime.panicked")
    );
}

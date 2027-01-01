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

use super::guarded;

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

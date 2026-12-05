#[test]
fn trap_texts_are_the_catalog_entries() {
    assert_eq!(
        super::FOR_STEP_ZERO,
        bn_catalog::text("frontend", "msg.for_step_cannot_be_zero")
    );
    assert_eq!(
        super::FLOAT64_TO_FLOAT32,
        bn_catalog::text("frontend", "msg.float64_value_does_not_fit_float32")
    );
    assert_eq!(
        super::EXIT_CODE_RANGE,
        bn_catalog::text("frontend", "msg.exit_code_must_be_in_0_255")
    );
}

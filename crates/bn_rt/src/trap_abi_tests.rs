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

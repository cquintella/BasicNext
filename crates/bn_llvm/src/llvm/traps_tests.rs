use super::{decode, hex, unhex};

#[test]
fn trap_payload_round_trips_to_the_diagnostic() {
    let payload = "INDEX_OUT_OF_BOUNDS\u{1f}0\u{1f}0\u{1f}10\u{1f}2\u{1f}3\u{1f}0\u{1f}0\u{1f}14\u{1f}2\u{1f}7\u{1f}index\u{1e}\u{1}0\u{1f}bound\u{1e}\u{1}1\u{1f}context\u{1e}vector\u{1f}cause\u{1e}the index is negative or greater than the available length\u{1f}help\u{1e}use an index in the range zero through bound minus one";
    assert_eq!(unhex(&hex(payload)).as_deref(), Some(payload));
    let diagnostic = decode(payload).expect("decodes");
    assert_eq!(diagnostic.code, "INDEX_OUT_OF_BOUNDS");
    assert_eq!(diagnostic.span.start().line, 2);
    let message = crate::ir::LlvmGlobal::text(".bn_trap_1", "a\"b\n", true);
    assert!(
        message
            .to_string()
            .ends_with("[5 x i8] c\"a\\22b\\0A\\00\"")
    );
}

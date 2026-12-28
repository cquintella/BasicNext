use super::{net_address, slots};
use bn_value::{RecordValue, Value};

#[test]
fn malformed_address_shape_returns_diagnostic() {
    let value = Value::Record {
        record: RecordValue::new(
            "HOST.Net.Address",
            vec![Value::String("127.0.0.1".into()), Value::Null],
        ),
    };
    let error = net_address(&value, bn_source::Span::unknown())
        .expect_err("extra address slot must be rejected");
    assert_eq!(error.code, "TYPE_MISMATCH");
}

#[test]
fn provider_slot_contract_declares_exact_shapes() {
    assert_eq!(slots::field_count("HOST.Net.Address"), Some(1));
    assert_eq!(slots::field_count("HOST.Net.Endpoint"), Some(2));
    assert_eq!(slots::field_count("HOST.Net.CIDR"), Some(2));
    assert_eq!(slots::field_count("unrecognized"), None);
}

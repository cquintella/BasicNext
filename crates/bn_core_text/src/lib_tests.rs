use super::*;

/// `VAL` results are exact parses, so equal bits are the right check.
fn same(left: f64, right: f64) -> bool {
    left.to_bits() == right.to_bits()
}

#[test]
fn parse_val_matches_spec() {
    assert!(same(parse_val("123"), 123.0));
    assert!(same(parse_val("  -45.67abc"), -45.67));
    assert!(same(parse_val("+0.5"), 0.5));
    assert!(same(parse_val("+2"), 2.0));
    assert!(same(parse_val("3,14"), 3.0));
    assert!(same(parse_val("1e10"), 1.0));
    assert!(same(parse_val("0x10"), 0.0));
    assert!(same(parse_val("0.0.1"), 0.0));
    assert!(same(parse_val("INF"), 0.0));
    assert!(same(parse_val("NAN"), 0.0));
    assert!(same(parse_val("  +"), 0.0));
    assert!(same(parse_val("-.foo"), 0.0));
    assert!(same(parse_val("abc"), 0.0));
    assert!(same(parse_val(""), 0.0));
}

#[test]
fn timezone_id_check() {
    assert!(is_timezone_id("UTC"));
    assert!(is_timezone_id("America/Sao_Paulo"));
    assert!(!is_timezone_id("InvalidZone"));
}

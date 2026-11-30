use super::*;

#[test]
fn parse_date_works() {
    assert_eq!(parse_date("1970-01-01"), Some(0));
    assert_eq!(parse_date("2024-02-29"), Some(19782));
    assert_eq!(parse_date("2023-02-29"), None);
    assert_eq!(parse_date("invalid"), None);
}

#[test]
fn parse_hms_works() {
    assert_eq!(parse_hms("00:00:00.000", true), Some(0));
    assert_eq!(parse_hms("01:02:03.004", true), Some(3_723_004));
    assert_eq!(parse_hms("01:02:03", false), Some(3_723_000));
    assert_eq!(parse_hms("01:02:03", true), None);
}

#[test]
fn parse_rfc3339_works() {
    assert_eq!(parse_rfc3339("1970-01-01T00:00:00.000Z"), Some(0));
    assert_eq!(parse_rfc3339("1970-01-01T01:00:00.000+01:00"), Some(0));
}

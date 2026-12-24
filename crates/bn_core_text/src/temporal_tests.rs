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

/// A character of several bytes at any position is a wrong text.
#[test]
fn a_character_of_several_bytes_is_refused() {
    for good in ["12:34:56.789", "12:34:56"] {
        for at in 0..good.len() {
            for wide in ["é", "€", "😀"] {
                let mut text = good.to_owned();
                text.replace_range(at..=at, wide);
                for millis in [true, false] {
                    assert_eq!(parse_hms(&text, millis), None, "{text}");
                }
                let stamp = format!("2026-01-01T{text}Z");
                assert_eq!(parse_rfc3339(&stamp), None, "{stamp}");
            }
        }
    }
    for at in 0..10 {
        let mut text = "2026-01-01".to_owned();
        text.replace_range(at..=at, "€");
        assert_eq!(parse_date(&text), None, "{text}");
    }
}

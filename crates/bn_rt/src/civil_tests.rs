use super::{CivilDate, civil_from_days, days_from_civil, format_rfc3339, rfc3339, split};

#[test]
fn rfc3339_is_canonical_utc_with_milliseconds() {
    assert_eq!(format_rfc3339(0), "1970-01-01T00:00:00.000Z");
    // 2026-09-28T11:05:03.042Z
    assert_eq!(
        format_rfc3339(1_790_593_503_042),
        "2026-09-28T11:05:03.042Z"
    );
    assert_eq!(format_rfc3339(-1), "1969-12-31T23:59:59.999Z");
}

#[test]
fn dates_round_trip_and_the_range_is_0001_to_9999() {
    for (year, month, day) in [(1, 1, 1), (1970, 1, 1), (2024, 2, 29), (9999, 12, 31)] {
        let days = days_from_civil(year, month, day).expect("a real date");
        assert_eq!(civil_from_days(days), CivilDate { year, month, day });
    }
    assert_eq!(days_from_civil(2023, 2, 29), None);
    assert_eq!(days_from_civil(10_000, 1, 1), None);
    assert_eq!(split(400_000_000_000_000), None);
    assert_eq!(rfc3339(400_000_000_000_000), None);
}

use super::*;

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

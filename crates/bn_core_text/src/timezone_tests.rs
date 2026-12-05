use super::*;

#[test]
fn utc_offset_and_formatting() {
    assert_eq!(timezone_offset("UTC", 0), Some(0));
    assert_eq!(timezone_is_dst("UTC", 0), Some(false));
    assert_eq!(
        format_at_zone(0, "UTC"),
        Some("1970-01-01T00:00:00.000Z".into())
    );
}

#[test]
fn america_sao_paulo_without_dst_in_2026() {
    // 2026-08-22 10:20:30.000 UTC
    let (days, millis) = (20687, 37_230_000);
    let ts = totimestamp(days, millis);
    assert_eq!(timezone_offset("America/Sao_Paulo", ts), Some(-3 * 3600));
    assert_eq!(timezone_is_dst("America/Sao_Paulo", ts), Some(false));
    // Local time: 10:20:30 - 3h = 07:20:30.000-03:00
    assert_eq!(
        format_at_zone(ts, "America/Sao_Paulo"),
        Some("2026-08-22T07:20:30.000-03:00".into())
    );

    // Round trip from local
    let local_days = days_from_civil(2026, 8, 22).unwrap();
    let local_millis = (7 * 3600 + 20 * 60 + 30) * 1000;
    let converted = timestamp_from_local(local_days, local_millis, "America/Sao_Paulo");
    assert_eq!(converted, Some(ts));
}

#[test]
fn europe_london_summer_and_winter() {
    // Winter: 2026-01-15 12:00:00 UTC (GMT, offset 0, DST false)
    let winter_days = days_from_civil(2026, 1, 15).unwrap();
    let winter_ts = totimestamp(winter_days, 12 * 3600 * 1000);
    assert_eq!(timezone_offset("Europe/London", winter_ts), Some(0));
    assert_eq!(timezone_is_dst("Europe/London", winter_ts), Some(false));
    assert_eq!(
        format_at_zone(winter_ts, "Europe/London"),
        Some("2026-01-15T12:00:00.000Z".into())
    );

    // Summer: 2026-07-15 12:00:00 UTC (BST, offset +3600, DST true)
    let summer_days = days_from_civil(2026, 7, 15).unwrap();
    let summer_ts = totimestamp(summer_days, 12 * 3600 * 1000);
    assert_eq!(timezone_offset("Europe/London", summer_ts), Some(3600));
    assert_eq!(timezone_is_dst("Europe/London", summer_ts), Some(true));
    assert_eq!(
        format_at_zone(summer_ts, "Europe/London"),
        Some("2026-07-15T13:00:00.000+01:00".into())
    );
}

#[test]
fn america_new_york_summer_and_winter() {
    // Winter: 2026-01-15 12:00:00 UTC (EST, offset -5h = -18000, DST false)
    let winter_days = days_from_civil(2026, 1, 15).unwrap();
    let winter_ts = totimestamp(winter_days, 12 * 3600 * 1000);
    assert_eq!(timezone_offset("America/New_York", winter_ts), Some(-18000));
    assert_eq!(timezone_is_dst("America/New_York", winter_ts), Some(false));
    assert_eq!(
        format_at_zone(winter_ts, "America/New_York"),
        Some("2026-01-15T07:00:00.000-05:00".into())
    );

    // Summer: 2026-07-15 12:00:00 UTC (EDT, offset -4h = -14400, DST true)
    let summer_days = days_from_civil(2026, 7, 15).unwrap();
    let summer_ts = totimestamp(summer_days, 12 * 3600 * 1000);
    assert_eq!(timezone_offset("America/New_York", summer_ts), Some(-14400));
    assert_eq!(timezone_is_dst("America/New_York", summer_ts), Some(true));
    assert_eq!(
        format_at_zone(summer_ts, "America/New_York"),
        Some("2026-07-15T08:00:00.000-04:00".into())
    );
}

#[test]
fn asia_tokyo_constant_offset() {
    let days = days_from_civil(2026, 5, 1).unwrap();
    let ts = totimestamp(days, 12 * 3600 * 1000);
    assert_eq!(timezone_offset("Asia/Tokyo", ts), Some(9 * 3600));
    assert_eq!(timezone_is_dst("Asia/Tokyo", ts), Some(false));
    assert_eq!(
        format_at_zone(ts, "Asia/Tokyo"),
        Some("2026-05-01T21:00:00.000+09:00".into())
    );
}

#[test]
fn etc_gmt_offset_parsing() {
    assert_eq!(timezone_offset("Etc/GMT+3", 0), Some(-3 * 3600));
    assert_eq!(timezone_offset("Etc/GMT-5", 0), Some(5 * 3600));
}

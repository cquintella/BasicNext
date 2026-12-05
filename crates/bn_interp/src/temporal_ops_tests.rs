// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! The temporal built-ins called with values: every function answers the
//! documented result, and a wrong argument count or type is refused.

use bn_types::IntegerType;
use bn_value::{Value, shared_string};

use super::{is_temporal_builtin, temporal_call};
use crate::default_span;

fn text(value: &str) -> Value {
    Value::String(shared_string(value))
}

fn timestamp(value: i128) -> Value {
    Value::Integer(value, IntegerType::Int64)
}

fn call(name: &str, arguments: &[Value]) -> Result<Value, String> {
    temporal_call(name, arguments, default_span()).map_err(|error| error.code.to_string())
}

#[test]
fn the_nine_temporal_names_are_built_in_and_nothing_else_is() {
    for name in [
        "Date.Parse",
        "Time.Parse",
        "TimeZone.Parse",
        "TimeZone.Offset",
        "TimeZone.IsDST",
        "Timestamp.Parse",
        "Timestamp.Format",
        "Timestamp.AtZone",
        "Timestamp.FromLocal",
    ] {
        assert!(is_temporal_builtin(name), "{name}");
    }
    assert!(!is_temporal_builtin("Date.Format"));
    assert!(!is_temporal_builtin("Parse"));
    assert!(call("Date.Format", &[]).is_err());
}

#[test]
fn parsing_builds_the_value_of_each_temporal_kind() {
    assert!(matches!(
        call("Date.Parse", &[text("1970-01-02")]),
        Ok(Value::Date(1))
    ));
    assert!(matches!(
        call("Time.Parse", &[text("00:00:01.000")]),
        Ok(Value::Time(_))
    ));
    match call("TimeZone.Parse", &[text("Asia/Tokyo")]) {
        Ok(Value::TimeZone(name)) => assert_eq!(name.as_ref(), "Asia/Tokyo"),
        other => panic!("{other:?}"),
    }
    match call("Timestamp.Parse", &[text("1970-01-01T00:00:01.500Z")]) {
        Ok(Value::Integer(1500, IntegerType::Int64)) => {}
        other => panic!("{other:?}"),
    }
    match call("Timestamp.Format", &[timestamp(1500)]) {
        Ok(Value::String(formatted)) => assert_eq!(formatted.as_ref(), "1970-01-01T00:00:01.500Z"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn invalid_text_is_refused_with_the_code_of_its_kind() {
    let refusal = |name: &str, input: &str| call(name, &[text(input)]).err();
    assert_eq!(
        refusal("Date.Parse", "1970-02-30"),
        Some("INVALID_DATE".to_string())
    );
    assert_eq!(
        refusal("Time.Parse", "24:00:00.000"),
        Some("INVALID_TIME".to_string())
    );
    assert_eq!(
        refusal("TimeZone.Parse", "no zone"),
        Some("INVALID_TIMEZONE".to_string())
    );
    assert_eq!(
        refusal("Timestamp.Parse", "soon"),
        Some("PARSE_ERROR".to_string())
    );
}

#[test]
fn zone_offsets_and_daylight_saving_follow_the_timestamp() {
    let tokyo = Value::TimeZone(shared_string("Asia/Tokyo"));
    let new_york = Value::TimeZone(shared_string("America/New_York"));
    let january = timestamp(1_704_110_400_000);
    let july = timestamp(1_719_835_200_000);
    assert!(matches!(
        call("TimeZone.Offset", &[tokyo.clone(), january.clone()]),
        Ok(Value::Integer(32400, _))
    ));
    assert!(matches!(
        call("TimeZone.Offset", &[new_york.clone(), january.clone()]),
        Ok(Value::Integer(-18000, _))
    ));
    assert!(matches!(
        call("TimeZone.Offset", &[new_york.clone(), july.clone()]),
        Ok(Value::Integer(-14400, _))
    ));
    assert!(matches!(
        call("TimeZone.IsDST", &[new_york.clone(), july.clone()]),
        Ok(Value::Boolean(true))
    ));
    assert!(matches!(
        call("TimeZone.IsDST", &[new_york.clone(), january.clone()]),
        Ok(Value::Boolean(false))
    ));
    match call("Timestamp.AtZone", &[july.clone(), new_york.clone()]) {
        Ok(Value::String(local)) => assert_eq!(local.as_ref(), "2024-07-01T08:00:00.000-04:00"),
        other => panic!("{other:?}"),
    }
    let date = call("Date.Parse", &[text("2024-07-01")]).unwrap();
    let time = call("Time.Parse", &[text("08:00:00.000")]).unwrap();
    match call("Timestamp.FromLocal", &[date, time, new_york]) {
        Ok(Value::Integer(utc, IntegerType::Int64)) => assert_eq!(utc, 1_719_835_200_000),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_wrong_argument_count_or_type_is_refused_for_every_function() {
    let zone = Value::TimeZone(shared_string("UTC"));
    for (name, arguments) in [
        ("Date.Parse", vec![]),
        ("Date.Parse", vec![timestamp(1)]),
        ("Time.Parse", vec![timestamp(1)]),
        ("TimeZone.Parse", vec![timestamp(1)]),
        ("Timestamp.Parse", vec![timestamp(1)]),
        ("Timestamp.Format", vec![text("x")]),
        ("Timestamp.Format", vec![]),
        ("TimeZone.Offset", vec![zone.clone()]),
        ("TimeZone.Offset", vec![text("UTC"), timestamp(0)]),
        ("TimeZone.Offset", vec![zone.clone(), text("now")]),
        ("TimeZone.IsDST", vec![zone.clone()]),
        ("TimeZone.IsDST", vec![timestamp(0), timestamp(0)]),
        ("Timestamp.AtZone", vec![timestamp(0)]),
        ("Timestamp.AtZone", vec![text("x"), zone.clone()]),
        ("Timestamp.FromLocal", vec![Value::Date(0), Value::Time(0)]),
        (
            "Timestamp.FromLocal",
            vec![text("d"), Value::Time(0), zone.clone()],
        ),
    ] {
        assert!(
            call(name, &arguments).is_err(),
            "{name} with {} arguments",
            arguments.len()
        );
    }
}

#[test]
fn a_well_shaped_unknown_zone_parses_and_every_operation_that_needs_its_rules_refuses_it() {
    let unknown =
        call("TimeZone.Parse", &[text("Not/AZone")]).expect("Parse checks the shape only");
    let when = timestamp(1_719_835_200_000);
    let date = call("Date.Parse", &[text("2024-07-01")]).unwrap();
    let time = call("Time.Parse", &[text("08:00:00.000")]).unwrap();
    for (name, arguments) in [
        ("TimeZone.Offset", vec![unknown.clone(), when.clone()]),
        ("TimeZone.IsDST", vec![unknown.clone(), when.clone()]),
        ("Timestamp.AtZone", vec![when, unknown.clone()]),
        ("Timestamp.FromLocal", vec![date, time, unknown]),
    ] {
        assert_eq!(
            call(name, &arguments).err(),
            Some("INVALID_TIMEZONE".to_string()),
            "{name}"
        );
    }
}

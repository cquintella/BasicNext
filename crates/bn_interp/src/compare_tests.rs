// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Value equality, the `IS` test and the value-to-type match, over values
//! built by hand: each pair of kinds and each test word has its own check.

use std::collections::HashMap;

use bn_ir::ModuleId;
use bn_types::{FloatType, IntegerType, Type, class_model::ClassModel, test_word::TestWord};
use bn_value::{RecordValue, Value, shared_string};

use super::{equals, is_value, is_value_in_module, value_matches_type};

fn int(value: i128) -> Value {
    Value::Integer(value, IntegerType::Int32)
}

fn float(value: f64) -> Value {
    Value::Float(value, FloatType::Float64)
}

fn text(value: &str) -> Value {
    Value::String(shared_string(value))
}

fn is(value: &Value, test: &str) -> bool {
    is_value(value, test, &ClassModel::new(), None)
}

#[test]
fn numbers_compare_across_integer_and_float_kinds() {
    assert!(equals(&int(3), &Value::Integer(3, IntegerType::Int64)));
    assert!(!equals(&int(3), &int(4)));
    assert!(equals(&int(3), &float(3.0)));
    assert!(equals(&float(3.0), &int(3)));
    assert!(!equals(&float(3.5), &int(3)));
    assert!(equals(&float(0.5), &float(0.5)));
    assert!(
        !equals(&float(f64::NAN), &float(f64::NAN)),
        "NAN equals nothing"
    );
}

#[test]
fn text_booleans_and_the_unit_values_compare_by_value() {
    assert!(equals(&text("a"), &text("a")));
    assert!(!equals(&text("a"), &text("b")));
    assert!(equals(&Value::Boolean(true), &Value::Boolean(true)));
    assert!(!equals(&Value::Boolean(true), &Value::Boolean(false)));
    for unit in [
        Value::Null,
        Value::NotAvailable,
        Value::EndOfFile,
        Value::HostConsole,
    ] {
        assert!(equals(&unit, &unit.clone()));
    }
    assert!(!equals(&Value::Null, &Value::NotAvailable));
    assert!(!equals(&int(0), &Value::Null));
    assert!(!equals(&text("1"), &int(1)), "a string is never a number");
}

#[test]
fn identities_dates_and_zones_compare_by_what_names_them() {
    assert!(equals(&Value::File(3), &Value::File(3)));
    assert!(!equals(&Value::File(3), &Value::File(4)));
    assert!(equals(&Value::Date(10), &Value::Date(10)));
    assert!(!equals(&Value::Date(10), &Value::Date(11)));
    assert!(equals(&Value::Time(5), &Value::Time(5)));
    assert!(equals(
        &Value::TimeZone(shared_string("UTC")),
        &Value::TimeZone(shared_string("UTC"))
    ));
    assert!(!equals(
        &Value::TimeZone(shared_string("UTC")),
        &Value::TimeZone(shared_string("Asia/Tokyo"))
    ));
    assert!(equals(
        &Value::Function(shared_string("f")),
        &Value::Function(shared_string("f"))
    ));
    assert!(equals(
        &Value::Handle {
            type_name: shared_string("T")
        },
        &Value::Handle {
            type_name: shared_string("T")
        }
    ));
    let library = |id| Value::library_handle(shared_string("Lib"), shared_string("Counter"), id);
    assert!(equals(&library(1), &library(1)));
    assert!(!equals(&library(1), &library(2)));
}

#[test]
fn errors_compare_by_code_and_message_and_vectors_by_their_elements() {
    let error = |code, message: &str| Value::Error {
        code,
        message: shared_string(message),
        detail: None,
    };
    assert!(equals(&error(1, "x"), &error(1, "x")));
    assert!(!equals(&error(1, "x"), &error(2, "x")));
    assert!(!equals(&error(1, "x"), &error(1, "y")));
    let vector = |items: &[i128]| Value::vector(items.iter().map(|item| int(*item)).collect());
    assert!(equals(&vector(&[1, 2]), &vector(&[1, 2])));
    assert!(!equals(&vector(&[1, 2]), &vector(&[1, 3])));
    assert!(!equals(&vector(&[1, 2]), &vector(&[1, 2, 3])));
}

#[test]
fn records_compare_by_type_and_each_field() {
    let record = |name: &str, fields: Vec<Value>| Value::Record {
        record: RecordValue::new(name, fields),
    };
    assert!(equals(
        &record("P", vec![int(1), int(2)]),
        &record("P", vec![int(1), int(2)])
    ));
    assert!(!equals(
        &record("P", vec![int(1), int(2)]),
        &record("P", vec![int(1), int(3)])
    ));
    assert!(!equals(
        &record("P", vec![int(1)]),
        &record("Q", vec![int(1)])
    ));
    assert!(!equals(
        &record("P", vec![int(1)]),
        &record("P", vec![int(1), int(2)])
    ));
}

#[test]
fn the_special_float_and_unit_test_words_match_only_their_values() {
    assert!(is(&float(f64::NAN), "NAN"));
    assert!(!is(&float(1.0), "NAN"));
    assert!(is(&float(f64::INFINITY), "INF"));
    assert!(is(&float(f64::NEG_INFINITY), "-INF"));
    assert!(!is(&float(f64::NEG_INFINITY), "INF"));
    assert!(is(&Value::Null, "NULL"));
    assert!(!is(&int(0), "NULL"));
    assert!(is(&Value::NotAvailable, "NA"));
    assert!(is(&Value::EndOfFile, "EOF"));
    let error = Value::Error {
        code: 1,
        message: shared_string("m"),
        detail: None,
    };
    assert!(is(&error, "Error"));
    assert!(!is(&text("m"), "Error"));
    assert!(is(&Value::Date(1), "DATE"));
    assert!(is(&Value::Time(1), "TIME"));
    assert!(is(&Value::TimeZone(shared_string("UTC")), "TIMEZONE"));
    assert!(!is(&Value::Date(1), "TIME"));
}

#[test]
fn a_scalar_test_matches_the_exact_kind_and_nothing_wider() {
    assert!(is(&Value::Integer(1, IntegerType::Int32), "INT32"));
    assert!(!is(&Value::Integer(1, IntegerType::Int32), "INT64"));
    assert!(is(&Value::Float(1.0, FloatType::Float32), "FLOAT32"));
    assert!(is(&Value::Boolean(true), "BOOLEAN"));
    assert!(is(&text("x"), "STRING"));
    assert!(!is(&Value::Null, "STRING"));
}

#[test]
fn a_fixed_vector_test_checks_the_length_and_every_element() {
    let ints = Value::vector(vec![int(1), int(2), int(3)]);
    assert!(is(&ints, "INT32[3]"));
    assert!(!is(&ints, "INT32[2]"));
    assert!(!is(&Value::vector(vec![int(1), text("x")]), "INT32[2]"));
    let rows = Value::vector(vec![ints.clone(), ints]);
    assert!(is(&rows, "INT32[2][3]"));
}

#[test]
fn an_object_matches_its_class_its_bases_and_its_interfaces() {
    let mut classes = ClassModel::new();
    classes.add_base("Dog", "Animal");
    classes.add_interface("Dog", "Speaker");
    let dog = Value::Object {
        handle: bn_value::Handle::new(1, 0),
        class: shared_string("Dog"),
    };
    assert!(is_value(&dog, "Dog", &classes, None));
    assert!(is_value(&dog, "Animal", &classes, None));
    assert!(is_value(&dog, "Speaker", &classes, None));
    assert!(!is_value(&dog, "Cat", &classes, None));
    let record = Value::Record {
        record: RecordValue::new("#1.Point", vec![]),
    };
    // `Point` alone is a type of the program, not of module 1.
    assert!(!is_value(&record, "Point", &classes, None));
    assert!(is_value(&record, "#1.Point", &classes, None));
    assert!(!is_value(&record, "Circle", &classes, None));
}

#[test]
fn host_resources_match_their_canonical_type_names() {
    assert!(is(&Value::TcpStream(1), "HOST.Net.TCPStream"));
    assert!(is(&Value::TcpListener(1), "HOST.Net.TCPListener"));
    assert!(is(&Value::UdpSocket(1), "HOST.Net.UDPSocket"));
    assert!(!is(&Value::TcpStream(1), "HOST.Net.UDPSocket"));
    assert!(is(&Value::File(1), "FS.File"));
    assert!(is(&Value::File(1), "Files.File"));
    assert!(!is(&Value::File(1), "#1.File"));
    let library = Value::library_handle(shared_string("BNJson"), shared_string("Document"), 1);
    let modules = HashMap::from([(ModuleId(2), "BNJson".to_owned())]);
    let holds = |test| is_value_in_module(&library, test, &ClassModel::new(), &modules, &[], None);
    assert!(holds("#2.Document"));
    // Types of the program and of another module with the name of the class.
    assert!(!holds("Document"));
    assert!(!holds("#3.Document"));
    assert!(!holds("#2.Other"));
}

#[test]
fn a_value_matches_the_declared_type_of_its_kind() {
    assert!(value_matches_type(
        &int(1),
        &Type::Integer(IntegerType::Int32)
    ));
    assert!(value_matches_type(
        &float(1.0),
        &Type::Float(FloatType::Float64)
    ));
    assert!(value_matches_type(&Value::Boolean(true), &Type::Boolean));
    assert!(value_matches_type(&text("x"), &Type::String));
    assert!(value_matches_type(&Value::Null, &Type::Null));
    assert!(value_matches_type(
        &Value::Null,
        &Type::Named("VOID".into())
    ));
    assert!(value_matches_type(
        &Value::NotAvailable,
        &Type::NotAvailable
    ));
    assert!(value_matches_type(&Value::EndOfFile, &Type::EndOfFile));
    assert!(value_matches_type(
        &Value::Date(1),
        &Type::Named("DATE".into())
    ));
    assert!(value_matches_type(
        &Value::Time(1),
        &Type::Named("TIME".into())
    ));
    assert!(value_matches_type(
        &Value::TimeZone(shared_string("UTC")),
        &Type::Named("TIMEZONE".into())
    ));
    assert!(value_matches_type(
        &Value::TcpStream(1),
        &Type::Named("HOST.Net.TCPStream".into())
    ));
    assert!(value_matches_type(
        &Value::File(1),
        &Type::Named("FS.File".into())
    ));
    let error = Value::Error {
        code: 1,
        message: shared_string("m"),
        detail: None,
    };
    assert!(value_matches_type(&error, &Type::Named("Error".into())));
    assert!(!value_matches_type(&error, &Type::Named("Other".into())));
    assert!(!value_matches_type(&int(1), &Type::String));
    assert!(!value_matches_type(&text("x"), &Type::Boolean));
}

#[test]
fn a_record_matches_a_named_type_by_its_short_or_host_qualified_name() {
    let record = |name: &str| Value::Record {
        record: RecordValue::new(name, vec![]),
    };
    assert!(value_matches_type(
        &record("Point"),
        &Type::Named("Point".into())
    ));
    assert!(value_matches_type(
        &record("geometry.Point"),
        &Type::Named("Point".into())
    ));
    assert!(value_matches_type(
        &record("HOST.Net.Address"),
        &Type::Named("Net.Address".into())
    ));
    assert!(!value_matches_type(
        &record("Point"),
        &Type::Named("Circle".into())
    ));
}

#[test]
fn only_the_listed_file_methods_belong_to_a_host_file() {
    assert!(super::is_host_file_type("FS.File"));
    assert!(super::is_host_file_type("Disk.File"));
    assert!(!super::is_host_file_type("#2.File"));
    assert!(!super::is_host_file_type("FS.Directory"));
    assert_eq!(
        super::host_file_member("FS.File.ReadLine"),
        Some("File.ReadLine".to_string())
    );
    assert_eq!(super::host_file_member("FS.File.Open"), None);
    assert_eq!(super::host_file_member("ReadLine"), None);
    for method in [
        "Close",
        "ReadAll",
        "Write",
        "ReadBytes",
        "WriteBytes",
        "WriteLine",
    ] {
        assert!(
            super::is_host_file_method(&format!("FS.File.{method}")),
            "{method}"
        );
    }
    assert!(!super::is_host_file_method("Thing.Close"));
}

/// Every word `IS` tests holds for its own value and for none of the others.
#[test]
fn each_word_of_the_list_holds_for_its_value_only() {
    let value_of = |word| match word {
        TestWord::Null => Value::Null,
        TestWord::NotAvailable => Value::NotAvailable,
        TestWord::EndOfFile => Value::EndOfFile,
        TestWord::NotANumber => float(f64::NAN),
        TestWord::Infinity => float(f64::INFINITY),
        TestWord::NegativeInfinity => float(f64::NEG_INFINITY),
        TestWord::Error => Value::error(1, shared_string("failed")),
        TestWord::Date => Value::Date(0),
        TestWord::Time => Value::Time(0),
        TestWord::TimeZone => Value::TimeZone("UTC".into()),
    };
    for word in TestWord::ALL {
        for other in TestWord::ALL {
            assert_eq!(
                is(&value_of(word), other.spelling()),
                word == other,
                "{word:?} IS {}",
                other.spelling()
            );
        }
    }
}

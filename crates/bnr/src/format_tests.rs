// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! The previews `bnr` prints for vectors, objects, JSON and tables.

use super::{format_dataframe_table, format_object, format_pretty_json, format_vector};
use bn_value::Value;

fn ints(count: i64) -> Vec<Value> {
    (0..count)
        .map(|n| Value::Integer(n.into(), bn_types::IntegerType::Int32))
        .collect()
}

fn dims(rows: &str, cols: &str) -> String {
    bn_catalog::fill(
        "cli",
        "msg.bnr_dataframe_dims",
        &[("rows", &rows), ("cols", &cols)],
    )
}

#[test]
fn a_short_vector_is_inline_and_a_long_one_is_indexed_and_cut() {
    assert_eq!(format_vector(&ints(3)), "[0, 1, 2]");
    assert_eq!(format_vector(&[]), "[]");
    assert_eq!(
        format_vector(&ints(7)),
        "[\n  [0]: 0\n  [1]: 1\n  [2]: 2\n  [3]: 3\n  [4]: 4\n  [5]: 5\n  [6]: 6\n]"
    );
    let long = format_vector(&ints(12));
    let more = bn_catalog::fill("cli", "msg.bnr_vector_more", &[("total", &"12")]);
    assert!(long.ends_with(&format!("  [9]: 9\n{more}\n]")), "{long}");
    assert!(!long.contains("[10]"));
}

#[test]
fn an_object_names_its_class_and_slot() {
    assert_eq!(format_object("Dog", 4), "Dog (instance #4)");
}

#[test]
fn json_is_pretty_printed_and_invalid_json_has_no_preview() {
    assert_eq!(
        format_pretty_json("{\"a\":[1,2]}").as_deref(),
        Some("{\n  \"a\": [\n    1,\n    2\n  ]\n}")
    );
    assert_eq!(format_pretty_json("{nope"), None);
}

#[test]
fn a_table_pads_each_column_to_its_widest_cell() {
    let names = vec!["id".to_owned(), "name".to_owned()];
    let types = vec!["INTEGER".to_owned()];
    let rows = vec![
        vec!["1".to_owned(), "Ana".to_owned()],
        vec!["2".to_owned(), "Bartholomew Long".to_owned()],
    ];
    let table = format_dataframe_table(&names, &types, &rows, 9, 2);
    assert_eq!(
        table,
        format!(
            "  id [INTEGER] | name [ANY]      \n  -------------+-----------------\n  1            | Ana             \n  2            | Bartholomew Long\n  {}",
            dims("9", "2")
        )
    );
    assert_eq!(format_dataframe_table(&[], &[], &[], 0, 0), dims("0", "0"));
}

// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! What an installation and the contract say about the ABI is what the records
//! of this crate say.

/// The header that an installation delivers.
const DELIVERED: &str = include_str!("../../../share/bn/include/bn_abi.h");
const GENERATED: &str = include_str!(concat!(env!("OUT_DIR"), "/bn_abi.h"));
const CONTRACT: &str = include_str!("../../../language/0.7/value-memory-abi.md");

#[test]
fn the_delivered_header_is_the_generated_one() {
    assert!(
        DELIVERED == GENERATED,
        "share/bn/include/bn_abi.h differs from the generated header: copy target/debug/bn_abi.h over it"
    );
}

/// The contract has one row for each service of `bn_host_v1`, in its order.
#[test]
fn the_contract_lists_every_host_service() {
    let (_, record) = DELIVERED
        .split_once("typedef struct bn_host_v1 {")
        .expect("the record of the host table");
    let (record, _) = record.split_once("} bn_host_v1;").expect("its end");
    let services: Vec<&str> = record
        .lines()
        .filter_map(|line| line.split_once("(*")?.1.split_once(')'))
        .map(|(name, _)| name)
        .collect();
    let (_, section) = CONTRACT
        .split_once("### Host services")
        .expect("the section of the host services");
    let (section, _) = section.split_once("\n## ").expect("its end");
    let rows: Vec<&str> = section
        .lines()
        .filter_map(|line| line.strip_prefix("| `")?.split_once('`'))
        .map(|(name, _)| name)
        .collect();
    assert!(!services.is_empty(), "the header names no host service");
    assert_eq!(services, rows, "value-memory-abi.md and bn_host_v1 differ");
}

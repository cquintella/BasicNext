// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

/// The records that cross the boundary, as the C header declares them, belong
/// to one number of the interface hash. When this fails, give
/// [`super::INTERFACE_HASH_PREFIX`] its next number and update both values: a
/// library built for the other layout is then refused.
#[test]
fn binding_hash_prefix_changes_with_the_layout_of_the_host_table() {
    let header = include_str!("../../../share/bn/include/bn_abi.h").replace("\r\n", "\n");
    let layout = header
        .split("typedef struct ")
        .skip(1)
        .map(|record| record.split("\n}").next().expect("record"))
        .collect::<Vec<_>>()
        .join("\n");
    let digest: [u8; 32] = <sha2::Sha256 as sha2::Digest>::digest(layout.as_bytes()).into();
    assert_eq!(
        (
            super::INTERFACE_HASH_PREFIX,
            super::format_interface_hash(&digest).as_str()
        ),
        (
            "bn-interface-3",
            "15ae3967d3d568f6ccb2711c991fa3b2b53aa251cbcc57188a5fdabab15f984e"
        )
    );
}

// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

use super::{ImageSymbol, image_symbol, relocatable_symbol};

const SYMBOL: &str = "bn_demo_library_info";

/// A Mach-O 64 relocatable object with one section at address 0x100 holding
/// `data`, and one 16-byte symbol entry per `(n_type, value)`, all named
/// `raw_symbol` (typically prefixed with `_` in Mach-O C ABI).
fn macho_object(raw_symbol: &str, data: &[u8], entries: &[(u8, u64)]) -> Vec<u8> {
    let mut name = Vec::with_capacity(raw_symbol.len() + 2);
    name.push(0);
    name.extend_from_slice(raw_symbol.as_bytes());
    name.push(0);
    // Header (32) + LC_SEGMENT_64 with one section (152) + LC_SYMTAB (24).
    let data_off = 208usize;
    let symoff = data_off + data.len();
    let stroff = symoff + 16 * entries.len();
    let mut obj = vec![0u8; stroff + name.len()];
    obj[0..4].copy_from_slice(&[0xCF, 0xFA, 0xED, 0xFE]);
    obj[16..20].copy_from_slice(&2u32.to_le_bytes());
    obj[32..36].copy_from_slice(&0x19u32.to_le_bytes());
    obj[36..40].copy_from_slice(&152u32.to_le_bytes());
    obj[96..100].copy_from_slice(&1u32.to_le_bytes());
    obj[136..144].copy_from_slice(&0x100u64.to_le_bytes());
    obj[152..156].copy_from_slice(&u32::try_from(data_off).expect("offset").to_le_bytes());
    let lc = 184;
    obj[lc..lc + 4].copy_from_slice(&0x02u32.to_le_bytes());
    obj[lc + 4..lc + 8].copy_from_slice(&24u32.to_le_bytes());
    obj[lc + 8..lc + 12].copy_from_slice(&u32::try_from(symoff).expect("offset").to_le_bytes());
    let count = u32::try_from(entries.len()).expect("count");
    obj[lc + 12..lc + 16].copy_from_slice(&count.to_le_bytes());
    obj[lc + 16..lc + 20].copy_from_slice(&u32::try_from(stroff).expect("offset").to_le_bytes());
    let name_len = u32::try_from(name.len()).expect("length");
    obj[lc + 20..lc + 24].copy_from_slice(&name_len.to_le_bytes());
    obj[data_off..symoff].copy_from_slice(data);
    for (index, &(n_type, value)) in entries.iter().enumerate() {
        let entry = symoff + 16 * index;
        obj[entry..entry + 4].copy_from_slice(&1u32.to_le_bytes());
        obj[entry + 4] = n_type;
        obj[entry + 5] = 1;
        obj[entry + 8..entry + 16].copy_from_slice(&value.to_le_bytes());
    }
    obj[stroff..].copy_from_slice(&name);
    obj
}

#[test]
fn a_mach_o_debugging_entry_is_not_the_symbol() {
    // N_BNSYM (0x2E) carries the N_SECT bits; the real N_SECT | N_EXT entry
    // follows it and names the second half of the section.
    let data = [[0xAAu8; 4], [0xBBu8; 4]].concat();
    let obj = macho_object(
        "_bn_demo_library_info",
        &data,
        &[(0x2E, 0x100), (0x0F, 0x104)],
    );
    assert_eq!(relocatable_symbol(&obj, SYMBOL, 4), Some(&[0xBB; 4][..]));
    assert_eq!(
        image_symbol(&obj, SYMBOL, 4),
        ImageSymbol::Found(&[0xBB; 4])
    );

    // Custom symbols without a `bn_` prefix also resolve across Mach-O tables.
    let custom_obj = macho_object("_vendor_xyz_sum_pair", &data, &[(0x0F, 0x104)]);
    assert_eq!(
        relocatable_symbol(&custom_obj, "vendor_xyz_sum_pair", 4),
        Some(&[0xBB; 4][..])
    );
    assert_eq!(
        image_symbol(&custom_obj, "vendor_xyz_sum_pair", 4),
        ImageSymbol::Found(&[0xBB; 4])
    );
}

#[test]
fn an_unknown_image_format_is_reported_and_a_malformed_object_is_absent() {
    assert_eq!(
        image_symbol(b"#!/bin/sh\n", SYMBOL, 4),
        ImageSymbol::UnrecognizedFormat
    );
    assert_eq!(image_symbol(b"MZ", SYMBOL, 4), ImageSymbol::Missing);
    // Anything that is neither Mach-O nor ELF is read as COFF, which is too short here.
    assert_eq!(relocatable_symbol(b"#!/bin/sh\n", SYMBOL, 4), None);
}

// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

use std::fs;

use super::{archive_defined_symbols, archive_library_info};

fn u32_of(n: usize) -> u32 {
    u32::try_from(n).expect("fixture value fits in u32")
}

fn u64_of(n: usize) -> u64 {
    u64::try_from(n).expect("fixture value fits in u64")
}

fn usize_of(n: u64) -> usize {
    usize::try_from(n).expect("fixture offset fits in usize")
}

fn ar_member(name: &str, body: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let header = format!(
        "{name:<16}0           0     0     100644  {:<10}`\n",
        body.len()
    );
    out.extend_from_slice(header.as_bytes());
    out.extend_from_slice(body);
    if body.len() % 2 == 1 {
        out.push(b'\n');
    }
    out
}

fn make_gnu_archive(member_name: &str, obj: &[u8], symbols: &[&str]) -> Vec<u8> {
    let mut strtab = Vec::new();
    for s in symbols {
        strtab.extend_from_slice(s.as_bytes());
        strtab.push(0);
    }
    let symtab_len = 4 + symbols.len() * 4 + strtab.len();
    let symtab_padded = symtab_len + (symtab_len & 1);
    let member_offset = 8 + 60 + symtab_padded;

    let mut symtab = Vec::new();
    symtab.extend_from_slice(&u32_of(symbols.len()).to_be_bytes());
    for _ in symbols {
        symtab.extend_from_slice(&u32_of(member_offset).to_be_bytes());
    }
    symtab.extend_from_slice(&strtab);

    let mut archive = b"!<arch>\n".to_vec();
    archive.extend_from_slice(&ar_member("/", &symtab));
    archive.extend_from_slice(&ar_member(member_name, obj));
    archive
}

fn make_bsd_archive(member_name: &str, obj: &[u8], symbols: &[&str]) -> Vec<u8> {
    let mut strtab = Vec::new();
    let mut offsets = Vec::new();
    for s in symbols {
        offsets.push(u32_of(strtab.len()));
        strtab.extend_from_slice(s.as_bytes());
        strtab.push(0);
    }
    let ranlib_bytes = symbols.len() * 8;
    let payload_len = 4 + ranlib_bytes + 4 + strtab.len();
    let padded = payload_len + (payload_len & 1);
    let member_offset = 8 + 60 + padded;

    let mut symdef = Vec::new();
    symdef.extend_from_slice(&u32_of(ranlib_bytes).to_le_bytes());
    for strx in offsets {
        symdef.extend_from_slice(&strx.to_le_bytes());
        symdef.extend_from_slice(&u32_of(member_offset).to_le_bytes());
    }
    symdef.extend_from_slice(&u32_of(strtab.len()).to_le_bytes());
    symdef.extend_from_slice(&strtab);

    let mut archive = b"!<arch>\n".to_vec();
    archive.extend_from_slice(&ar_member("__.SYMDEF", &symdef));
    archive.extend_from_slice(&ar_member(member_name, obj));
    archive
}

fn info_payload(abi: u32, hash: [u8; 32]) -> Vec<u8> {
    let mut buf = Vec::with_capacity(36);
    buf.extend_from_slice(&abi.to_le_bytes());
    buf.extend_from_slice(&hash);
    buf
}

#[test]
fn elf64_archive_reads_symbols_and_library_info() {
    let hash = [0xA5u8; 32];
    let payload = info_payload(0, hash);
    let sym_name = "bn_demo_library_info";
    let mut strtab = vec![0u8];
    let name_off = u32_of(strtab.len());
    strtab.extend_from_slice(sym_name.as_bytes());
    strtab.push(0);

    // Layout: [0..64] ehdr | [64..100] .rodata | [100..148] .symtab (2*24) | [148..148+str] .strtab | shdrs (4*64)
    let rodata_off = 64u64;
    let symtab_off = rodata_off + u64_of(payload.len());
    let strtab_off = symtab_off + 48;
    let shoff = strtab_off + u64_of(strtab.len());

    let mut obj = vec![0u8; usize_of(shoff) + 4 * 64];
    obj[0..4].copy_from_slice(b"\x7fELF");
    obj[4] = 2; // 64-bit
    obj[5] = 1; // LE
    obj[40..48].copy_from_slice(&shoff.to_le_bytes());
    obj[58..60].copy_from_slice(&64u16.to_le_bytes());
    obj[60..62].copy_from_slice(&4u16.to_le_bytes());

    let rodata_u = usize_of(rodata_off);
    let symtab_u = usize_of(symtab_off);
    let strtab_u = usize_of(strtab_off);
    let shoff_u = usize_of(shoff);
    obj[rodata_u..rodata_u + payload.len()].copy_from_slice(&payload);
    // Symbol 1 in .symtab (index 1, offset symtab_off + 24)
    let s1 = symtab_u + 24;
    obj[s1..s1 + 4].copy_from_slice(&name_off.to_le_bytes());
    obj[s1 + 6..s1 + 8].copy_from_slice(&1u16.to_le_bytes()); // section 1 (.rodata)
    obj[s1 + 8..s1 + 16].copy_from_slice(&0u64.to_le_bytes());
    obj[strtab_u..strtab_u + strtab.len()].copy_from_slice(&strtab);

    // shdr[1]: .rodata
    let sh1 = shoff_u + 64;
    obj[sh1 + 4..sh1 + 8].copy_from_slice(&1u32.to_le_bytes());
    obj[sh1 + 24..sh1 + 32].copy_from_slice(&rodata_off.to_le_bytes());
    obj[sh1 + 32..sh1 + 40].copy_from_slice(&u64_of(payload.len()).to_le_bytes());
    // shdr[2]: .symtab (type 2, link = 3, entsize = 24)
    let sh2 = shoff_u + 128;
    obj[sh2 + 4..sh2 + 8].copy_from_slice(&2u32.to_le_bytes());
    obj[sh2 + 24..sh2 + 32].copy_from_slice(&symtab_off.to_le_bytes());
    obj[sh2 + 32..sh2 + 40].copy_from_slice(&48u64.to_le_bytes());
    obj[sh2 + 40..sh2 + 44].copy_from_slice(&3u32.to_le_bytes());
    obj[sh2 + 56..sh2 + 64].copy_from_slice(&24u64.to_le_bytes());
    // shdr[3]: .strtab
    let sh3 = shoff_u + 192;
    obj[sh3 + 4..sh3 + 8].copy_from_slice(&3u32.to_le_bytes());
    obj[sh3 + 24..sh3 + 32].copy_from_slice(&strtab_off.to_le_bytes());
    obj[sh3 + 32..sh3 + 40].copy_from_slice(&u64_of(strtab.len()).to_le_bytes());

    let archive = make_gnu_archive("info.o/", &obj, &[sym_name]);
    let path = std::env::temp_dir().join(format!("bn-test-elf64-info-{}.a", std::process::id()));
    fs::write(&path, archive).expect("write elf archive");
    let syms = archive_defined_symbols(&path).expect("read elf symbols");
    assert_eq!(syms.get(sym_name).map(String::as_str), Some("info.o"));
    assert_eq!(
        archive_library_info(&path, sym_name).expect("read elf info"),
        Some((0, hash))
    );
    let _ = fs::remove_file(&path);

    // Hostile ELF64 with overflowing e_shoff must return None without panicking.
    let mut hostile_elf = vec![0u8; 64];
    hostile_elf[0..4].copy_from_slice(b"\x7fELF");
    hostile_elf[4] = 2;
    hostile_elf[5] = 1;
    hostile_elf[40..48].copy_from_slice(&(u64::MAX - 3).to_le_bytes());
    hostile_elf[58..60].copy_from_slice(&64u16.to_le_bytes());
    hostile_elf[60..62].copy_from_slice(&1u16.to_le_bytes());
    assert_eq!(
        bn_native_loader::object_file::relocatable_symbol(&hostile_elf, sym_name, 36),
        None
    );
}

#[test]
fn macho64_archive_reads_symbols_and_library_info() {
    let hash = [0x3Cu8; 32];
    let payload = info_payload(0, hash);
    let raw_sym = "_bn_demo_library_info";
    let mut strtab = vec![0u8];
    let strx = u32_of(strtab.len());
    strtab.extend_from_slice(raw_sym.as_bytes());
    strtab.push(0);

    // Header (32) + LC_SEGMENT_64 (72 + 80 = 152) + LC_SYMTAB (24) = 208
    let data_off = 208u32;
    let symoff = data_off + u32_of(payload.len());
    let stroff = symoff + 16;
    let mut obj = vec![0u8; stroff as usize + strtab.len()];
    obj[0..4].copy_from_slice(&[0xCF, 0xFA, 0xED, 0xFE]);
    obj[16..20].copy_from_slice(&2u32.to_le_bytes()); // ncmds = 2

    // LC_SEGMENT_64 at 32
    obj[32..36].copy_from_slice(&0x19u32.to_le_bytes());
    obj[36..40].copy_from_slice(&152u32.to_le_bytes());
    obj[32 + 64..32 + 68].copy_from_slice(&1u32.to_le_bytes()); // nsects = 1
    let sect = 32 + 72;
    obj[sect + 32..sect + 40].copy_from_slice(&0x100u64.to_le_bytes()); // addr
    obj[sect + 48..sect + 52].copy_from_slice(&data_off.to_le_bytes()); // fileoff

    // LC_SYMTAB at 184
    let lc_sym = 32 + 152;
    obj[lc_sym..lc_sym + 4].copy_from_slice(&0x02u32.to_le_bytes());
    obj[lc_sym + 4..lc_sym + 8].copy_from_slice(&24u32.to_le_bytes());
    obj[lc_sym + 8..lc_sym + 12].copy_from_slice(&symoff.to_le_bytes());
    obj[lc_sym + 12..lc_sym + 16].copy_from_slice(&1u32.to_le_bytes());
    obj[lc_sym + 16..lc_sym + 20].copy_from_slice(&stroff.to_le_bytes());
    obj[lc_sym + 20..lc_sym + 24].copy_from_slice(&u32_of(strtab.len()).to_le_bytes());

    obj[data_off as usize..data_off as usize + payload.len()].copy_from_slice(&payload);
    obj[symoff as usize..symoff as usize + 4].copy_from_slice(&strx.to_le_bytes());
    obj[symoff as usize + 4] = 0x0F; // N_SECT | N_EXT
    obj[symoff as usize + 5] = 1; // section 1
    obj[symoff as usize + 8..symoff as usize + 16].copy_from_slice(&0x100u64.to_le_bytes());
    obj[stroff as usize..stroff as usize + strtab.len()].copy_from_slice(&strtab);

    let archive = make_bsd_archive("info.o", &obj, &[raw_sym, "_vendor_xyz_sum_pair"]);
    let path = std::env::temp_dir().join(format!("bn-test-macho64-info-{}.a", std::process::id()));
    fs::write(&path, archive).expect("write macho archive");
    let syms = archive_defined_symbols(&path).expect("read macho symbols");
    assert_eq!(
        syms.get("bn_demo_library_info").map(String::as_str),
        Some("info.o")
    );
    assert_eq!(
        syms.get("vendor_xyz_sum_pair").map(String::as_str),
        Some("info.o")
    );
    assert_eq!(
        archive_library_info(&path, "bn_demo_library_info").expect("read macho info"),
        Some((0, hash))
    );
    let _ = fs::remove_file(&path);

    // Hostile Mach-O 64 with truncated LC_SEGMENT_64 (cmdsize = 8) must return None.
    let mut hostile_macho = vec![0u8; 256];
    hostile_macho[0..4].copy_from_slice(&[0xCF, 0xFA, 0xED, 0xFE]);
    hostile_macho[16..20].copy_from_slice(&1u32.to_le_bytes());
    hostile_macho[32..36].copy_from_slice(&0x19u32.to_le_bytes());
    hostile_macho[36..40].copy_from_slice(&8u32.to_le_bytes());
    assert_eq!(
        bn_native_loader::object_file::relocatable_symbol(
            &hostile_macho,
            "bn_demo_library_info",
            36
        ),
        None
    );
}

#[test]
fn coff_archive_reads_symbols_and_library_info() {
    let hash = [0x7Eu8; 32];
    let payload = info_payload(0, hash);
    let sym_name = "bn_demo_library_info";
    let mut strtab = Vec::new();
    let strtab_size = u32_of(4 + sym_name.len() + 1);
    strtab.extend_from_slice(&strtab_size.to_le_bytes());
    let name_off = u32_of(strtab.len());
    strtab.extend_from_slice(sym_name.as_bytes());
    strtab.push(0);

    // Header (20) + 1 section header (40) = 60 | raw data (36) | symtab (18) | strtab
    let data_off = 60u32;
    let symtab_off = data_off + u32_of(payload.len());
    let strtab_off = symtab_off + 18;
    let mut obj = vec![0u8; strtab_off as usize + strtab.len()];
    obj[2..4].copy_from_slice(&1u16.to_le_bytes()); // NumberOfSections = 1
    obj[8..12].copy_from_slice(&symtab_off.to_le_bytes());
    obj[12..16].copy_from_slice(&1u32.to_le_bytes()); // NumberOfSymbols = 1
    // Section 1 header at 20
    obj[20 + 16..20 + 20].copy_from_slice(&u32_of(payload.len()).to_le_bytes());
    obj[20 + 20..20 + 24].copy_from_slice(&data_off.to_le_bytes());
    obj[data_off as usize..data_off as usize + payload.len()].copy_from_slice(&payload);
    // Symbol 0 at symtab_off: long name via string table
    obj[symtab_off as usize + 4..symtab_off as usize + 8].copy_from_slice(&name_off.to_le_bytes());
    obj[symtab_off as usize + 8..symtab_off as usize + 12].copy_from_slice(&0u32.to_le_bytes());
    obj[symtab_off as usize + 12..symtab_off as usize + 14].copy_from_slice(&1i16.to_le_bytes());
    obj[strtab_off as usize..strtab_off as usize + strtab.len()].copy_from_slice(&strtab);

    let archive = make_gnu_archive("info.obj/", &obj, &[sym_name]);
    let path = std::env::temp_dir().join(format!("bn-test-coff-info-{}.lib", std::process::id()));
    fs::write(&path, archive).expect("write coff archive");
    let syms = archive_defined_symbols(&path).expect("read coff symbols");
    assert_eq!(syms.get(sym_name).map(String::as_str), Some("info.obj"));
    assert_eq!(
        archive_library_info(&path, sym_name).expect("read coff info"),
        Some((0, hash))
    );
    let _ = fs::remove_file(&path);
}

#[test]
fn bsd_archive_accepts_more_than_65536_symbols_via_seek() {
    let count = 65_600usize;
    let names: Vec<String> = (0..count).map(|i| format!("_s{i}")).collect();
    let refs: Vec<&str> = names.iter().map(String::as_str).collect();
    let archive = make_bsd_archive("many.o", b"obj", &refs);
    let path = std::env::temp_dir().join(format!(
        "bn-test-macho-many-symbols-{}.a",
        std::process::id()
    ));
    fs::write(&path, archive).expect("write large symdef archive");
    let syms = archive_defined_symbols(&path).expect("read >65536 symbols");
    assert_eq!(syms.len(), count);
    assert_eq!(syms.get("s0").map(String::as_str), Some("many.o"));
    assert_eq!(syms.get("s65599").map(String::as_str), Some("many.o"));
    let _ = fs::remove_file(&path);
}

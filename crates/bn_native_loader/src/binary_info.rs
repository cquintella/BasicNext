// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Pre-load inspection of `bn_<lib>_library_info` inside a Mach-O 64, ELF64,
//! or PE32+ shared object so an unserved ABI or interface hash mismatch is
//! refused before the OS loader runs any shared-object initializer.

const LIBRARY_INFO_BYTES: usize = 36;
const MAX_MACHO_SECTIONS: usize = 65_536;

/// Result of inspecting a shared object's raw bytes for `bn_<lib>_library_info`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum BinaryInfoProbe {
    Found { abi_version: u32, hash: [u8; 32] },
    Missing,
    UnrecognizedFormat,
}

/// Extracts `(abi_version, interface_hash)` for `symbol` from a Mach-O 64
/// `.dylib`, ELF64 `.so`, or PE32+ `.dll` image without loading it.
#[must_use]
pub(crate) fn probe_shared_library_info(bytes: &[u8], symbol: &str) -> BinaryInfoProbe {
    let raw = if bytes.get(0..4) == Some(&[0xCF, 0xFA, 0xED, 0xFE]) {
        extract_macho64_symbol(bytes, symbol, LIBRARY_INFO_BYTES)
    } else if bytes.get(0..4) == Some(b"\x7fELF")
        && bytes.get(4) == Some(&2)
        && bytes.get(5) == Some(&1)
    {
        extract_elf64_symbol(bytes, symbol, LIBRARY_INFO_BYTES)
    } else if bytes.get(0..2) == Some(b"MZ") {
        extract_pe64_symbol(bytes, symbol, LIBRARY_INFO_BYTES)
    } else {
        return BinaryInfoProbe::UnrecognizedFormat;
    };
    let Some(raw) = raw else {
        return BinaryInfoProbe::Missing;
    };
    let Some(abi_bytes) = raw.get(0..4) else {
        return BinaryInfoProbe::Missing;
    };
    let Some(hash_bytes) = raw.get(4..LIBRARY_INFO_BYTES) else {
        return BinaryInfoProbe::Missing;
    };
    let abi_version = u32::from_le_bytes([abi_bytes[0], abi_bytes[1], abi_bytes[2], abi_bytes[3]]);
    let mut hash = [0u8; 32];
    hash.copy_from_slice(hash_bytes);
    BinaryInfoProbe::Found { abi_version, hash }
}

fn extract_macho64_symbol<'a>(obj: &'a [u8], symbol: &str, len: usize) -> Option<&'a [u8]> {
    let ncmds = usize::try_from(read_u32_le(obj, 16)?).ok()?;
    let mut cursor = 32usize;
    let mut sections: Vec<(u64, u64)> = Vec::new();
    let mut symtab: Option<(usize, usize, usize, usize)> = None;
    for _ in 0..ncmds {
        let cmd = read_u32_le(obj, cursor)?;
        let cmdsize = usize::try_from(read_u32_le(obj, cursor.checked_add(4)?)?).ok()?;
        if cmdsize < 8 || cursor.checked_add(cmdsize)? > obj.len() {
            return None;
        }
        if cmd == 0x19 {
            // LC_SEGMENT_64
            if cmdsize < 72 {
                return None;
            }
            let nsects = usize::try_from(read_u32_le(obj, cursor.checked_add(64)?)?).ok()?;
            let needed = nsects.checked_mul(80)?.checked_add(72)?;
            if cmdsize < needed || sections.len().checked_add(nsects)? > MAX_MACHO_SECTIONS {
                return None;
            }
            let mut sect_off = cursor.checked_add(72)?;
            for _ in 0..nsects {
                let addr = read_u64_le(obj, sect_off.checked_add(32)?)?;
                let file_off = u64::from(read_u32_le(obj, sect_off.checked_add(48)?)?);
                sections.push((addr, file_off));
                sect_off = sect_off.checked_add(80)?;
            }
        } else if cmd == 0x02 {
            // LC_SYMTAB
            if cmdsize < 24 {
                return None;
            }
            let symoff = usize::try_from(read_u32_le(obj, cursor.checked_add(8)?)?).ok()?;
            let nsyms = usize::try_from(read_u32_le(obj, cursor.checked_add(12)?)?).ok()?;
            let stroff = usize::try_from(read_u32_le(obj, cursor.checked_add(16)?)?).ok()?;
            let strsize = usize::try_from(read_u32_le(obj, cursor.checked_add(20)?)?).ok()?;
            symtab = Some((symoff, nsyms, stroff, strsize));
        }
        cursor = cursor.checked_add(cmdsize)?;
    }
    let (symoff, nsyms, stroff, strsize) = symtab?;
    let strtab = obj.get(stroff..stroff.checked_add(strsize)?)?;
    for i in 0..nsyms {
        let entry = symoff.checked_add(i.checked_mul(16)?)?;
        let strx = usize::try_from(read_u32_le(obj, entry)?).ok()?;
        let n_type = *obj.get(entry.checked_add(4)?)?;
        let n_sect = usize::from(*obj.get(entry.checked_add(5)?)?);
        let n_value = read_u64_le(obj, entry.checked_add(8)?)?;
        if (n_type & 0xE0) != 0 || (n_type & 0x0E) != 0x0E || n_sect == 0 {
            continue;
        }
        let raw_name = read_c_string(strtab.get(strx..)?)?;
        if normalize_symbol(raw_name) != symbol {
            continue;
        }
        let &(sect_addr, sect_file_off) = sections.get(n_sect.checked_sub(1)?)?;
        let rel = n_value.checked_sub(sect_addr)?;
        let file_pos = usize::try_from(sect_file_off.checked_add(rel)?).ok()?;
        return obj.get(file_pos..file_pos.checked_add(len)?);
    }
    None
}

fn extract_elf64_symbol<'a>(obj: &'a [u8], symbol: &str, len: usize) -> Option<&'a [u8]> {
    let phoff = usize::try_from(read_u64_le(obj, 32)?).ok()?;
    let phentsize = usize::from(read_u16_le(obj, 54)?);
    let phnum = usize::from(read_u16_le(obj, 56)?);
    let mut loads: Vec<(u64, u64, u64)> = Vec::new();
    if phentsize >= 56 {
        for idx in 0..phnum {
            let ph = phoff.checked_add(idx.checked_mul(phentsize)?)?;
            let p_type = read_u32_le(obj, ph)?;
            if p_type == 1 {
                // PT_LOAD
                let p_offset = read_u64_le(obj, ph.checked_add(8)?)?;
                let p_vaddr = read_u64_le(obj, ph.checked_add(16)?)?;
                let p_filesz = read_u64_le(obj, ph.checked_add(32)?)?;
                loads.push((p_vaddr, p_filesz, p_offset));
            }
        }
    }
    let shoff = usize::try_from(read_u64_le(obj, 40)?).ok()?;
    let shentsize = usize::from(read_u16_le(obj, 58)?);
    let shnum = usize::from(read_u16_le(obj, 60)?);
    if shentsize < 64 {
        return None;
    }
    let section_header = |idx: usize| -> Option<usize> {
        if idx >= shnum {
            return None;
        }
        shoff.checked_add(idx.checked_mul(shentsize)?)
    };
    for want_type in [11u32, 2u32] {
        // SHT_DYNSYM (11), then SHT_SYMTAB (2)
        for idx in 0..shnum {
            let sh = section_header(idx)?;
            let sh_type = read_u32_le(obj, sh.checked_add(4)?)?;
            if sh_type != want_type {
                continue;
            }
            let sym_off = usize::try_from(read_u64_le(obj, sh.checked_add(24)?)?).ok()?;
            let sym_size = usize::try_from(read_u64_le(obj, sh.checked_add(32)?)?).ok()?;
            let str_idx = usize::try_from(read_u32_le(obj, sh.checked_add(40)?)?).ok()?;
            let entsize = usize::try_from(read_u64_le(obj, sh.checked_add(56)?)?).ok()?;
            if entsize < 24 {
                return None;
            }
            let str_sh = section_header(str_idx)?;
            let str_off = usize::try_from(read_u64_le(obj, str_sh.checked_add(24)?)?).ok()?;
            let str_size = usize::try_from(read_u64_le(obj, str_sh.checked_add(32)?)?).ok()?;
            let strtab = obj.get(str_off..str_off.checked_add(str_size)?)?;
            let count = sym_size / entsize;
            for i in 0..count {
                let entry = sym_off.checked_add(i.checked_mul(entsize)?)?;
                let st_name = usize::try_from(read_u32_le(obj, entry)?).ok()?;
                let st_shndx = usize::from(read_u16_le(obj, entry.checked_add(6)?)?);
                let st_value = read_u64_le(obj, entry.checked_add(8)?)?;
                if st_shndx == 0 || st_shndx >= 0xFF00 {
                    continue;
                }
                let raw_name = read_c_string(strtab.get(st_name..)?)?;
                if raw_name != symbol {
                    continue;
                }
                let need = u64::try_from(len).ok()?;
                for &(vaddr, filesz, offset) in &loads {
                    if st_value >= vaddr
                        && let Some(rel) = st_value.checked_sub(vaddr)
                        && rel.checked_add(need).is_some_and(|end| end <= filesz)
                    {
                        let file_pos = usize::try_from(offset.checked_add(rel)?).ok()?;
                        return obj.get(file_pos..file_pos.checked_add(len)?);
                    }
                }
                let target_sh = section_header(st_shndx)?;
                let target_addr = read_u64_le(obj, target_sh.checked_add(16)?)?;
                let target_off = read_u64_le(obj, target_sh.checked_add(24)?)?;
                let rel = st_value.checked_sub(target_addr)?;
                let file_pos = usize::try_from(target_off.checked_add(rel)?).ok()?;
                return obj.get(file_pos..file_pos.checked_add(len)?);
            }
        }
    }
    None
}

fn extract_pe64_symbol<'a>(obj: &'a [u8], symbol: &str, len: usize) -> Option<&'a [u8]> {
    let pe_off = usize::try_from(read_u32_le(obj, 60)?).ok()?;
    if obj.get(pe_off..pe_off.checked_add(4)?) != Some(b"PE\0\0") {
        return None;
    }
    let coff = pe_off.checked_add(4)?;
    let nsects = usize::from(read_u16_le(obj, coff.checked_add(2)?)?);
    let opt_size = usize::from(read_u16_le(obj, coff.checked_add(16)?)?);
    let opt = coff.checked_add(20)?;
    let magic = read_u16_le(obj, opt)?;
    if magic != 0x020B || opt_size < 120 {
        return None;
    }
    let num_rvas = read_u32_le(obj, opt.checked_add(108)?)?;
    if num_rvas == 0 {
        return None;
    }
    let export_rva = read_u32_le(obj, opt.checked_add(112)?)?;
    if export_rva == 0 {
        return None;
    }
    let sects_start = opt.checked_add(opt_size)?;
    let mut sections: Vec<(u32, u32, u32)> = Vec::with_capacity(nsects);
    for idx in 0..nsects {
        let sh = sects_start.checked_add(idx.checked_mul(40)?)?;
        let va = read_u32_le(obj, sh.checked_add(12)?)?;
        let raw_size = read_u32_le(obj, sh.checked_add(16)?)?;
        let raw_ptr = read_u32_le(obj, sh.checked_add(20)?)?;
        sections.push((va, raw_size, raw_ptr));
    }
    let rva_to_file = |rva: u32, need: u32| -> Option<usize> {
        for &(va, raw_size, raw_ptr) in &sections {
            if rva >= va
                && let Some(rel) = rva.checked_sub(va)
                && rel.checked_add(need).is_some_and(|end| end <= raw_size)
            {
                return usize::try_from(raw_ptr.checked_add(rel)?).ok();
            }
        }
        None
    };
    let exp_off = rva_to_file(export_rva, 40)?;
    let num_names = usize::try_from(read_u32_le(obj, exp_off.checked_add(24)?)?).ok()?;
    let funcs_rva = read_u32_le(obj, exp_off.checked_add(28)?)?;
    let names_rva = read_u32_le(obj, exp_off.checked_add(32)?)?;
    let ords_rva = read_u32_le(obj, exp_off.checked_add(36)?)?;
    let names_off = rva_to_file(names_rva, u32::try_from(num_names.checked_mul(4)?).ok()?)?;
    let ords_off = rva_to_file(ords_rva, u32::try_from(num_names.checked_mul(2)?).ok()?)?;
    let need_u32 = u32::try_from(len).ok()?;
    for idx in 0..num_names {
        let entry_name_rva = read_u32_le(obj, names_off.checked_add(idx.checked_mul(4)?)?)?;
        let name_pos = rva_to_file(entry_name_rva, 1)?;
        let raw_name = read_c_string(obj.get(name_pos..)?)?;
        if raw_name != symbol {
            continue;
        }
        let ord = usize::from(read_u16_le(
            obj,
            ords_off.checked_add(idx.checked_mul(2)?)?,
        )?);
        let func_entry_rva = funcs_rva.checked_add(u32::try_from(ord.checked_mul(4)?).ok()?)?;
        let func_entry_off = rva_to_file(func_entry_rva, 4)?;
        let sym_rva = read_u32_le(obj, func_entry_off)?;
        let file_pos = rva_to_file(sym_rva, need_u32)?;
        return obj.get(file_pos..file_pos.checked_add(len)?);
    }
    None
}

fn normalize_symbol(raw: &str) -> &str {
    if let Some(stripped) = raw.strip_prefix('_')
        && stripped.starts_with("bn_")
    {
        return stripped;
    }
    raw
}

fn read_c_string(bytes: &[u8]) -> Option<&str> {
    let end = bytes.iter().position(|&byte| byte == 0)?;
    std::str::from_utf8(bytes.get(..end)?).ok()
}

fn read_u16_le(bytes: &[u8], offset: usize) -> Option<u16> {
    let slice = bytes.get(offset..offset.checked_add(2)?)?;
    Some(u16::from_le_bytes(slice.try_into().ok()?))
}

fn read_u32_le(bytes: &[u8], offset: usize) -> Option<u32> {
    let slice = bytes.get(offset..offset.checked_add(4)?)?;
    Some(u32::from_le_bytes(slice.try_into().ok()?))
}

fn read_u64_le(bytes: &[u8], offset: usize) -> Option<u64> {
    let slice = bytes.get(offset..offset.checked_add(8)?)?;
    Some(u64::from_le_bytes(slice.try_into().ok()?))
}

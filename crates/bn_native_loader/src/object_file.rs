// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! The one reader of object files: the bytes a symbol names inside a Mach-O
//! 64, ELF 64 or PE32+ image (a shared object, read before the OS loader runs
//! any of its initializers, so an unserved ABI or interface hash mismatch is
//! refused first) or inside a Mach-O 64, ELF 64 or COFF relocatable object (a
//! member of a static archive, read by the archive checks of the drivers).
//! Every offset comes from untrusted bytes: each read is bounds- and
//! overflow-checked, and a malformed file gives `None`, never a panic.

const LIBRARY_INFO_BYTES: usize = 36;
const MAX_MACHO_SECTIONS: usize = 65_536;

/// Result of inspecting a shared object's raw bytes for `bn_<lib>_library_info`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum BinaryInfoProbe {
    Found { abi_version: u32, hash: [u8; 32] },
    Missing,
    UnrecognizedFormat,
}

/// The bytes a symbol names in a linked image.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ImageSymbol<'a> {
    /// The requested bytes at the symbol.
    Found(&'a [u8]),
    /// A recognized image without the symbol, or with malformed tables.
    Missing,
    /// Neither Mach-O 64, ELF 64 nor PE32+.
    UnrecognizedFormat,
}

/// How a symbol name in the file is compared with the one asked for.
#[derive(Clone, Copy)]
enum Naming {
    /// As written.
    Exact,
    /// After [`normalize_symbol`].
    Normalized,
}

impl Naming {
    fn matches(self, raw: &str, symbol: &str) -> bool {
        match self {
            Self::Exact => raw == symbol,
            Self::Normalized => normalize_symbol(raw) == symbol,
        }
    }
}

/// The `len` bytes at `symbol` in a linked image (`.dylib`, `.so`, `.dll`).
/// Names compare as the platform's linker writes them: Mach-O drops the
/// leading `_` of a `bn_` name; ELF and PE keep the name as it is.
#[must_use]
pub fn image_symbol<'a>(bytes: &'a [u8], symbol: &str, len: usize) -> ImageSymbol<'a> {
    let raw = if is_macho64(bytes) {
        extract_macho64_symbol(bytes, symbol, len)
    } else if is_elf64(bytes) {
        extract_elf64_symbol(bytes, symbol, len, Naming::Exact)
    } else if bytes.get(0..2) == Some(b"MZ") {
        extract_pe64_symbol(bytes, symbol, len)
    } else {
        return ImageSymbol::UnrecognizedFormat;
    };
    raw.map_or(ImageSymbol::Missing, ImageSymbol::Found)
}

/// The `len` bytes at `symbol` in a relocatable object (`.o`, `.obj`), a
/// member of a static archive: Mach-O 64, ELF 64, and COFF for anything else.
/// Names compare after [`normalize_symbol`], as in the archive's index.
#[must_use]
pub fn relocatable_symbol<'a>(bytes: &'a [u8], symbol: &str, len: usize) -> Option<&'a [u8]> {
    if is_macho64(bytes) {
        extract_macho64_symbol(bytes, symbol, len)
    } else if is_elf64(bytes) {
        extract_elf64_symbol(bytes, symbol, len, Naming::Normalized)
    } else {
        extract_coff_symbol(bytes, symbol, len)
    }
}

/// Extracts `(abi_version, interface_hash)` for `symbol` from a Mach-O 64
/// `.dylib`, ELF64 `.so`, or PE32+ `.dll` image without loading it.
#[must_use]
pub(crate) fn probe_shared_library_info(bytes: &[u8], symbol: &str) -> BinaryInfoProbe {
    let raw = match image_symbol(bytes, symbol, LIBRARY_INFO_BYTES) {
        ImageSymbol::Found(raw) => raw,
        ImageSymbol::Missing => return BinaryInfoProbe::Missing,
        ImageSymbol::UnrecognizedFormat => return BinaryInfoProbe::UnrecognizedFormat,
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

fn is_macho64(bytes: &[u8]) -> bool {
    bytes.get(0..4) == Some(&[0xCF, 0xFA, 0xED, 0xFE])
}

fn is_elf64(bytes: &[u8]) -> bool {
    bytes.get(0..4) == Some(b"\x7fELF") && bytes.get(4) == Some(&2) && bytes.get(5) == Some(&1)
}

/// A Mach-O image or relocatable object. Debugging (stab) entries are skipped:
/// some of them carry the `N_SECT` bits.
fn extract_macho64_symbol<'a>(obj: &'a [u8], symbol: &str, len: usize) -> Option<&'a [u8]> {
    let ncmds = usize::try_from(read_u32_le(obj, 16)?).ok()?;
    let mut cursor = 32usize;
    let mut sections: Vec<(u64, u64)> = Vec::new(); // (vmaddr, fileoff)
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

/// An ELF image or relocatable object. `PT_LOAD` segments map an image's
/// addresses; a relocatable object has none, and the section fallback reads
/// it (its section addresses are 0). `.dynsym` is searched before `.symtab`.
fn extract_elf64_symbol<'a>(
    obj: &'a [u8],
    symbol: &str,
    len: usize,
    naming: Naming,
) -> Option<&'a [u8]> {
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
                if !naming.matches(raw_name, symbol) {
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

/// A COFF relocatable object (`.obj`, no `MZ` stub): the symbol table with its
/// auxiliary records, names inline or in the string table after it.
fn extract_coff_symbol<'a>(obj: &'a [u8], symbol: &str, len: usize) -> Option<&'a [u8]> {
    let nsects = usize::from(read_u16_le(obj, 2)?);
    let symtab_off = usize::try_from(read_u32_le(obj, 8)?).ok()?;
    let nsyms = usize::try_from(read_u32_le(obj, 12)?).ok()?;
    let opt_hdr = usize::from(read_u16_le(obj, 16)?);
    if symtab_off == 0 || nsyms == 0 {
        return None;
    }
    let sects_start = 20usize.checked_add(opt_hdr)?;
    let strtab_off = symtab_off.checked_add(nsyms.checked_mul(18)?)?;
    let mut index = 0usize;
    while index < nsyms {
        let entry = symtab_off.checked_add(index.checked_mul(18)?)?;
        let name_bytes = obj.get(entry..entry.checked_add(8)?)?;
        let raw_name = if name_bytes[0..4] == [0, 0, 0, 0] {
            let offset = usize::try_from(read_u32_le(obj, entry.checked_add(4)?)?).ok()?;
            read_c_string(obj.get(strtab_off.checked_add(offset)?..)?)?
        } else {
            let end = name_bytes.iter().position(|&b| b == 0).unwrap_or(8);
            std::str::from_utf8(&name_bytes[..end]).ok()?
        };
        let value = read_u32_le(obj, entry.checked_add(8)?)?;
        let sect_num = i16::from_le_bytes([
            *obj.get(entry.checked_add(12)?)?,
            *obj.get(entry.checked_add(13)?)?,
        ]);
        let aux_count = usize::from(*obj.get(entry.checked_add(17)?)?);
        index = index.checked_add(1)?.checked_add(aux_count)?;
        if sect_num <= 0 || normalize_symbol(raw_name) != symbol {
            continue;
        }
        let sect_idx = usize::try_from(sect_num - 1).ok()?;
        if sect_idx >= nsects {
            continue;
        }
        let sect_hdr = sects_start.checked_add(sect_idx.checked_mul(40)?)?;
        let raw_data_ptr = read_u32_le(obj, sect_hdr.checked_add(20)?)?;
        let file_pos = usize::try_from(raw_data_ptr.checked_add(value)?).ok()?;
        return obj.get(file_pos..file_pos.checked_add(len)?);
    }
    None
}

/// A symbol name without the leading `_` that Mach-O (and a Mach-O archive's
/// index) puts before a `bn_` name.
#[must_use]
pub fn normalize_symbol(raw: &str) -> &str {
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

/// The little-endian `u32` at `offset`, if it is in bounds.
#[must_use]
pub fn read_u32_le(bytes: &[u8], offset: usize) -> Option<u32> {
    let slice = bytes.get(offset..offset.checked_add(4)?)?;
    Some(u32::from_le_bytes(slice.try_into().ok()?))
}

fn read_u64_le(bytes: &[u8], offset: usize) -> Option<u64> {
    let slice = bytes.get(offset..offset.checked_add(8)?)?;
    Some(u64::from_le_bytes(slice.try_into().ok()?))
}

#[cfg(test)]
#[path = "object_file_tests.rs"]
mod tests;

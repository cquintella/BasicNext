// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! The size rule of a pointer region (`NEW T[n]`), shared by `bni`
//! (`allocate_region`) and the native runtime
//! (`bn_rt::trap_abi::bn_rt_region_length`). Safe Rust with no allocation,
//! file or environment access: it decides whether a region may be made, and
//! the caller reserves the memory.

const DOMAIN: &str = "memory";

/// The refusal of a `NEW T[n]`: its diagnostic code and its detail text, both
/// read from the `memory` catalog.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RegionFailure {
    pub code: &'static str,
    pub detail: &'static str,
}

impl RegionFailure {
    fn new(code_key: &str, detail_key: &str) -> Self {
        Self {
            code: bn_catalog::text(DOMAIN, code_key),
            detail: bn_catalog::text(DOMAIN, detail_key),
        }
    }
}

// Basic Next targets 64-bit hosts only (DEC-80): a count that fits `INTEGER`
// fits `usize`, and a `usize` converts to `u64` without loss.
const _: [(); 64] = [(); usize::BITS as usize];

/// The element count of a region of `count` elements of `element_bytes`
/// each, or the failure that stops `NEW`, by the first rule `count` breaks: a
/// negative count is `ALLOCATION_SIZE_INVALID`; a count past `INTEGER` is
/// `ALLOCATION_TOO_LARGE` whatever its byte size, as the region's `LEN` is an
/// `INTEGER` (`0.7.md`, "Pointer region length"); a byte size past `u64` is
/// `ALLOCATION_SIZE_OVERFLOW`; a byte size past `isize::MAX` is
/// `ALLOCATION_TOO_LARGE`.
///
/// # Errors
/// The `RegionFailure` of the first rule `count` breaks.
pub fn region_length(count: i128, element_bytes: u64) -> Result<usize, RegionFailure> {
    if count < 0 {
        return Err(RegionFailure::new(
            "allocation.invalid_code",
            "allocation.negative",
        ));
    }
    let Ok(integer) = i32::try_from(count) else {
        return Err(RegionFailure::new(
            "allocation.too_large_code",
            "allocation.length_not_integer",
        ));
    };
    let length = integer.unsigned_abs();
    let bytes = u64::from(length)
        .checked_mul(element_bytes)
        .ok_or_else(|| {
            RegionFailure::new("allocation.overflow_code", "allocation.byte_overflow")
        })?;
    if bytes > isize::MAX.unsigned_abs() as u64 {
        return Err(RegionFailure::new(
            "allocation.too_large_code",
            "allocation.host_limit",
        ));
    }
    Ok(length as usize)
}

#[cfg(test)]
#[path = "lib_tests.rs"]
mod tests;

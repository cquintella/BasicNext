// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! The size rule of a pointer region (`NEW T[n]`), shared by `bni`
//! (`allocate_region`) and native builds (`trap_abi::bn_rt_region_length`).

use crate::trap_abi::RuntimeFailure;

const DOMAIN: &str = "memory";

fn failure(code_key: &str, detail_key: &str) -> RuntimeFailure {
    RuntimeFailure {
        code: bn_catalog::text(DOMAIN, code_key),
        facts: vec![("detail", bn_catalog::text(DOMAIN, detail_key).to_owned())],
    }
}

/// The element count of a region of `count` elements of `element_bytes`
/// each, or the failure that stops `NEW`: a negative count is
/// `ALLOCATION_SIZE_INVALID`; a count or byte size past the host's range is
/// `ALLOCATION_SIZE_OVERFLOW`; a byte size past `isize::MAX` is
/// `ALLOCATION_TOO_LARGE`. A count past `INTEGER` is `ALLOCATION_TOO_LARGE`
/// too, as the region's `LEN` is an `INTEGER`; this last rule is interim
/// until the specification states it.
///
/// # Errors
/// The `RuntimeFailure` of the first rule `count` breaks.
pub fn region_length(count: i128, element_bytes: u64) -> Result<usize, RuntimeFailure> {
    if count < 0 {
        return Err(failure("allocation.invalid_code", "allocation.negative"));
    }
    let length = usize::try_from(count)
        .map_err(|_| failure("allocation.overflow_code", "allocation.length_overflow"))?;
    let bytes = u64::try_from(length)
        .ok()
        .and_then(|length| length.checked_mul(element_bytes))
        .ok_or_else(|| failure("allocation.overflow_code", "allocation.byte_overflow"))?;
    if bytes > isize::MAX.unsigned_abs() as u64 {
        return Err(failure(
            "allocation.too_large_code",
            "allocation.host_limit",
        ));
    }
    if i32::try_from(length).is_err() {
        return Err(failure(
            "allocation.too_large_code",
            "allocation.length_not_integer",
        ));
    }
    Ok(length)
}

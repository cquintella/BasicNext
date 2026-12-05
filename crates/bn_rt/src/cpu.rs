// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! CPU-specialized kernels for integer reduction operations (minimum, maximum).
//!
//! The rules this file keeps:
//! 1. No kernel changes an observable result. Only exact, order-independent
//!    operations qualify (integers, minimum/maximum). Floating-point
//!    sums remain scalar.
//! 2. `unsafe` is strictly confined to calling `target_feature` functions guarded
//!    by runtime CPU detection (`is_x86_feature_detected!`).

/// Scalar fallback for minimum of 32-bit signed integers.
#[inline]
#[must_use]
pub(crate) fn vmin_i32_scalar(values: &[i32]) -> Option<i32> {
    values.iter().copied().min()
}

/// Scalar fallback for maximum of 32-bit signed integers.
#[inline]
#[must_use]
pub(crate) fn vmax_i32_scalar(values: &[i32]) -> Option<i32> {
    values.iter().copied().max()
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
#[allow(unsafe_code)]
// SAFETY: the caller meets the precondition on this function; an AVX2 kernel runs only after the runtime feature check.
unsafe fn vmin_i32_avx2(values: &[i32]) -> i32 {
    use std::arch::x86_64::{
        _mm256_loadu_si256, _mm256_min_epi32, _mm256_set1_epi32, _mm256_storeu_si256,
    };

    let mut i = 0;
    let len = values.len();
    // SAFETY: guarded by runtime CPU detection of AVX2 in caller.
    let mut min_vec = _mm256_set1_epi32(i32::MAX);

    while i + 8 <= len {
        // SAFETY: `i + 8 <= len`, so the offset stays inside `values`.
        let lane = unsafe { values.as_ptr().add(i) };
        // SAFETY: eight readable `i32` at `lane`; `loadu` needs no alignment.
        let chunk = unsafe { _mm256_loadu_si256(lane.cast()) };
        min_vec = _mm256_min_epi32(min_vec, chunk);
        i += 8;
    }

    let mut buf = [0i32; 8];
    // SAFETY: buf is 8 i32s, storeu handles unaligned store into 32-byte buffer.
    unsafe { _mm256_storeu_si256(buf.as_mut_ptr().cast(), min_vec) };
    let mut acc = buf.iter().copied().min().unwrap_or(i32::MAX);

    while i < len {
        acc = acc.min(values[i]);
        i += 1;
    }

    acc
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
#[allow(unsafe_code)]
// SAFETY: the caller meets the precondition on this function; an AVX2 kernel runs only after the runtime feature check.
unsafe fn vmax_i32_avx2(values: &[i32]) -> i32 {
    use std::arch::x86_64::{
        _mm256_loadu_si256, _mm256_max_epi32, _mm256_set1_epi32, _mm256_storeu_si256,
    };

    let mut i = 0;
    let len = values.len();
    let mut max_vec = _mm256_set1_epi32(i32::MIN);

    while i + 8 <= len {
        // SAFETY: `i + 8 <= len`, so the offset stays inside `values`.
        let lane = unsafe { values.as_ptr().add(i) };
        // SAFETY: eight readable `i32` at `lane`; `loadu` needs no alignment.
        let chunk = unsafe { _mm256_loadu_si256(lane.cast()) };
        max_vec = _mm256_max_epi32(max_vec, chunk);
        i += 8;
    }

    let mut buf = [0i32; 8];
    // SAFETY: buf is 8 i32s, storeu handles unaligned store into 32-byte buffer.
    unsafe { _mm256_storeu_si256(buf.as_mut_ptr().cast(), max_vec) };
    let mut acc = buf.iter().copied().max().unwrap_or(i32::MIN);

    while i < len {
        acc = acc.max(values[i]);
        i += 1;
    }

    acc
}

/// Finds the minimum element in a 32-bit signed integer slice using
/// hardware-accelerated SIMD instructions when available on the host CPU.
#[must_use]
pub fn vmin_i32(values: &[i32]) -> Option<i32> {
    if values.is_empty() {
        return None;
    }

    #[cfg(target_arch = "x86_64")]
    {
        if is_x86_feature_detected!("avx2") && values.len() >= 16 {
            // SAFETY: guarded by runtime detection of AVX2 support.
            #[allow(unsafe_code)]
            return Some(unsafe { vmin_i32_avx2(values) });
        }
    }

    vmin_i32_scalar(values)
}

/// Finds the maximum element in a 32-bit signed integer slice using
/// hardware-accelerated SIMD instructions when available on the host CPU.
#[must_use]
pub fn vmax_i32(values: &[i32]) -> Option<i32> {
    if values.is_empty() {
        return None;
    }

    #[cfg(target_arch = "x86_64")]
    {
        if is_x86_feature_detected!("avx2") && values.len() >= 16 {
            // SAFETY: guarded by runtime detection of AVX2 support.
            #[allow(unsafe_code)]
            return Some(unsafe { vmax_i32_avx2(values) });
        }
    }

    vmax_i32_scalar(values)
}

#[cfg(test)]
#[path = "cpu_tests.rs"]
mod tests;

// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Unit tests of the STRING runtime.

use super::*;

#[test]
fn string_operations_with_embedded_nul() {
    let ptr = c_string_from_bytes(b"abc\0");
    assert_eq!(bn_rt_str_len(ptr), 4);
    assert_eq!(bn_rt_str_asc(ptr), i64::from(u32::from('a')));

    let packed_zero = bn_rt_str_char_utf8(0);
    assert_ne!(packed_zero, u64::MAX);
    let zero = bn_rt_str_from_packed(0);
    assert_eq!(bn_rt_str_len(zero), 1);
    assert_eq!(bn_rt_str_release(zero), 0);
    let letter = bn_rt_str_from_packed(bn_rt_str_char_utf8(i64::from(u32::from('a'))));
    assert_eq!(bn_rt_str_len(letter), 1);
    assert_eq!(bn_rt_str_asc(letter), i64::from(u32::from('a')));
    assert_eq!(bn_rt_str_release(letter), 0);

    let concat_ptr = bn_rt_str_concat(ptr, 4, ptr, 4);
    assert_eq!(bn_rt_str_len(concat_ptr), 8);
    assert_eq!(bn_rt_str_eq(ptr, ptr), 1);
    assert_eq!(bn_rt_str_eq(ptr, concat_ptr), 0);
    assert_eq!(bn_rt_str_release(concat_ptr), 0);
    assert_eq!(bn_rt_str_release(ptr), 0);
}

#[test]
fn a_payload_that_looks_like_the_old_magic_keeps_its_length() {
    let ptr = c_string_from_bytes(b"GNIRTSNB");
    assert_eq!(bn_rt_str_len(ptr), 8);
    assert_eq!(bn_rt_str_release(ptr), 0);
}

#[test]
fn immortal_retain_and_release_do_not_free() {
    let ptr = c_string_from_bytes(b"static");
    let header = header_mut(ptr).expect("header");
    header
        .ref_count
        .store(IMMORTAL_REF_COUNT, Ordering::Relaxed);
    assert_eq!(bn_rt_str_retain(ptr), 0);
    assert_eq!(bn_rt_str_release(ptr), 0);
    assert_eq!(bn_rt_str_len(ptr), 6);
    header.ref_count.store(INITIAL_REF_COUNT, Ordering::Relaxed);
    assert_eq!(bn_rt_str_release(ptr), 0);
}

#[test]
fn string_lifecycle_and_nul_retention() {
    let nul_str = b"a\0b";
    let ptr = c_string_from_bytes(nul_str);
    assert_eq!(bn_rt_str_len(ptr), 3);
    assert_eq!(bn_rt_str_retain(ptr), 0);
    assert_eq!(bn_rt_str_release(ptr), 0);
    // Still alive because of retain
    assert_eq!(bn_rt_str_len(ptr), 3);
    assert_eq!(bn_rt_str_release(ptr), 0);
    // Released now
}

#[test]
fn stress_string_allocation_and_release_lifecycle() {
    for _ in 0..100_000 {
        let s = c_string_from_bytes(b"a\0b");
        assert_eq!(bn_rt_str_len(s), 3);
        assert_eq!(bn_rt_str_release(s), 0);
    }
}

#[test]
fn release_to_zero_returns_the_live_count() {
    const CHILD: &str = "BN_STRING_LIVE_COUNT_CHILD";
    const NAME: &str = "string::tests::release_to_zero_returns_the_live_count";
    if std::env::var_os(CHILD).is_none() {
        let result = super::reexec::run_exact_child(NAME, CHILD);
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        return;
    }
    let before = live_string_count();
    let ptr = c_string_from_bytes(b"z");
    assert_eq!(live_string_count(), before + 1);
    assert_eq!(bn_rt_str_release(ptr), 0);
    assert_eq!(live_string_count(), before);
}

#[test]
fn a_hundred_thousand_copies_do_not_accumulate() {
    const CHILD: &str = "BN_STRING_STRESS_CHILD";
    const NAME: &str = "string::tests::a_hundred_thousand_copies_do_not_accumulate";
    if std::env::var_os(CHILD).is_none() {
        let result = super::reexec::run_exact_child(NAME, CHILD);
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        return;
    }
    let before = live_string_count();
    for _ in 0..100_000 {
        let fresh = c_string_from_bytes(b"line!");
        assert_eq!(bn_rt_str_release(fresh), 0);
    }
    assert_eq!(live_string_count(), before);
}

#[test]
fn concurrent_retain_and_release_ends_at_the_starting_count() {
    use std::sync::{Arc, Barrier};

    const CHILD: &str = "BN_STRING_CONCURRENT_CHILD";
    const NAME: &str = "string::tests::concurrent_retain_and_release_ends_at_the_starting_count";
    if std::env::var_os(CHILD).is_none() {
        let result = super::reexec::run_exact_child(NAME, CHILD);
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        return;
    }
    let before = live_string_count();
    let ptr = c_string_from_bytes(b"shared");
    // The payload address is shared. The header stays allocated until
    // every retain has a matching release, after both scopes join.
    let address = ptr as usize;
    let threads = 8;
    let barrier = Arc::new(Barrier::new(threads));
    std::thread::scope(|scope| {
        for _ in 0..threads {
            let barrier = Arc::clone(&barrier);
            scope.spawn(move || {
                barrier.wait();
                assert_eq!(bn_rt_str_retain(address as *mut c_char), 0);
            });
        }
    });
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(move || {
                assert_eq!(bn_rt_str_release(address as *mut c_char), 0);
            });
        }
    });
    assert_eq!(bn_rt_str_len(ptr), 6);
    assert_eq!(bn_rt_str_release(ptr), 0);
    assert_eq!(live_string_count(), before);
}

#[test]
fn release_of_a_zero_count_traps() {
    const CHILD: &str = "BN_STRING_RELEASE_ZERO_CHILD";
    const NAME: &str = "string::tests::release_of_a_zero_count_traps";
    if std::env::var_os(CHILD).is_none() {
        let result = super::reexec::run_exact_child(NAME, CHILD);
        assert!(!result.status.success());
        let stderr = String::from_utf8_lossy(&result.stderr);
        assert!(
            stderr.contains("released after its count reached zero"),
            "{stderr}"
        );
        return;
    }
    let ptr = c_string_from_bytes(b"x");
    header_mut(ptr)
        .expect("header")
        .ref_count
        .store(0, Ordering::Relaxed);
    bn_rt_str_release(ptr);
}

#[test]
fn retain_past_the_maximum_traps() {
    const CHILD: &str = "BN_STRING_RETAIN_OVERFLOW_CHILD";
    const NAME: &str = "string::tests::retain_past_the_maximum_traps";
    if std::env::var_os(CHILD).is_none() {
        let result = super::reexec::run_exact_child(NAME, CHILD);
        assert!(!result.status.success());
        let stderr = String::from_utf8_lossy(&result.stderr);
        assert!(
            stderr.contains("retain count exceeded the maximum"),
            "{stderr}"
        );
        return;
    }
    let ptr = c_string_from_bytes(b"x");
    header_mut(ptr)
        .expect("header")
        .ref_count
        .store(MAX_STRING_REF_COUNT, Ordering::Relaxed);
    bn_rt_str_retain(ptr);
}

#[cfg(debug_assertions)]
#[test]
fn release_of_a_forged_foreign_string_traps_in_debug_builds() {
    #[repr(C, align(8))]
    struct ForgedString {
        header: StringHeader,
        payload: [u8; 8],
    }

    const CHILD: &str = "BN_STRING_RELEASE_FORGED_CHILD";
    const NAME: &str = "string::tests::release_of_a_forged_foreign_string_traps_in_debug_builds";
    if std::env::var_os(CHILD).is_none() {
        let result = super::reexec::run_exact_child(NAME, CHILD);
        assert!(!result.status.success());
        let stderr = String::from_utf8_lossy(&result.stderr);
        assert!(
            stderr.contains("released after its count reached zero"),
            "{stderr}"
        );
        return;
    }
    let forged = ForgedString {
        header: StringHeader {
            ref_count: AtomicU64::new(1),
            len: 4,
        },
        payload: *b"fake\0\0\0\0",
    };
    let ptr = forged.payload.as_ptr().cast::<c_char>();
    bn_rt_str_release(ptr);
}

#[test]
fn uniquely_owned_concat_appends_in_place_and_preserves_shared_snapshots() {
    let mut acc = c_string_from_bytes(b"start");
    let chunk = c_string_from_bytes(b"-ab");
    // First append upgrades `acc` to a growable capacity buffer.
    let next = bn_rt_str_concat_owned(acc, -1, chunk, -1);
    assert_eq!(bn_rt_str_release(acc), 0);
    acc = next;
    let grown_addr = acc as usize;
    // Borrowing `bn_rt_str_concat` does NOT mutate `acc` in place even when ref_count == 1.
    let borrowed = bn_rt_str_concat(acc, -1, chunk, -1);
    assert_ne!(borrowed as usize, grown_addr);
    assert_eq!(slice_from_raw(acc), Some(&b"start-ab"[..]));
    assert_eq!(slice_from_raw(borrowed), Some(&b"start-ab-ab"[..]));
    assert_eq!(bn_rt_str_release(borrowed), 0);
    // Owned append while uniquely owned reuses `acc` in place.
    let in_place = bn_rt_str_concat_owned(acc, -1, chunk, -1);
    assert_eq!(in_place as usize, grown_addr);
    assert_eq!(bn_rt_str_release(acc), 0);
    acc = in_place;
    assert_eq!(slice_from_raw(acc), Some(&b"start-ab-ab"[..]));

    // Sharing `acc` (`let y = acc`) prevents in-place mutation of `y`.
    assert_eq!(bn_rt_str_retain(acc), 0);
    let snapshot = acc;
    let branched = bn_rt_str_concat_owned(acc, -1, chunk, -1);
    assert_ne!(branched as usize, snapshot as usize);
    assert_eq!(bn_rt_str_release(acc), 0);
    acc = branched;
    assert_eq!(slice_from_raw(snapshot), Some(&b"start-ab-ab"[..]));
    assert_eq!(slice_from_raw(acc), Some(&b"start-ab-ab-ab"[..]));

    assert_eq!(bn_rt_str_release(snapshot), 0);
    assert_eq!(bn_rt_str_release(acc), 0);
    assert_eq!(bn_rt_str_release(chunk), 0);
}

#[test]
fn string_allocation_above_limit_records_allocation_too_large_and_returns_none() {
    for oversized in [MAX_STRING_BYTES + 1, usize::MAX] {
        let mut called = false;
        let allocated = try_allocate_string_with_capacity(oversized, oversized, |_| {
            called = true;
        });
        assert!(
            allocated.is_none(),
            "oversized string ({oversized}) must not allocate"
        );
        assert!(!called, "oversized string must not invoke payload writer");
    }
    let dummy = b"x";
    assert!(
        bn_rt_str_from_bytes(dummy.as_ptr(), MAX_STRING_BYTES + 1).is_null(),
        "bn_rt_str_from_bytes must return null above MAX_STRING_BYTES without terminating"
    );
    assert!(
        bn_rt_str_from_bytes(dummy.as_ptr(), usize::MAX).is_null(),
        "bn_rt_str_from_bytes must return null on usize::MAX without UB"
    );
}

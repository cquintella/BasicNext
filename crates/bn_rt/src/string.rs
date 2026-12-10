// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! C ABI for Basic Next native strings.
//!
//! Every non-null STRING payload is preceded by a 16-byte header. Callers
//! read it directly: nothing guesses whether the header exists.
//! `[ ref_count: AtomicU64 ][ len: u64 ][ bytes... ]`
//! The value pointer is `base + 16`. A STRING is `len` bytes of UTF-8 and is
//! delimited by `len`, not by a terminator: it may contain U+0000 (0.7.md,
//! "`STRING`"), and every reader takes exactly `len` bytes. The allocator writes
//! one 0 byte after the payload as a guard; it is not part of the value and
//! no reader may rely on it.
//! `ref_count == u64::MAX` is immortal (a static literal).

use std::collections::HashSet;
use std::ffi::{CStr, c_char};
use std::io::Write as _;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock, PoisonError};

use super::{LibcStdout, trap_abi};

static TRACKED_CAPACITIES: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Capacity table for uniquely owned heap strings grown by `bn_rt_str_concat`.
/// Tracks `(payload_address -> payload_capacity_bytes)` without changing the
/// 16-byte `[ref_count u64][len u64]` header ABI.
fn string_capacities() -> &'static Mutex<std::collections::HashMap<usize, usize>> {
    static CAPACITIES: OnceLock<Mutex<std::collections::HashMap<usize, usize>>> = OnceLock::new();
    CAPACITIES.get_or_init(|| Mutex::new(std::collections::HashMap::new()))
}

fn record_string_capacity(ptr: *const c_char, capacity: usize) {
    let inserted = string_capacities()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(ptr.expose_provenance(), capacity)
        .is_none();
    if inserted {
        TRACKED_CAPACITIES.fetch_add(1, Ordering::Release);
    }
}

fn take_string_capacity(ptr: *const c_char) -> Option<usize> {
    if TRACKED_CAPACITIES.load(Ordering::Acquire) == 0 {
        return None;
    }
    let removed = string_capacities()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .remove(&ptr.expose_provenance());
    if removed.is_some() {
        TRACKED_CAPACITIES.fetch_sub(1, Ordering::Release);
    }
    removed
}

fn clear_string_capacity(ptr: *const c_char) {
    if TRACKED_CAPACITIES.load(Ordering::Acquire) == 0 {
        return;
    }
    if string_capacities()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .remove(&ptr.expose_provenance())
        .is_some()
    {
        TRACKED_CAPACITIES.fetch_sub(1, Ordering::Release);
    }
}

#[cfg(debug_assertions)]
fn live_heap_strings() -> &'static Mutex<HashSet<usize>> {
    static REGISTRY: OnceLock<Mutex<HashSet<usize>>> = OnceLock::new();
    REGISTRY.get_or_init(|| Mutex::new(HashSet::new()))
}

#[cfg(debug_assertions)]
fn register_heap_string(ptr: *const c_char) {
    let addr = ptr.expose_provenance();
    live_heap_strings()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(addr);
}

#[cfg(debug_assertions)]
fn unregister_heap_string(ptr: *const c_char) -> bool {
    live_heap_strings()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .remove(&ptr.expose_provenance())
}

#[cfg(debug_assertions)]
fn is_registered_heap_string(ptr: *const c_char) -> bool {
    live_heap_strings()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .contains(&ptr.expose_provenance())
}

const MAX_FREED_ERROR_RECORDS: usize = 65_536;

struct ErrorRecordRegistry {
    live: HashSet<usize>,
    freed: HashSet<usize>,
}

fn error_record_registry() -> &'static Mutex<ErrorRecordRegistry> {
    static REGISTRY: OnceLock<Mutex<ErrorRecordRegistry>> = OnceLock::new();
    REGISTRY.get_or_init(|| {
        Mutex::new(ErrorRecordRegistry {
            live: HashSet::new(),
            freed: HashSet::new(),
        })
    })
}

/// Live `TaggedErrorRecord` allocations. Tests read it; not a HOST surface.
static LIVE_ERROR_RECORDS: AtomicU64 = AtomicU64::new(0);
/// Count of `TaggedErrorRecord` allocations ever created in this process.
/// Allows the `STRING` release fast path to skip the error-record registry lock
/// when no error record has been created.
static TOTAL_ERROR_RECORDS_CREATED: AtomicU64 = AtomicU64::new(0);

/// How many heap `TaggedErrorRecord`s have not been freed yet.
#[must_use]
pub fn live_error_record_count() -> u64 {
    LIVE_ERROR_RECORDS.load(Ordering::Acquire)
}

pub(crate) fn register_error_record(ptr: *const c_char) {
    let addr = ptr.expose_provenance();
    let mut guard = error_record_registry()
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    guard.freed.remove(&addr);
    guard.live.insert(addr);
    drop(guard);
    TOTAL_ERROR_RECORDS_CREATED.fetch_add(1, Ordering::Release);
    LIVE_ERROR_RECORDS.fetch_add(1, Ordering::Release);
}

fn clear_freed_error_record(ptr: *const c_char) {
    if TOTAL_ERROR_RECORDS_CREATED.load(Ordering::Acquire) == 0 {
        return;
    }
    let addr = ptr.expose_provenance();
    error_record_registry()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .freed
        .remove(&addr);
}

fn unregister_error_record(ptr: *const c_char) -> bool {
    let addr = ptr.expose_provenance();
    let mut guard = error_record_registry()
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    let removed = guard.live.remove(&addr);
    if removed {
        if guard.freed.len() >= MAX_FREED_ERROR_RECORDS {
            guard.freed.clear();
        }
        guard.freed.insert(addr);
    }
    removed
}

fn is_registered_error_record(ptr: *const c_char) -> bool {
    if TOTAL_ERROR_RECORDS_CREATED.load(Ordering::Acquire) == 0 {
        return false;
    }
    error_record_registry()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .live
        .contains(&ptr.expose_provenance())
}

fn was_freed_error_record(ptr: *const c_char) -> bool {
    if TOTAL_ERROR_RECORDS_CREATED.load(Ordering::Acquire) == 0 {
        return false;
    }
    error_record_registry()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .freed
        .contains(&ptr.expose_provenance())
}

/// Sentinel reference count of a static literal. Retain and release leave it.
pub(crate) const IMMORTAL_REF_COUNT: u64 = u64::MAX;

/// Highest count a heap string may reach. The next retain traps.
pub(crate) const MAX_STRING_REF_COUNT: u64 = i64::MAX as u64;

/// Count a fresh heap string starts at.
const INITIAL_REF_COUNT: u64 = 1;

/// The header immediately preceding the text payload.
#[repr(C, align(8))]
pub(crate) struct StringHeader {
    pub ref_count: AtomicU64,
    pub len: u64,
}

pub(crate) const HEADER_SIZE: usize = std::mem::size_of::<StringHeader>();

/// A static empty STRING: an immortal header followed by its NUL.
#[repr(C, align(8))]
struct StaticString {
    header: StringHeader,
    nul: [u8; std::mem::align_of::<StringHeader>()],
}

static EMPTY_STRING: StaticString = StaticString {
    header: StringHeader {
        ref_count: AtomicU64::new(IMMORTAL_REF_COUNT),
        len: 0,
    },
    nul: [0; std::mem::align_of::<StringHeader>()],
};

/// The payload of the static empty STRING. It is never freed: retain and
/// release leave an immortal count unchanged.
#[must_use]
pub fn empty_string() -> *const c_char {
    // The pointer keeps the provenance of the whole static, header included.
    std::ptr::addr_of!(EMPTY_STRING)
        .cast::<c_char>()
        .wrapping_add(HEADER_SIZE)
}

/// Heap strings currently alive. Tests read it; it is not a HOST surface.
static LIVE_STRINGS: AtomicU64 = AtomicU64::new(0);

/// How many heap strings have not been freed yet. Test hook, not a HOST surface.
#[must_use]
pub fn live_string_count() -> u64 {
    LIVE_STRINGS.load(Ordering::Acquire)
}

/// C ABI diagnostic/test hook returning the live heap STRING count.
#[allow(unsafe_code, reason = "C ABI diagnostic/test hook")]
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_str_live_count() -> u64 {
    live_string_count()
}

/// The header of a STRING payload.
///
/// # Safety
///
/// `ptr` is null or points at a payload whose header occupies the
/// `HEADER_SIZE` bytes before it, aligned to 8.
#[allow(unsafe_code, clippy::cast_ptr_alignment)]
fn header_mut<'a>(ptr: *mut c_char) -> Option<&'a StringHeader> {
    let addr = ptr as usize;
    if ptr.is_null()
        || addr < HEADER_SIZE
        || !addr.is_multiple_of(std::mem::align_of::<StringHeader>())
    {
        return None;
    }
    // SAFETY: Every non-null STRING payload has this header.
    let header_ptr = unsafe { ptr.cast::<u8>().sub(HEADER_SIZE).cast::<StringHeader>() };
    // SAFETY: `header_ptr` is the aligned header of a live STRING, read only.
    let header = unsafe { &*header_ptr };
    let rc = header.ref_count.load(Ordering::Relaxed);
    if rc > MAX_STRING_REF_COUNT && rc != IMMORTAL_REF_COUNT {
        return None;
    }
    if header.len > i32::MAX as u64 {
        return None;
    }
    Some(header)
}

/// Ends the program. The sentence comes from the string catalog.
#[expect(
    clippy::exit,
    reason = "a runtime trap ends the program: the language's defined outcome of this failure"
)]
fn trap_count(key: &'static str) -> ! {
    trap_abi::mark_trapped();
    let message = bn_catalog::text("string", key);
    let _ = writeln!(std::io::stderr(), "{message}");
    std::process::exit(1);
}

/// Increments the buffer count. An immortal literal is unchanged.
#[allow(unsafe_code)]
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_str_retain(ptr: *const c_char) -> i32 {
    let Some(header) = header_mut(ptr.cast_mut()).or_else(|| live_record_header(ptr)) else {
        return 0;
    };
    loop {
        let current = header.ref_count.load(Ordering::Relaxed);
        if current == IMMORTAL_REF_COUNT {
            return 0;
        }
        if current == 0 {
            trap_count("release-of-zero");
        }
        if current >= MAX_STRING_REF_COUNT {
            trap_count("retain-overflow");
        }
        if header
            .ref_count
            .compare_exchange_weak(current, current + 1, Ordering::AcqRel, Ordering::Relaxed)
            .is_ok()
        {
            return 0;
        }
    }
}

/// Decrements the buffer count and frees it at the transition 1→0.
/// An immortal literal and a null pointer are unchanged. A count already 0 traps.
#[allow(unsafe_code)]
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_str_release(ptr: *const c_char) -> i32 {
    if !ptr.is_null() && was_freed_error_record(ptr) {
        trap_count("release-of-zero");
    }
    if let Some(header) = record_header_for_release(ptr) {
        loop {
            let current = header.ref_count.load(Ordering::Relaxed);
            if current == IMMORTAL_REF_COUNT {
                return 0;
            }
            if current == 0 {
                trap_count("release-of-zero");
            }
            if !is_registered_error_record(ptr) {
                trap_count("release-of-zero");
            }
            if header
                .ref_count
                .compare_exchange_weak(current, current - 1, Ordering::Release, Ordering::Relaxed)
                .is_err()
            {
                continue;
            }
            if current == 1 {
                std::sync::atomic::fence(Ordering::Acquire);
                if !unregister_error_record(ptr) {
                    trap_count("release-of-zero");
                }
                LIVE_ERROR_RECORDS.fetch_sub(1, Ordering::Release);
                // SAFETY: `ptr` is a live `ErrorRecord` whose reference count dropped 1 -> 0.
                unsafe { free_record(ptr) };
            }
            return 0;
        }
    }
    let Some(header) = header_mut(ptr.cast_mut()) else {
        return 0;
    };
    loop {
        let current = header.ref_count.load(Ordering::Relaxed);
        if current == IMMORTAL_REF_COUNT {
            return 0;
        }
        if current == 0 {
            trap_count("release-of-zero");
        }
        #[cfg(debug_assertions)]
        if !is_registered_heap_string(ptr) {
            trap_count("release-of-zero");
        }
        if header
            .ref_count
            .compare_exchange_weak(current, current - 1, Ordering::Release, Ordering::Relaxed)
            .is_err()
        {
            continue;
        }
        if current == 1 {
            std::sync::atomic::fence(Ordering::Acquire);
            #[cfg(debug_assertions)]
            if !unregister_heap_string(ptr) {
                trap_count("release-of-zero");
            }
            clear_string_capacity(ptr);
            LIVE_STRINGS.fetch_sub(1, Ordering::Release);
            // SAFETY: a non-null STRING is preceded by its header; the allocation is the header, the payload and a trailing NUL, and a null allocation is not read.
            let base = unsafe { ptr.cast::<u8>().sub(HEADER_SIZE) };
            // SAFETY: `base` is the block `c_string_from_bytes` allocated, and
            // this thread observed the count fall from 1 to 0.
            unsafe { libc::free(base.cast::<libc::c_void>().cast_mut()) };
        }
        return 0;
    }
}

/// Catalog entry `string` / `msg.string_size_fits_address_space`.
#[must_use]
pub fn string_size_fits_address_space() -> &'static str {
    bn_catalog::text("string", "msg.string_size_fits_address_space")
}

/// Allocates one heap STRING of `len` payload bytes with `capacity >= len` and a trailing NUL.
/// The caller initializes the `len` payload bytes via `write_payload`.
#[allow(unsafe_code)]
#[allow(clippy::cast_ptr_alignment)]
fn allocate_string_with_capacity(
    len: usize,
    capacity: usize,
    write_payload: impl FnOnce(*mut u8),
) -> *mut c_char {
    if len > i32::MAX as usize {
        trap_count("msg.string_size_fits_address_space");
    }
    let cap = capacity.max(len).min(i32::MAX as usize);
    let Some(total_alloc) = HEADER_SIZE
        .checked_add(cap)
        .and_then(|size| size.checked_add(1))
    else {
        trap_count("msg.string_size_fits_address_space");
    };

    // SAFETY: the size is header + capacity + NUL, and malloc returns that many
    // bytes or null.
    let base = unsafe { libc::malloc(total_alloc) }.cast::<u8>();
    if base.is_null() {
        trap_count("msg.string_size_fits_address_space");
    }
    let Ok(len_u64) = u64::try_from(len) else {
        trap_count("msg.string_length_fits_u64");
    };
    // The block is `HEADER_SIZE + cap + 1` bytes from `malloc`, aligned for any
    // type: the header, then the payload, then a NUL.
    // SAFETY: the header fits at the start of the block, which is aligned.
    unsafe {
        base.cast::<StringHeader>().write(StringHeader {
            ref_count: AtomicU64::new(INITIAL_REF_COUNT),
            len: len_u64,
        });
    }
    // SAFETY: `HEADER_SIZE` is inside the block.
    let data_ptr = unsafe { base.add(HEADER_SIZE) };
    write_payload(data_ptr);
    // SAFETY: the NUL byte at `len` is inside the block (`len <= cap`).
    let terminator = unsafe { data_ptr.add(len) };
    // SAFETY: `terminator` is inside the block.
    unsafe { terminator.write(0) };
    let payload = data_ptr.cast::<c_char>();
    clear_freed_error_record(payload);
    #[cfg(debug_assertions)]
    register_heap_string(payload);
    if cap > len {
        record_string_capacity(payload, cap);
    }
    LIVE_STRINGS.fetch_add(1, Ordering::Release);
    payload
}

/// Allocates one heap STRING of `len` payload bytes with a trailing NUL.
/// The caller initializes the `len` payload bytes via `write_payload`.
#[allow(unsafe_code)]
fn allocate_string_with(len: usize, write_payload: impl FnOnce(*mut u8)) -> *mut c_char {
    allocate_string_with_capacity(len, len, write_payload)
}

/// A NUL-terminated runtime copy of `text`, for LLVM strings.
#[must_use]
pub fn c_string(text: &str) -> *mut c_char {
    c_string_from_bytes(text.as_bytes())
}

/// Allocates one heap STRING: header, a copy of `bytes`, and a trailing NUL.
/// The returned pointer is the payload. Its count starts at 1.
#[allow(unsafe_code)]
pub fn c_string_from_bytes(bytes: &[u8]) -> *mut c_char {
    allocate_string_with(bytes.len(), |data_ptr| {
        // SAFETY: the payload region holds `bytes.len()` bytes and does not overlap
        // the caller's `bytes`, which the block was just allocated apart from.
        unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), data_ptr, bytes.len()) };
    })
}

/// Copies an operating-system C string (`argv`) into a STRING. The source is
/// not a STRING: it has no header, so the copy stops at its terminating NUL.
#[allow(unsafe_code)]
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_cstr_copy(ptr: *const c_char) -> *mut c_char {
    if ptr.is_null() {
        return std::ptr::null_mut();
    }
    // SAFETY: `ptr` is a NUL-terminated C string owned by the process image
    // (`main`'s argv), not a STRING payload.
    let bytes = unsafe { CStr::from_ptr(ptr) }.to_bytes();
    c_string_from_bytes(bytes)
}

/// The payload bytes of a STRING. The length is the header's, so a NUL inside
/// the value is data.
#[allow(unsafe_code)]
pub fn slice_from_raw<'a>(ptr: *const c_char) -> Option<&'a [u8]> {
    let header = header_mut(ptr.cast_mut())?;
    let count = usize::try_from(header.len).ok()?;
    // SAFETY: The header's `len` is the number of payload bytes this
    // constructor, or the compiler's static header, wrote.
    Some(unsafe { std::slice::from_raw_parts(ptr.cast::<u8>(), count) })
}

/// The payload as an owned `String`, including a U+0000 when `len` says it is there.
pub fn string_text(ptr: *const c_char) -> Option<String> {
    let bytes = slice_from_raw(ptr)?;
    String::from_utf8(bytes.to_vec()).ok()
}

/// Encodes one Unicode scalar into a 64-bit integer in native byte order.
pub(crate) fn pack_utf8(character: char) -> u64 {
    let mut encoded = [0_u8; 4];
    let text = character.encode_utf8(&mut encoded);
    let mut bytes = [0_u8; size_of::<u64>()];
    bytes[..text.len()].copy_from_slice(text.as_bytes());
    u64::from_ne_bytes(bytes)
}

/// Allocates a new string from a single Unicode scalar code point.
#[allow(unsafe_code)]
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_str_from_char(code: i64) -> *mut c_char {
    let Some(character) = u32::try_from(code).ok().and_then(char::from_u32) else {
        return std::ptr::null_mut();
    };
    let mut buf = [0_u8; 4];
    let encoded = character.encode_utf8(&mut buf);
    c_string_from_bytes(encoded.as_bytes())
}

/// A STRING of one scalar packed by [`pack_utf8`]. Zero is U+0000, one byte,
/// because a packed scalar is never empty.
#[allow(unsafe_code)]
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_str_from_packed(packed: u64) -> *mut c_char {
    if packed == 0 {
        return c_string_from_bytes(&[0]);
    }
    let bytes = packed.to_ne_bytes();
    let end = bytes
        .iter()
        .position(|byte| *byte == 0)
        .unwrap_or(bytes.len());
    c_string_from_bytes(&bytes[..end])
}

/// Allocates a heap STRING from a C byte buffer so external libraries cross via C ABI.
#[allow(unsafe_code)]
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_str_from_bytes(bytes: *const u8, len: usize) -> *mut c_char {
    if bytes.is_null() || len == 0 {
        return c_string_from_bytes(&[]);
    }
    // SAFETY: `bytes` is valid for `len` bytes from the caller for this call.
    let slice = unsafe { std::slice::from_raw_parts(bytes, len) };
    c_string_from_bytes(slice)
}

/// Returns a pointer to validated UTF-8 bytes inside `ptr` and writes their byte length.
#[allow(unsafe_code)]
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_str_utf8_bytes(ptr: *const c_char, out_len: *mut usize) -> *const u8 {
    let Some(bytes) = slice_from_raw(ptr) else {
        return std::ptr::null();
    };
    if std::str::from_utf8(bytes).is_err() {
        return std::ptr::null();
    }
    if !out_len.is_null() {
        // SAFETY: `out_len` was checked non-null and points to a caller-owned slot.
        unsafe { out_len.write(bytes.len()) };
    }
    bytes.as_ptr()
}

/// Concatenates two native strings `(left_ptr, left_len)` and `(right_ptr, right_len)`
/// into a newly allocated buffer holding `left + right` with a trailing NUL byte
/// (never mutating `left_ptr`).
#[allow(unsafe_code)]
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_str_concat(
    left_ptr: *const c_char,
    _left_len: i64,
    right_ptr: *const c_char,
    _right_len: i64,
) -> *mut c_char {
    string_concat(left_ptr, right_ptr, false)
}

/// Concatenates two strings, appending in place when `left_ptr` is uniquely
/// consumed (`ref_count == 1` with tracked spare capacity in [`string_capacities`])
/// and `left_ptr != right_ptr`. The in-place result is `left_ptr` itself with
/// `ref_count` raised `1 -> 2`, so the caller's single release of `left_ptr`
/// balances ownership in amortized O(1) time.
#[allow(unsafe_code)]
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_str_concat_owned(
    left_ptr: *const c_char,
    _left_len: i64,
    right_ptr: *const c_char,
    _right_len: i64,
) -> *mut c_char {
    string_concat(left_ptr, right_ptr, true)
}

#[allow(unsafe_code, clippy::cast_ptr_alignment)]
fn string_concat(
    left_ptr: *const c_char,
    right_ptr: *const c_char,
    allow_in_place: bool,
) -> *mut c_char {
    let left_len = slice_from_raw(left_ptr).map_or(0, <[u8]>::len);
    let right = slice_from_raw(right_ptr).unwrap_or(&[]);
    let right_len = right.len();
    let Some(total_len) = left_len
        .checked_add(right_len)
        .filter(|total| i32::try_from(*total).is_ok())
    else {
        trap_count("msg.string_size_fits_address_space");
    };

    let left_rc = header_mut(left_ptr.cast_mut()).map(|h| h.ref_count.load(Ordering::Acquire));
    if allow_in_place
        && left_ptr != right_ptr
        && right_len > 0
        && left_rc == Some(1)
        && let Some(cap) = take_string_capacity(left_ptr)
    {
        if total_len <= cap {
            // Append in place into the spare capacity of `left_ptr`.
            let data_ptr = left_ptr.cast::<u8>().cast_mut();
            // SAFETY: `left_len` is within the allocated capacity `cap`.
            let tail_ptr = unsafe { data_ptr.add(left_len) };
            // SAFETY: `left_ptr` is uniquely consumed, `left_ptr != right_ptr`,
            // and `tail_ptr` has at least `right_len` writable bytes.
            unsafe { std::ptr::copy_nonoverlapping(right.as_ptr(), tail_ptr, right_len) };
            // SAFETY: `total_len <= cap`, and the block holds `cap + 1` payload/NUL bytes.
            let nul_ptr = unsafe { data_ptr.add(total_len) };
            // SAFETY: `nul_ptr` is inside the allocation.
            unsafe { nul_ptr.write(0) };
            // SAFETY: `data_ptr` is `HEADER_SIZE` bytes past the start of the block.
            let header_ptr = unsafe { data_ptr.sub(HEADER_SIZE).cast::<StringHeader>() };
            let Ok(total_u64) = u64::try_from(total_len) else {
                trap_count("msg.string_length_fits_u64");
            };
            // SAFETY: `header_ptr` points to the uniquely consumed `StringHeader`,
            // and no shared `&StringHeader` reference remains live here.
            let header_mut_ref = unsafe { &mut *header_ptr };
            header_mut_ref.len = total_u64;
            header_mut_ref.ref_count.store(2, Ordering::Release);
            record_string_capacity(left_ptr, cap);
            return left_ptr.cast_mut();
        }
        // Not enough spare capacity: allocate geometric growth (`max(total_len, cap * 2)`).
        let grown_cap = total_len
            .max(cap.saturating_mul(2))
            .max(64)
            .min(i32::MAX as usize);
        let left_bytes = slice_from_raw(left_ptr).unwrap_or(&[]);
        return allocate_string_with_capacity(total_len, grown_cap, |data_ptr| {
            // SAFETY: `data_ptr` has `grown_cap >= total_len` writable bytes.
            unsafe { std::ptr::copy_nonoverlapping(left_bytes.as_ptr(), data_ptr, left_len) };
            // SAFETY: `left_len <= total_len`.
            let tail_ptr = unsafe { data_ptr.add(left_len) };
            // SAFETY: `tail_ptr` has at least `right_len` writable bytes.
            unsafe { std::ptr::copy_nonoverlapping(right.as_ptr(), tail_ptr, right_len) };
        });
    }

    let left_bytes = slice_from_raw(left_ptr).unwrap_or(&[]);
    let initial_cap = if left_len > 0 && right_len > 0 && left_rc == Some(1) {
        total_len.saturating_mul(2).max(64).min(i32::MAX as usize)
    } else {
        total_len
    };
    allocate_string_with_capacity(total_len, initial_cap, |data_ptr| {
        // SAFETY: `data_ptr` has `initial_cap >= total_len` writable bytes and is freshly allocated.
        unsafe { std::ptr::copy_nonoverlapping(left_bytes.as_ptr(), data_ptr, left_len) };
        // SAFETY: `left_len <= total_len`.
        let tail_ptr = unsafe { data_ptr.add(left_len) };
        // SAFETY: `tail_ptr` has at least `right_len` writable bytes.
        unsafe { std::ptr::copy_nonoverlapping(right.as_ptr(), tail_ptr, right_len) };
    })
}

/// Orders two strings by Unicode scalar (`-1`, `0`, `1`). Valid UTF-8 byte
/// order is scalar order (0.7.md, STRING comparisons).
#[allow(unsafe_code)]
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_str_cmp(left: *const c_char, right: *const c_char) -> i32 {
    if left == right {
        return 0;
    }
    // `slice_from_raw` reads only the header length that precedes a STRING
    // payload. A null pointer is an empty string.
    let left = slice_from_raw(left).unwrap_or(&[]);
    let right = slice_from_raw(right).unwrap_or(&[]);
    match left.cmp(right) {
        std::cmp::Ordering::Less => -1,
        std::cmp::Ordering::Equal => 0,
        std::cmp::Ordering::Greater => 1,
    }
}

/// Returns equality of two strings (1 if equal, 0 if not).
#[allow(unsafe_code)]
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_str_eq(left: *const c_char, right: *const c_char) -> i32 {
    if left == right {
        return 1;
    }
    match (slice_from_raw(left), slice_from_raw(right)) {
        (Some(l), Some(r)) => i32::from(l == r),
        _ => 0,
    }
}

/// Returns the number of Unicode scalar values in the string.
#[allow(unsafe_code)]
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_str_len(text: *const c_char) -> i32 {
    let Some(bytes) = slice_from_raw(text) else {
        return 0;
    };
    match std::str::from_utf8(bytes) {
        Ok(valid) => i32::try_from(valid.chars().count()).unwrap_or(i32::MAX),
        Err(_) => 0,
    }
}

/// Returns the Unicode scalar value of the first character, or -1 if empty or invalid.
#[allow(unsafe_code)]
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_str_asc(text: *const c_char) -> i64 {
    let Some(bytes) = slice_from_raw(text) else {
        return -1;
    };
    std::str::from_utf8(bytes)
        .ok()
        .and_then(|text| text.chars().next())
        .map_or(-1, |character| i64::from(u32::from(character)))
}

/// Unicode lowercase (full Unicode case mapping). Returns a freshly allocated
/// NUL-terminated UTF-8 string buffer.
#[allow(unsafe_code)]
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_str_to_lower(text: *const c_char) -> *mut c_char {
    let Some(bytes) = slice_from_raw(text) else {
        return c_string_from_bytes(b"");
    };
    let lowered = std::str::from_utf8(bytes).map_or_else(|_| String::new(), str::to_lowercase);
    c_string_from_bytes(lowered.as_bytes())
}

/// Unicode uppercase (full Unicode case mapping). Returns a freshly allocated
/// NUL-terminated UTF-8 string buffer.
#[allow(unsafe_code)]
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_str_to_upper(text: *const c_char) -> *mut c_char {
    let Some(bytes) = slice_from_raw(text) else {
        return c_string_from_bytes(b"");
    };
    let uppered = std::str::from_utf8(bytes).map_or_else(|_| String::new(), str::to_uppercase);
    c_string_from_bytes(uppered.as_bytes())
}

/// Classic BASIC numeric prefix conversion (`VAL(text AS STRING) AS FLOAT`).
#[allow(unsafe_code)]
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_str_val(text: *const c_char) -> f64 {
    let Some(bytes) = slice_from_raw(text) else {
        return 0.0;
    };
    std::str::from_utf8(bytes).map_or(0.0, bn_core_text::parse_val)
}

/// Returns one UTF-8 scalar packed in native byte order. U+0000 is allowed.
#[allow(unsafe_code)]
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_str_char_utf8(code: i64) -> u64 {
    let Some(character) = u32::try_from(code).ok().and_then(char::from_u32) else {
        return u64::MAX;
    };
    pack_utf8(character)
}

/// Returns `STRING[index]` as one NUL-terminated UTF-8 scalar packed in native byte order.
#[allow(unsafe_code)]
#[unsafe(no_mangle)]
#[expect(
    clippy::exit,
    reason = "a runtime trap ends the program: the language's defined outcome of this failure"
)]
pub extern "C" fn bn_rt_str_index_utf8(
    text: *const c_char,
    index: i32,
    trap: *const c_char,
) -> u64 {
    let bytes = slice_from_raw(text).unwrap_or_default();
    let valid_text = std::str::from_utf8(bytes).unwrap_or_default();
    let character = usize::try_from(index)
        .ok()
        .and_then(|position| valid_text.chars().nth(position));
    let Some(character) = character else {
        let length = i128::try_from(valid_text.chars().count()).unwrap_or(i128::MAX);
        trap_abi::report(trap, [index.into(), length]);
        std::process::exit(1);
    };
    pack_utf8(character)
}

/// Emits the exact UTF-8 bytes of a string to stdout without terminating early at NUL.
#[allow(unsafe_code)]
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_print_str(text: *const c_char, _len: i64) {
    if let Some(bytes) = slice_from_raw(text) {
        let _ = LibcStdout.write_all(bytes);
    }
}

thread_local! {
    /// Set when this thread's last `bn_rt_input_line` failed to read (an
    /// `INPUT_ERROR` it recorded), as opposed to reaching the end of input.
    static INPUT_FAILED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// One line from stdin, without its trailing newline. Null means end of input
/// or a failed read: [`bn_rt_input_failed`] tells them apart, and a failed
/// read records its `INPUT_ERROR` for the calling site to report, as `bni`
/// stops there.
/// `reusable` is unused: the caller releases the previous buffer.
#[allow(unsafe_code)]
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_input_line(_reusable: *mut c_char) -> *mut c_char {
    let mut line = String::new();
    let read = std::io::stdin().read_line(&mut line);
    INPUT_FAILED.with(|failed| failed.set(read.is_err()));
    match read {
        Ok(0) => std::ptr::null_mut(),
        Err(error) => {
            crate::trap_abi::record_failure(crate::RuntimeFailure {
                code: bn_catalog::text("console", "input.error_code"),
                facts: vec![("detail", crate::cannot_read_input(&error))],
            });
            std::ptr::null_mut()
        }
        Ok(_) => {
            if line.ends_with('\n') {
                line.pop();
                if line.ends_with('\r') {
                    line.pop();
                }
            }
            c_string_from_bytes(line.as_bytes())
        }
    }
}

/// Nonzero when this thread's last `bn_rt_input_line` failed to read; its
/// `INPUT_ERROR` is recorded for `bn_rt_trap_report_failure`.
#[allow(unsafe_code)]
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_input_failed() -> i32 {
    i32::from(INPUT_FAILED.with(std::cell::Cell::get))
}

// The error record shares the STRING header and its release path: a STRING
// slot may hold one, and releasing one releases its STRING fields.

/// Tag stored in `StringHeader::len` of a heap-allocated [`ErrorRecord`].
/// A regular `STRING` has `len <= i32::MAX as u64`, so `header_mut` rejects
/// records while `is_record` identifies them in O(1) without locking.
pub(crate) const ERROR_RECORD_TAG: u64 = (1_u64 << 63) | 0x4552_524F_5252_4543;

/// One native `Error`'s fields: its code and owned NUL-terminated texts.
#[repr(C)]
pub(crate) struct ErrorRecord {
    pub(crate) code: i64,
    pub(crate) message: *mut c_char,
    pub(crate) operation: *mut c_char,
    pub(crate) cause: *mut c_char,
}

/// Heap block for a refcounted [`ErrorRecord`]: a 16-byte [`StringHeader`]
/// followed by the record payload (whose address is `base + HEADER_SIZE`).
#[repr(C, align(8))]
pub(crate) struct TaggedErrorRecord {
    pub(crate) header: StringHeader,
    pub(crate) record: ErrorRecord,
}

/// Returns the header of `pointer` when it is a live refcounted [`ErrorRecord`].
#[allow(unsafe_code, clippy::cast_ptr_alignment)]
pub(crate) fn live_record_header<'a>(pointer: *const c_char) -> Option<&'a StringHeader> {
    let addr = pointer as usize;
    if pointer.is_null()
        || addr < HEADER_SIZE
        || !addr.is_multiple_of(std::mem::align_of::<StringHeader>())
    {
        return None;
    }
    if !is_registered_error_record(pointer) {
        return None;
    }
    // SAFETY: `pointer` is a registered live `ErrorRecord` preceded by a 16-byte `StringHeader`.
    let header_ptr = unsafe { pointer.cast::<u8>().sub(HEADER_SIZE).cast::<StringHeader>() };
    // SAFETY: `header_ptr` is aligned and points to the header preceding `pointer`.
    let header = unsafe { &*header_ptr };
    if header.len != ERROR_RECORD_TAG {
        return None;
    }
    let rc = header.ref_count.load(Ordering::Relaxed);
    if rc == 0 || rc > MAX_STRING_REF_COUNT {
        return None;
    }
    Some(header)
}

/// Returns the header of `pointer` for `bn_rt_str_release`, allowing `rc == 0`
/// so double-release reaches the `release-of-zero` trap instead of falling
/// through silently.
#[allow(unsafe_code, clippy::cast_ptr_alignment)]
fn record_header_for_release<'a>(pointer: *const c_char) -> Option<&'a StringHeader> {
    let addr = pointer as usize;
    if pointer.is_null()
        || addr < HEADER_SIZE
        || !addr.is_multiple_of(std::mem::align_of::<StringHeader>())
    {
        return None;
    }
    if !is_registered_error_record(pointer) {
        return None;
    }
    // SAFETY: `pointer` is a registered live `ErrorRecord` preceded by a 16-byte `StringHeader`.
    let header_ptr = unsafe { pointer.cast::<u8>().sub(HEADER_SIZE).cast::<StringHeader>() };
    // SAFETY: `header_ptr` is aligned and points to the header preceding `pointer`.
    let header = unsafe { &*header_ptr };
    if header.len != ERROR_RECORD_TAG {
        return None;
    }
    let rc = header.ref_count.load(Ordering::Relaxed);
    if rc > MAX_STRING_REF_COUNT && rc != IMMORTAL_REF_COUNT {
        return None;
    }
    Some(header)
}

/// Releases the three owned `STRING` fields and frees the [`TaggedErrorRecord`]
/// once its reference count drops from 1 to 0.
#[allow(unsafe_code, clippy::cast_ptr_alignment)]
pub(crate) unsafe fn free_record(pointer: *const c_char) {
    // SAFETY: caller observed the record's reference count transition 1 -> 0.
    let record = unsafe { &*pointer.cast::<ErrorRecord>() };
    let (message, operation, cause) = (record.message, record.operation, record.cause);
    if !message.is_null() {
        bn_rt_str_release(message);
    }
    if !operation.is_null() {
        bn_rt_str_release(operation);
    }
    if !cause.is_null() {
        bn_rt_str_release(cause);
    }
    // SAFETY: `base` was allocated with `libc::malloc(size_of::<TaggedErrorRecord>())`.
    let base = unsafe { pointer.cast::<u8>().sub(HEADER_SIZE) };
    // SAFETY: `base` is the start of the `malloc` block for this record.
    unsafe { libc::free(base.cast::<libc::c_void>().cast_mut()) };
}

#[cfg(test)]
#[path = "string_tests.rs"]
pub(crate) mod reexec;

#[cfg(test)]
#[path = "string_unit_tests.rs"]
mod tests;

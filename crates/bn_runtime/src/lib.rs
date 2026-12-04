//! Runtime-owned memory primitives.

#![allow(
    clippy::panic,
    clippy::expect_used,
    clippy::string_slice,
    clippy::let_underscore_must_use,
    clippy::allow_attributes_without_reason,
    unreachable_pub,
    reason = "DEC-55 tier 3"
)]

mod heap;

pub use heap::{Handle, Heap, allocation_payload};

// Basic Next targets 64-bit hosts only (DEC-80): a `usize` converts to `u64`
// and `i64` without loss, so no code guards that conversion.
const _: [(); 64] = [(); usize::BITS as usize];

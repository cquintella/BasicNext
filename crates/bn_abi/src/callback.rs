// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! C ABI callback types shared by async dispatchers, `bnc`, and `bni`.

use std::ffi::{c_char, c_void};

/// Tag of a [`BnCallbackValue`].
#[repr(C)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BnCallbackValueKind {
    Null = 0,
    Boolean = 1,
    Integer = 2,
    Float = 3,
    String = 4,
    Bytes = 5,
    Handle = 6,
    NotAvailable = 7,
    EndOfFile = 8,
}

/// Borrowed byte slice in a [`BnCallbackPayload`].
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct BnCallbackBytes {
    pub data: *const u8,
    pub length: u32,
}

/// Payload union of a [`BnCallbackValue`].
#[repr(C)]
#[derive(Clone, Copy)]
pub union BnCallbackPayload {
    pub integer: i64,
    pub floating: f64,
    pub boolean: u8,
    pub bytes: BnCallbackBytes,
    pub handle: u64,
}

impl std::fmt::Debug for BnCallbackPayload {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("BnCallbackPayload")
            .finish_non_exhaustive()
    }
}

/// One argument or return value crossing an asynchronous task boundary.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct BnCallbackValue {
    pub kind: BnCallbackValueKind,
    pub flags: u32,
    pub payload: BnCallbackPayload,
}

impl std::fmt::Debug for BnCallbackValue {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("BnCallbackValue")
            .field("kind", &self.kind)
            .field("flags", &self.flags)
            .finish_non_exhaustive()
    }
}

impl BnCallbackValue {
    /// A `Null` callback value.
    #[must_use]
    pub const fn null() -> Self {
        Self {
            kind: BnCallbackValueKind::Null,
            flags: 0,
            payload: BnCallbackPayload { integer: 0 },
        }
    }

    /// Reads the active payload field matching `self.kind` as `(kind, bits, ptr)`
    /// for [`crate::thunk::Value::CallbackResult`].
    #[must_use]
    #[allow(
        unsafe_code,
        reason = "reads only the C union field matching `self.kind`"
    )]
    pub fn unpack_bits(self) -> (BnCallbackValueKind, u64, *mut c_void) {
        let (bits, ptr) = match self.kind {
            BnCallbackValueKind::Boolean => {
                // SAFETY: `self.kind` is `Boolean`, so `payload.boolean` is active.
                let flag = unsafe { self.payload.boolean };
                (u64::from(flag), std::ptr::null_mut())
            }
            BnCallbackValueKind::Integer => {
                // SAFETY: `self.kind` is `Integer`, so `payload.integer` is active.
                let value = unsafe { self.payload.integer };
                (value.cast_unsigned(), std::ptr::null_mut())
            }
            BnCallbackValueKind::Float => {
                // SAFETY: `self.kind` is `Float`, so `payload.floating` is active.
                let value = unsafe { self.payload.floating };
                (value.to_bits(), std::ptr::null_mut())
            }
            BnCallbackValueKind::Handle => {
                // SAFETY: `self.kind` is `Handle`, so `payload.handle` is active.
                let handle = unsafe { self.payload.handle };
                (handle, std::ptr::null_mut())
            }
            BnCallbackValueKind::String => {
                // SAFETY: `self.kind` is `String`, so `payload.bytes` is active.
                let bytes = unsafe { self.payload.bytes };
                (
                    u64::from(bytes.length),
                    bytes.data.cast_mut().cast::<c_void>(),
                )
            }
            BnCallbackValueKind::Null
            | BnCallbackValueKind::Bytes
            | BnCallbackValueKind::NotAvailable
            | BnCallbackValueKind::EndOfFile => (0, std::ptr::null_mut()),
        };
        (self.kind, bits, ptr)
    }
}

/// Failure payload written by a [`BnCallbackFn`]. Each text is null or a BN
/// `STRING` payload of which the receiver owns one reference.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct BnCallbackError {
    pub code: u32,
    pub message: *mut c_char,
    pub message_length: u32,
    /// `Error.Domain` of the `Error` the callback returned; null when it failed
    /// without returning one.
    pub domain: *mut c_char,
    pub operation: *mut c_char,
    pub cause: *mut c_char,
}

impl BnCallbackError {
    /// An empty error slot (`code == 0`).
    #[must_use]
    pub const fn empty() -> Self {
        Self {
            code: 0,
            message: std::ptr::null_mut(),
            message_length: 0,
            domain: std::ptr::null_mut(),
            operation: std::ptr::null_mut(),
            cause: std::ptr::null_mut(),
        }
    }
}

impl BnCallbackError {
    /// The texts, for a receiver that releases or reads them all.
    #[must_use]
    pub const fn texts(&self) -> [*mut c_char; 4] {
        [self.message, self.domain, self.operation, self.cause]
    }
}

/// C entry point of an asynchronous task callback.
pub type BnCallbackFn = extern "C" fn(
    *mut c_void,
    *const BnCallbackValue,
    u32,
    *mut BnCallbackValue,
    *mut BnCallbackError,
) -> u32;

/// Optional destructor for the host-supplied callback `context` pointer.
pub type BnCallbackDropFn = Option<extern "C" fn(*mut c_void)>;

/// Callback descriptor passed to a thunk expecting [`crate::thunk::Word::Callback`].
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct BnCallback {
    pub task: Option<BnCallbackFn>,
    pub context: *mut c_void,
    pub drop_context: BnCallbackDropFn,
    pub arguments: *const BnCallbackValue,
    pub argument_count: u32,
}

#[cfg(target_pointer_width = "64")]
const _: () = {
    use std::mem::{align_of, offset_of, size_of};
    let _: [(); 24] = [(); size_of::<BnCallbackValue>()];
    let _: [(); 8] = [(); align_of::<BnCallbackValue>()];
    let _: [(); 0] = [(); offset_of!(BnCallbackValue, kind)];
    let _: [(); 4] = [(); offset_of!(BnCallbackValue, flags)];
    let _: [(); 8] = [(); offset_of!(BnCallbackValue, payload)];
    let _: [(); 48] = [(); size_of::<BnCallbackError>()];
    let _: [(); 8] = [(); align_of::<BnCallbackError>()];
    let _: [(); 0] = [(); offset_of!(BnCallbackError, code)];
    let _: [(); 8] = [(); offset_of!(BnCallbackError, message)];
    let _: [(); 16] = [(); offset_of!(BnCallbackError, message_length)];
    let _: [(); 24] = [(); offset_of!(BnCallbackError, domain)];
    let _: [(); 32] = [(); offset_of!(BnCallbackError, operation)];
    let _: [(); 40] = [(); offset_of!(BnCallbackError, cause)];
};

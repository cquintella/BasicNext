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
}

/// Failure payload written by a [`BnCallbackFn`].
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct BnCallbackError {
    pub code: u32,
    pub message: *mut c_char,
    pub message_length: u32,
}

impl BnCallbackError {
    /// An empty error slot (`code == 0`).
    #[must_use]
    pub const fn empty() -> Self {
        Self {
            code: 0,
            message: std::ptr::null_mut(),
            message_length: 0,
        }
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
    let _: [(); 24] = [(); size_of::<BnCallbackError>()];
    let _: [(); 8] = [(); align_of::<BnCallbackError>()];
    let _: [(); 0] = [(); offset_of!(BnCallbackError, code)];
    let _: [(); 8] = [(); offset_of!(BnCallbackError, message)];
    let _: [(); 16] = [(); offset_of!(BnCallbackError, message_length)];
};

// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! A thunk is the safe call the interpreter makes for one library symbol.
//! The context is the first argument. The registry is keyed by symbol.
//! Thunks are generated from a binding descriptor; [`glue`] holds the code
//! every generated thunk shares.

use crate::bn_ctx;

pub mod glue;

/// One value in a thunk's parameter list. A `STRUCT` is one pointer.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Word {
    /// `int32_t`.
    Int32,
    /// `int64_t`.
    Int64,
    /// `double`.
    Float64,
    /// A boolean as `int32_t`: 0 is false, 1 is true.
    Boolean,
    /// A borrowed STRING payload.
    String,
    /// A network endpoint (`address: *const c_char`, `port: i32`).
    Endpoint,
    /// A CIDR network (`net: *const c_char`, `prefix: i32`).
    Cidr,
    /// A network address (`*const c_char`).
    Address,
    /// A counted handle.
    Handle,
    /// One pointer to the C struct named here (`Event`, `Apache`).
    Struct(&'static str),
    /// A borrowed vector of the element type named here (`INTEGER`, `FLOAT`,
    /// `BOOLEAN`, `STRING`): pointer, `int32_t` length, `int32_t` element code.
    Vector(&'static str),
    /// A writable region (`POINTER TO T[]`) of the numeric element type named
    /// here: pointer, `int32_t` length, `int32_t` element code. The library
    /// writes into it; what it wrote is the region's content after the call.
    Region(&'static str),
    /// An asynchronous task callback and its packed argument slice.
    Callback,
}

/// A field of a generated C struct, in declaration order.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FieldKind {
    /// A borrowed STRING payload.
    String,
    /// An integer widened to `int64_t`.
    Int64,
}

/// How the symbol returns to the caller. A `…OrError` shape returns an
/// `int32_t` status (0 is success) and writes its value through an
/// out-parameter; `…OrNa` reads a non-zero status as `NA`; `…OrNaOrError`
/// adds a `uint8_t` flag, non-zero for `NA`, written on success.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ResultShape {
    /// `i32` status of a retain or release hook. `0` is success.
    Status,
    /// `VOID`: the call cannot fail.
    Void,
    /// `VOID OR Error`.
    VoidOrError,
    /// An `int32_t` result; the call cannot fail.
    Int32,
    /// An `int64_t` result; the call cannot fail.
    Int64,
    /// A `double` result; the call cannot fail.
    Float64,
    /// A boolean as `int32_t`; the call cannot fail.
    Boolean,
    /// A STRING the caller owns; the call cannot fail.
    String,
    /// An `ADDRESS` STRING the caller owns; the call cannot fail.
    Address,
    /// One handle count the caller owns; the call cannot fail.
    Handle,
    /// `STRING OR Error`. The string is owned by the caller.
    StringOrError,
    /// `ADDRESS OR Error`. The string is owned by the caller.
    AddressOrError,
    /// A handle `OR Error`. The handle is one count owned by the caller.
    HandleOrError,
    /// `INT64 OR Error`.
    Int64OrError,
    /// `FLOAT OR Error`.
    Float64OrError,
    /// `BOOLEAN OR Error`; the out-parameter is `int32_t`.
    BooleanOrError,
    /// `FLOAT OR NA`.
    Float64OrNa,
    /// `INT64 OR NA OR Error`.
    Int64OrNaOrError,
    /// `FLOAT OR NA OR Error`.
    Float64OrNaOrError,
    /// `STRING OR NA OR Error`. The string is owned by the caller.
    StringOrNaOrError,
    /// `BOOLEAN OR NA OR Error`; the out-parameter is `int32_t`.
    BooleanOrNaOrError,
    /// `Error OR NA`: `0` is `NA`, non-zero is an `Error` on the call report.
    ErrorOrNa,
    /// `AWAIT`: returns a [`crate::callback::BnCallbackValue`] or an `Error`.
    CallbackValue,
}

/// A borrowed vector argument: its elements, packed as the element type lays
/// them out, their count, and the element code (`bn_types::numeric_abi`; 0
/// for a `BOOLEAN` or `STRING` element, as `bnc` passes it).
#[derive(Clone, Copy, Debug)]
pub struct VectorArgument {
    /// The first element, or null when the vector is empty.
    pub pointer: *const u8,
    /// The element count.
    pub length: i32,
    /// The element code.
    pub element: i32,
}

/// A borrowed network endpoint argument.
#[derive(Clone, Copy, Debug)]
pub struct EndpointArgument {
    /// Borrowed address STRING.
    pub address: *const std::ffi::c_char,
    /// TCP/UDP port.
    pub port: i32,
}

/// A borrowed CIDR network argument.
#[derive(Clone, Copy, Debug)]
pub struct CidrArgument {
    /// Borrowed network STRING.
    pub net: *const std::ffi::c_char,
    /// Prefix length.
    pub prefix: i32,
}

/// One argument the caller passes, already a C-level value.
#[derive(Clone, Copy, Debug)]
pub enum Argument {
    /// `int32_t`.
    Int32(i32),
    /// `int64_t`.
    Int64(i64),
    /// `double`.
    Float64(f64),
    /// A boolean as `int32_t`.
    Boolean(i32),
    /// Borrowed STRING payload. The thunk does not retain it.
    String(*const std::ffi::c_char),
    /// Network endpoint.
    Endpoint(EndpointArgument),
    /// CIDR network.
    Cidr(CidrArgument),
    /// Network address: borrowed address STRING.
    Address(*const std::ffi::c_char),
    /// Counted handle.
    Handle(u64),
    /// Pointer to the generated C struct for this parameter.
    Struct(*const ()),
    /// Borrowed vector. The thunk does not keep it past the call.
    Vector(VectorArgument),
    /// Writable region. The thunk does not keep it past the call.
    Region(VectorArgument),
    /// Asynchronous task callback descriptor.
    Callback(crate::callback::BnCallback),
}

/// What a successful call returns.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Value {
    /// No value (`VOID`, or a retain/release that succeeded).
    None,
    /// An integer; an `int32_t` result is widened.
    Int64(i64),
    /// A `double`.
    Float64(f64),
    /// A boolean.
    Boolean(bool),
    /// A STRING the caller owns.
    String(*mut std::ffi::c_char),
    /// An `ADDRESS` STRING the caller owns.
    Address(*mut std::ffi::c_char),
    /// One handle count the caller owns.
    Handle(u64),
    /// `NA`.
    NotAvailable,
    /// Result of an `AWAIT` callback.
    CallbackResult {
        kind: crate::callback::BnCallbackValueKind,
        bits: u64,
        ptr: *mut std::ffi::c_void,
    },
}

/// The symbol returned a non-zero status. The report is on that call's context.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Failure {
    /// The status the symbol returned.
    pub status: i32,
}

/// One generated thunk.
#[derive(Clone, Copy, Debug)]
pub struct Entry {
    symbol: &'static str,
    context_first: bool,
    parameters: &'static [Word],
    result: ResultShape,
    declared: &'static str,
    call: fn(&bn_ctx, &[Argument]) -> Result<Value, Failure>,
}

impl Entry {
    /// A thunk whose first argument is the context when `context_first` is set.
    #[must_use]
    pub const fn new(
        symbol: &'static str,
        context_first: bool,
        parameters: &'static [Word],
        result: ResultShape,
        call: fn(&bn_ctx, &[Argument]) -> Result<Value, Failure>,
    ) -> Self {
        Self {
            symbol,
            context_first,
            parameters,
            result,
            declared: "",
            call,
        }
    }

    /// The same thunk, recording the type the module declares for its result:
    /// a number's scalar type (`INT64`, `INTEGER`), so it keeps that type, or a
    /// handle's class (`BNData.DataFrame`), so it is counted by its owner.
    #[must_use]
    pub const fn declaring(self, declared: &'static str) -> Self {
        Self { declared, ..self }
    }

    /// The native symbol this thunk calls.
    #[must_use]
    pub const fn symbol(&self) -> &'static str {
        self.symbol
    }

    /// The context is the first argument of the native call.
    #[must_use]
    pub const fn context_first(&self) -> bool {
        self.context_first
    }

    /// Parameters after the context. A struct is one word.
    #[must_use]
    pub const fn parameters(&self) -> &'static [Word] {
        self.parameters
    }

    /// The result convention.
    #[must_use]
    pub const fn result(&self) -> ResultShape {
        self.result
    }

    /// The type the module declares for the result: a numeric result's scalar
    /// type, or a handle result's class (`BNData.DataFrame` when another
    /// library owns it); empty when the thunk was not given one.
    #[must_use]
    pub const fn declared(&self) -> &'static str {
        self.declared
    }

    /// Calls the symbol. A non-zero status leaves the report on `ctx`.
    ///
    /// # Errors
    ///
    /// Returns the status when the symbol fails or the arguments do not match
    /// this thunk's parameter list.
    pub fn call(&self, ctx: &bn_ctx, args: &[Argument]) -> Result<Value, Failure> {
        (self.call)(ctx, args)
    }
}

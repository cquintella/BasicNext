// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! A thunk is the safe call the interpreter makes for one library symbol.
//! The context is the first argument. The registry is keyed by symbol.

use crate::bn_ctx;

/// One value in a thunk's parameter list. A `STRUCT` is one pointer.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Word {
    /// `int64_t`.
    Int64,
    /// A borrowed STRING payload.
    String,
    /// A counted handle.
    Handle,
    /// One pointer to the C struct named here (`Event`, `Apache`).
    Struct(&'static str),
}

/// A field of a generated C struct, in declaration order.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FieldKind {
    /// A borrowed STRING payload.
    String,
    /// An integer widened to `int64_t`.
    Int64,
}

/// How the symbol returns to the caller.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ResultShape {
    /// `i32` status of a retain or release hook. `0` is success.
    Status,
    /// `VOID OR Error`.
    VoidOrError,
    /// `STRING OR Error`. The string is owned by the caller.
    StringOrError,
    /// A handle `OR Error`. The handle is one count owned by the caller.
    HandleOrError,
}

/// One argument the caller passes, already a C-level value.
#[derive(Clone, Copy, Debug)]
pub enum Argument {
    /// `int64_t`.
    Int64(i64),
    /// Borrowed STRING payload. The thunk does not retain it.
    String(*const std::ffi::c_char),
    /// Counted handle.
    Handle(u64),
    /// Pointer to the generated C struct for this parameter.
    Struct(*const ()),
}

/// What a successful call returns.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Value {
    /// No value (`VOID`, or a retain/release that succeeded).
    None,
    /// A STRING the caller owns.
    String(*mut std::ffi::c_char),
    /// One handle count the caller owns.
    Handle(u64),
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
            call,
        }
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

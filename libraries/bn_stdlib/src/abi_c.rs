// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! The C conformance probe: one export whose body is `abi_c/probe.c`.

#![allow(
    unsafe_code,
    reason = "the thunk calls the C probe linked into this archive"
)]

use bn_abi::BN_NULL_ARGUMENT;
use bn_abi::bn_ctx;
use bn_abi::thunk::{Argument, Entry, Failure, ResultShape, Value, Word};

const BINDING: &str = include_str!("../fixtures/abi_c.binding");

/// The module name a program imports.
#[must_use]
pub fn abi_c_library_name() -> &'static str {
    bn_catalog::text("modules", "module.abi_c")
}

/// The descriptor path a host reports when the probe thunk does not match.
#[must_use]
pub fn abi_c_binding_path() -> &'static str {
    bn_catalog::text("modules", "binding.abi_c")
}

/// The descriptor the probe provider loads.
#[must_use]
pub fn abi_c_binding_text() -> &'static str {
    BINDING
}

unsafe extern "C" {
    fn bn_abi_c_probe_write(ctx: *const bn_ctx) -> i32;
}

fn call_probe(ctx: &bn_ctx, args: &[Argument]) -> Result<Value, Failure> {
    if !args.is_empty() {
        return Err(Failure {
            status: BN_NULL_ARGUMENT,
        });
    }
    // SAFETY: `ctx` is this call's context. The probe only borrows it.
    let status = unsafe { bn_abi_c_probe_write(ctx) };
    if status == 0 {
        Ok(Value::None)
    } else {
        Err(Failure { status })
    }
}

static PROBE_PARAMS: &[Word] = &[];

static PROBE: Entry = Entry::new(
    "bn_abi_c_probe_write",
    true,
    PROBE_PARAMS,
    ResultShape::VoidOrError,
    call_probe,
);

/// The thunk of the C probe, when `symbol` is its export.
#[must_use]
pub fn abi_c_thunk(symbol: &str) -> Option<&'static Entry> {
    (symbol == PROBE.symbol()).then_some(&PROBE)
}

/// The fields of a struct the probe descriptor names: none.
#[must_use]
pub fn abi_c_struct_layout(_name: &str) -> Option<&'static [bn_abi::thunk::FieldKind]> {
    None
}

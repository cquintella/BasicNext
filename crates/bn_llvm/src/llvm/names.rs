// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Names of emitted registers, symbols and labels. A leaf: it depends on
//! nothing else of the backend.

use std::fmt::Write as _;

use bn_ir::{SymbolId, ValueId};

use crate::ir::LlvmOperand;

/// `%v<id>`: the register that holds a BN IR value.
pub(crate) fn value_reg(value: ValueId) -> LlvmOperand {
    LlvmOperand::reg(format!("v{}", value.0))
}

/// The register of the flag that says the binding `symbol`, which a
/// `RELEASE` ends, is live.
pub(crate) fn live_flag_name(symbol: SymbolId) -> String {
    format!("slive.sym{}", symbol.0)
}

/// The flag of [`live_flag_name`] as an operand.
pub(crate) fn live_flag(symbol: SymbolId) -> crate::ir::LlvmOperand {
    LlvmOperand::reg(live_flag_name(symbol))
}

/// LLVM symbol for a BN function name. `Start` is no exception: `main` runs it
/// on the stack of the program (`functions::emit_main`).
pub(crate) fn llvm_function_symbol(name: &str) -> String {
    let mut symbol = String::from("bn_");
    for byte in name.bytes() {
        if byte.is_ascii_alphanumeric() || byte == b'_' {
            symbol.push(byte as char);
        } else {
            let _ = write!(symbol, "_{byte:02x}");
        }
    }
    symbol
}

/// A fresh tag `<prefix><n>` for labels and registers of one emitted walk.
pub(crate) fn fresh(state: &mut crate::EmissionState, prefix: &str) -> String {
    let n = state.continuation_count;
    state.continuation_count += 1;
    format!("{prefix}{n}")
}

pub(crate) fn string_global(function_name: &str, value: u32) -> String {
    if function_name == bn_ir::names::ENTRY {
        format!("@.bn_str{value}")
    } else {
        format!("@.bn_str_{}_{value}", llvm_function_symbol(function_name))
    }
}

/// The constant that holds the elements of the vector literal `value`.
pub(crate) fn literal_global(function_name: &str, value: u32) -> String {
    format!(
        ".bn_literal_{}_{value}",
        llvm_function_symbol(function_name)
    )
}

/// Replaces any non-identifier character with `_` for emitted LLVM symbols.
pub(crate) fn sanitize_symbol(name: &str) -> String {
    name.chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || ch == '_' {
                ch
            } else {
                '_'
            }
        })
        .collect()
}

pub(crate) fn take_continuation(
    block_id: bn_ir::BlockId,
    state: &mut crate::EmissionState,
) -> String {
    let name = format!("b{}.cont{}", block_id.0, state.continuation_count);
    state.continuation_count += 1;
    name
}

pub(crate) fn static_global_name(class: &str, field: &str) -> String {
    format!(
        "@bn_st_{}_{}",
        sanitize_symbol(class),
        sanitize_symbol(field)
    )
}

pub(crate) fn class_init_flag(class: &str) -> String {
    format!("@bn_init_{}", sanitize_symbol(class))
}

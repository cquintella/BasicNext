// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

// Native `Load` of a local binding: use-after-release checks, conversions
// between the slot's stored representation and the loaded type, and constant
// propagation from the binding's known value.
#![allow(clippy::wildcard_imports)]
use super::*;
use crate::ir::{BinaryOp, CastOp, InstSink as _, LlvmInst as I, LlvmOperand as O, LlvmType as T};

/// Emits `%v<destination> = load` of `symbol` as `ty`; `checked` traps a
/// use of a binding a `RELEASE` ended (a `Take` reads it unchecked).
#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
pub(crate) fn lower_load(
    text: &mut crate::ir::LlvmModule,
    module: &Module,
    block_id: BlockId,
    function: &Function,
    analysis: &LoweringAnalysis<'_>,
    symbols: &HashMap<SymbolId, usize>,
    block_state: &mut BlockState,
    destination: ValueId,
    symbol: SymbolId,
    ty: &Type,
    checked: bool,
    state: &mut EmissionState,
) {
    let destination = &destination;
    let symbol = &symbol;
    let dest_ty = analysis
        .values
        .get(destination)
        .expect("validated loaded type");
    let slot_ty = analysis.symbols.get(symbol).unwrap_or(dest_ty);
    let dest_llvm = llvm_type(dest_ty).expect("validated load LLVM type");
    let slot_llvm = llvm_type(slot_ty).expect("validated slot LLVM type");
    let dest = destination.0;
    let slot = O::reg(format!("s{}", symbols[symbol]));
    let r = |name: &str| O::reg(format!("{name}{dest}"));
    if checked && analysis.released_symbols.contains(symbol) {
        // A second RELEASE is diagnosed by its `EndBinding`; a load is a use.
        let (id, detail) = (bn_diag::DiagId::USE_AFTER_RELEASE, "binding was released");
        text.assign(
            format!("loadlive{dest}"),
            I::load(T::I1, live_flag(*symbol)),
        );
        let released = I::binary(BinaryOp::Xor, T::I1, r("loadlive"), O::bool(true));
        text.assign(format!("loadreleased{dest}"), released);
        let live = take_continuation(block_id, state);
        emit_trap(
            text,
            block_id,
            state,
            &O::reg(format!("loadreleased{dest}")),
            live,
            id,
            vec![("detail", Fact::Text(detail.into()))],
        );
    }
    if function.weak_symbols.contains(symbol) {
        // A weak binding stores the core id; it reads the object while it
        // lives, else NULL.
        block_state.constants.remove(destination);
        text.assign(format!("weakslot{dest}"), I::load(T::Ptr, slot));
        crate::weak_ref::weak_read(
            text,
            &format!("v{dest}"),
            &O::reg(format!("weakslot{dest}")),
        );
        return;
    }
    let own = format!("v{dest}");
    if slot_llvm == crate::layout::optional_float_ty() && matches!(dest_llvm, T::Float | T::Double)
    {
        let optional = T::struct_of([T::I1, T::Double]);
        text.assign(format!("optload{dest}"), I::load(optional.clone(), slot));
        let value = I::extract(optional, r("optload"), 1);
        if dest_llvm == T::Float {
            text.assign(format!("optdbl{dest}"), value);
            text.assign(
                own,
                I::cast(CastOp::FPTrunc, T::Double, r("optdbl"), T::Float),
            );
        } else {
            text.assign(own, value);
        }
    } else if narrows(slot_ty, dest_ty) {
        emit_narrowed_load(
            text,
            module,
            *destination,
            symbols[symbol],
            Some(slot_ty),
            dest_ty,
        );
    } else if slot_llvm != dest_llvm && slot_llvm.is_integer() && dest_llvm.is_integer() {
        let width = |llvm: &crate::ir::LlvmType| llvm.integer_bits().unwrap_or(64);
        let (from, to) = (slot_llvm.clone(), dest_llvm.clone());
        text.assign(format!("slotload{dest}"), I::load(from.clone(), slot));
        let op = if width(&slot_llvm) >= width(&dest_llvm) {
            CastOp::Trunc
        } else if is_unsigned(slot_ty) {
            CastOp::ZExt
        } else {
            CastOp::SExt
        };
        text.assign(own, I::cast(op, from, r("slotload"), to));
    } else {
        text.assign(own, I::load(dest_llvm, slot));
    }
    if let Some(value) = block_state.bindings.get(symbol).cloned() {
        block_state
            .constants
            .insert(*destination, typed_constant(value, ty));
    } else {
        block_state.constants.remove(destination);
    }
}

// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! `LET v AS T[N]` without a value: the default is built in the storage of `v`,
//! so the frame holds the elements once.

use super::{
    EmissionState, HashMap, Instruction, LoweringAnalysis, Module, SymbolId, Type, ValueId,
    arc_ops, layout::struct_owner, vectors,
};
use crate::ir::{LlvmModule, LlvmOperand as O, LlvmType as T};

/// The defaults of `block` the next instruction stores in a binding of the same
/// type, by the slot of that binding.
pub(crate) fn of(
    module: &Module,
    block: &bn_ir::BasicBlock,
    symbols: &HashMap<SymbolId, usize>,
    analysis: &LoweringAnalysis<'_>,
) -> HashMap<ValueId, usize> {
    let pairs = block.instructions.windows(2).filter_map(|pair| {
        let [
            Instruction::Default {
                destination,
                ty,
                dimensions,
                dynamic_dimensions,
                ..
            },
            Instruction::Store { symbol, value, .. },
        ] = pair
        else {
            return None;
        };
        let Type::Vector { element, .. } = ty else {
            return None;
        };
        (value == destination
            && !dimensions.is_empty()
            && dynamic_dimensions.is_empty()
            && analysis.symbols.get(symbol).is_some_and(|slot| slot == ty)
            && struct_owner(module, element).is_none())
        .then(|| Some((*destination, *symbols.get(symbol)?)))
        .flatten()
    });
    pairs.collect()
}

/// The storage where the default `destination` of type `ty` is built, a `block`:
/// that of its binding, whose previous elements are first kept for their release
/// when they hold references, or one of its own.
pub(crate) fn storage(
    text: &mut LlvmModule,
    module: &Module,
    destination: ValueId,
    ty: &Type,
    block: &T,
    state: &EmissionState,
) -> O {
    let Some(slot) = state.direct_defaults.get(&destination) else {
        let name = format!("vecdefault{}", destination.0);
        text.entry_alloca(&name, block.clone());
        return O::reg(name);
    };
    let storage = O::reg(format!("vstore{slot}"));
    if arc_ops::holds_references(module, ty) {
        let (kept, binding) = (O::reg(format!("vprev{slot}")), O::reg(format!("s{slot}")));
        vectors::emit_vector_keep_previous(text, module, (&storage, &kept, &binding), ty);
    }
    storage
}

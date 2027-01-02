// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! The copy and the end of a `STRUCT` field whose vector is one linked block:
//! one of two or more dimensions (`nested_vectors`), or of `STRUCT` elements
//! (`struct_elements`). A copy links a block of its own. The IR counts the
//! references the elements hold.

use bn_ir::{FieldSlot, Module};
use bn_types::Type;

use super::reg;
use crate::ir::{
    ICmpCond, InstSink as _, LlvmFunction, LlvmInst as I, LlvmModule, LlvmOperand as O,
    LlvmType as T,
};
use crate::layout::vector_ty;
use crate::sanitize_symbol;
use crate::vectors;

/// The function that copies (`copy`) or ends the vector in `slot` of `owner`.
pub(super) fn witness_name(owner: &str, slot: FieldSlot, copy: bool) -> String {
    let action = if copy { "copy" } else { "destroy" };
    let owner = sanitize_symbol(owner);
    format!("__bn_{action}_matrix_storage_{owner}_{}", slot.value())
}

/// Defines `name(field)` or, for a copy, `name(field, source)`: both point at
/// the fat pointer of a vector of type `ty`.
pub(super) fn emit(text: &mut LlvmModule, module: &Module, name: String, ty: &Type, copy: bool) {
    let mut params = vec![(T::Ptr, "field".to_owned())];
    if copy {
        params.push((T::Ptr, "source".to_owned()));
    }
    let mut function = LlvmFunction::new_definition(name, T::Void, params);
    function.set_linkage("private");
    text.begin_function(function);
    let mut state = crate::EmissionState::empty();

    let from = if copy { "source" } else { "field" };
    text.assign("held", I::load(vector_ty(), reg(from)));
    let buffer = crate::layout::VECTOR_BUFFER_FIELD_INDEX;
    text.assign("held_buffer", I::extract(vector_ty(), reg("held"), buffer));
    text.assign(
        "empty",
        I::icmp(ICmpCond::Eq, T::Ptr, reg("held_buffer"), O::null()),
    );
    text.emit(I::CondBr {
        cond: reg("empty"),
        true_dest: "done".into(),
        false_dest: "live".into(),
    });

    text.label("live");
    if copy {
        // The field still holds the bytes of the source: nothing of it ends.
        let (field, held) = (reg("field"), reg("held"));
        crate::members::emit_vector_field_store(text, module, field, held, ty, true, &mut state);
    } else {
        vectors::free_vector(text, module, ty, "held", reg("held_buffer"));
        text.emit(I::store(vector_ty(), O::zero_initializer(), reg("field")));
    }
    text.emit(I::Br {
        dest: "done".into(),
    });

    text.label("done");
    text.emit(I::Ret { val: None });
    text.end_function();
}

// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! The copy and the end of a `STRUCT` field that is a fixed vector of two or
//! more dimensions. Its buffer is one block with the rows, the elements and the
//! dimensions (`nested_vectors`), so a copy links rows of its own and the
//! elements are walked as one sequence.

use bn_ir::FieldSlot;
use bn_types::Type;

use super::reg;
use crate::ir::{
    ICmpCond, InstSink as _, LlvmFunction, LlvmInst as I, LlvmModule, LlvmOperand as O,
    LlvmType as T,
};
use crate::layout::vector_ty;
use crate::sanitize_symbol;
use crate::vectors;

/// The field of [`vectors::Nest::storage`] that holds the elements.
const ELEMENTS_FIELD: i64 = 1;

/// The function that copies (`copy`) or ends the matrix in `slot` of `owner`;
/// `elements`: with the references of its elements, or its storage only.
pub(super) fn witness_name(owner: &str, slot: FieldSlot, copy: bool, elements: bool) -> String {
    let action = if copy { "copy" } else { "destroy" };
    let part = if elements { "matrix" } else { "matrix_storage" };
    let owner = sanitize_symbol(owner);
    format!("__bn_{action}_{part}_{owner}_{}", slot.value())
}

/// Defines `name(field)` or, for a copy, `name(field, source)`: both point at
/// the fat pointer of a matrix of type `ty`. `references` names the function
/// that retains or releases every element, when the elements hold references.
pub(super) fn emit(
    text: &mut LlvmModule,
    name: String,
    ty: &Type,
    copy: bool,
    references: Option<String>,
) {
    let storage = vectors::nest(ty)
        .expect("a field of two or more dimensions")
        .storage();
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
    text.assign("held_buffer", buffer_of("held"));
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
        vectors::emit_vector_field_store(text, reg("field"), reg("held"), ty, true, &mut state);
        text.assign("copied", I::load(vector_ty(), reg("field")));
        text.assign("buffer", buffer_of("copied"));
        emit_references(text, &storage, "buffer", references);
    } else {
        emit_references(text, &storage, "held_buffer", references);
        text.emit(I::call(T::Void, "free", vec![(T::Ptr, reg("held_buffer"))]));
        text.emit(I::store(vector_ty(), O::zero_initializer(), reg("field")));
    }
    text.emit(I::Br {
        dest: "done".into(),
    });

    text.label("done");
    text.emit(I::Ret { val: None });
    text.end_function();
}

fn buffer_of(fat: &str) -> I {
    I::extract(
        vector_ty(),
        reg(fat),
        crate::layout::VECTOR_BUFFER_FIELD_INDEX,
    )
}

fn emit_references(text: &mut LlvmModule, storage: &T, buffer: &str, references: Option<String>) {
    let Some(walk) = references else {
        return;
    };
    let field = vec![(T::I32, O::int(0)), (T::I32, O::int(ELEMENTS_FIELD))];
    text.assign("elements", I::gep(storage.clone(), reg(buffer), field));
    text.emit(I::call(T::Void, &walk, vec![(T::Ptr, reg("elements"))]));
}

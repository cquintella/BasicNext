// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Ownership of the `{ i1 error, ptr, ... }` status aggregates: the error
//! record when the error bit is set, the class object otherwise.

use super::*;

/// Retains or releases the `TaggedErrorRecord` carried in field 1 of a bare
/// `Error` or any non-reference `T OR Error` status aggregate (`{ i1, ptr, i64 }`,
/// `{ i1, ptr }`, or `{ i1, ptr, i32 }`) whenever field 0 (the error bit) is set.
/// When the bit is clear and the value side is a class (an imported
/// module's class takes this layout: `B.Box OR Error`), field 1 is that
/// object, and `op` applies to it.
pub(super) fn emit_status_error_record(
    text: &mut crate::ir::LlvmModule,
    module: &Module,
    op: Ownership,
    ty: &Type,
    operand: &crate::ir::LlvmOperand,
    state: &mut EmissionState,
) {
    let Some(layout) = llvm_type(ty) else {
        return;
    };
    if !crate::layout::is_one_of(
        &layout,
        &[
            crate::layout::handle_result_ty(),
            crate::layout::status_pointer_ty(),
            crate::layout::status_endpoint_ty(),
        ],
    ) {
        return;
    }
    let tag = fresh(state, "errown");
    text.assign(
        format!("{tag}_err"),
        LlvmInst::extract(layout.clone(), operand.clone(), 0),
    );
    text.assign(
        format!("{tag}_ptr"),
        LlvmInst::extract(layout, operand.clone(), 1),
    );
    let object = match ty {
        Type::Alternative(members) => members
            .iter()
            .find(|member| is_object_type(module, member))
            .cloned(),
        _ => None,
    };
    let value_dest = if object.is_some() {
        format!("{tag}_value")
    } else {
        format!("{tag}_done")
    };
    text.emit(LlvmInst::CondBr {
        cond: LlvmOperand::reg(format!("{tag}_err")),
        true_dest: format!("{tag}_walk"),
        false_dest: value_dest.clone(),
    });
    state.control_flow.label(text, format!("{tag}_walk"));
    emit_string_buffer(text, op, &LlvmOperand::reg(format!("{tag}_ptr")));
    text.emit(LlvmInst::Br {
        dest: format!("{tag}_done"),
    });
    if let Some(object) = object {
        state.control_flow.label(text, value_dest);
        let pointer = LlvmOperand::reg(format!("{tag}_ptr"));
        let skipped = skip_if_null(text, &pointer, state);
        emit_ownership(text, module, op, &object, &pointer, state);
        join(text, skipped, state);
        text.emit(LlvmInst::Br {
            dest: format!("{tag}_done"),
        });
    }
    state.control_flow.label(text, format!("{tag}_done"));
}

// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! One loop over `0..count` in the emitted code, so a walk over a fixed
//! vector's elements does not grow with the vector's length. The index is a
//! stack slot (promoted to a register by `mem2reg`), so the body may open
//! blocks of its own.

use crate::ir::{BinaryOp, ICmpCond, InstSink as _, LlvmInst, LlvmModule, LlvmOperand, LlvmType};

use super::EmissionState;

/// Emits `for index in 0..count { body(index) }`; `tag` names its labels and
/// registers and must be fresh. `body` gets the module, the state and the
/// index register (an `i64`).
pub(crate) fn emit_counted_loop(
    text: &mut LlvmModule,
    state: &mut EmissionState,
    tag: &str,
    count: usize,
    body: impl FnMut(&mut LlvmModule, &mut EmissionState, &LlvmOperand),
) {
    let count = i64::try_from(count).expect("vector length fits i64");
    emit_loop_to(text, state, tag, &LlvmOperand::int(count), body);
}

/// As [`emit_counted_loop`], for a count known only at run time: `count` is
/// an `i64` operand, compared before every step.
pub(crate) fn emit_loop_to(
    text: &mut LlvmModule,
    state: &mut EmissionState,
    tag: &str,
    count: &LlvmOperand,
    mut body: impl FnMut(&mut LlvmModule, &mut EmissionState, &LlvmOperand),
) {
    let slot = format!("{tag}_index");
    let (head, step, end) = (
        format!("{tag}_head"),
        format!("{tag}_step"),
        format!("{tag}_end"),
    );
    text.entry_alloca(&slot, LlvmType::I64);
    text.emit(LlvmInst::store(
        LlvmType::I64,
        LlvmOperand::int(0),
        LlvmOperand::reg(&slot),
    ));
    text.emit(LlvmInst::Br { dest: head.clone() });
    state.control_flow.label(text, head.clone());
    let at = format!("{tag}_at");
    text.assign(&at, LlvmInst::load(LlvmType::I64, LlvmOperand::reg(&slot)));
    text.assign(
        format!("{tag}_more"),
        LlvmInst::icmp(
            ICmpCond::Ult,
            LlvmType::I64,
            LlvmOperand::reg(&at),
            count.clone(),
        ),
    );
    text.emit(LlvmInst::CondBr {
        cond: LlvmOperand::reg(format!("{tag}_more")),
        true_dest: step.clone(),
        false_dest: end.clone(),
    });
    state.control_flow.label(text, step);
    body(text, state, &LlvmOperand::reg(&at));
    text.assign(
        format!("{tag}_next"),
        LlvmInst::Binary {
            op: BinaryOp::Add,
            ty: LlvmType::I64,
            lhs: LlvmOperand::reg(&at),
            rhs: LlvmOperand::int(1),
        },
    );
    text.emit(LlvmInst::store(
        LlvmType::I64,
        LlvmOperand::reg(format!("{tag}_next")),
        LlvmOperand::reg(&slot),
    ));
    text.emit(LlvmInst::Br { dest: head });
    state.control_flow.label(text, end);
}

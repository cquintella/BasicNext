// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! The check of an `i32` status a runtime call returns: success goes on,
//! anything else stops with the failure the runtime recorded.

#![allow(clippy::wildcard_imports)]
use super::*;
use crate::ir::{ICmpCond, InstSink, LlvmInst, LlvmOperand, LlvmType};

/// A `bn_rt` call whose status 0 is success; otherwise the failure it
/// recorded is printed with this site's texts for `failures`, and the
/// program leaves through `trap_bn_rt`.
pub(crate) fn emit_checked_i32_eq_zero(
    text: &mut crate::ir::LlvmModule,
    block_id: BlockId,
    destination: ValueId,
    call: LlvmInst,
    failures: &[bn_diag::DiagId],
    state: &mut EmissionState,
) {
    let status = format!("bnrtrc{}", destination.0);
    emit_checked_i32(
        text,
        block_id,
        destination,
        call,
        &status,
        ICmpCond::Ne,
        failures,
        state,
    );
}

/// Writes `%<status> = call` and traps through `failures` when
/// `status <fail_when> 0` holds (`ne`: nonzero status; `slt`: negative count).
#[allow(clippy::too_many_arguments)]
pub(crate) fn emit_checked_i32(
    text: &mut crate::ir::LlvmModule,
    block_id: BlockId,
    destination: ValueId,
    call: LlvmInst,
    status: &str,
    fail_when: ICmpCond,
    failures: &[bn_diag::DiagId],
    state: &mut EmissionState,
) {
    let dest = destination.0;
    text.assign(status, call);
    text.assign(
        format!("bnrtfail{dest}"),
        LlvmInst::icmp(
            fail_when,
            LlvmType::I32,
            LlvmOperand::reg(status),
            LlvmOperand::int(0),
        ),
    );
    let ok = take_continuation(block_id, state);
    emit_failure_trap(
        text,
        block_id,
        state,
        &LlvmOperand::reg(format!("bnrtfail{dest}")),
        ok,
        failures,
    );
}

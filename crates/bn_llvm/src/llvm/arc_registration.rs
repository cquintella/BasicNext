// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Native ARC allocation registration.

use super::{EmissionState, ValueId, arc_runtime};
use crate::ir::{
    InstSink, LlvmInst, LlvmOperand,
    LlvmType::{self, I64},
};

/// Registers the allocation at `base` (an object of the class named by the
/// constant `class`, or a region for `None`) in the ARC core and stores the
/// id in its header.
pub(crate) fn register(
    text: &mut crate::ir::LlvmModule,
    destination: ValueId,
    class: Option<&str>,
    base: &LlvmOperand,
    state: &EmissionState,
) {
    let tag = format!("arcid{}", destination.0);
    let (line, column) = super::site(state);
    text.assign(
        &tag,
        crate::runtime_abi::ARC_REGISTER.call([
            class.map_or_else(LlvmOperand::null, LlvmOperand::global),
            base.clone(),
            LlvmOperand::int(line),
            LlvmOperand::int(column),
        ]),
    );
    text.assign(
        format!("{tag}_ptr"),
        LlvmInst::GetElementPtr {
            inbounds: false,
            elem_ty: LlvmType::I8,
            ptr: base.clone(),
            indices: vec![(I64, LlvmOperand::int(arc_runtime::ID_OFFSET))],
        },
    );
    text.emit(LlvmInst::store(
        I64,
        LlvmOperand::reg(&tag),
        LlvmOperand::reg(format!("{tag}_ptr")),
    ));
}

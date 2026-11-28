// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! The read of a weak reference. A leaf: it depends only on the IR.

use crate::ir::{
    CastOp, InstSink as _, LlvmInst, LlvmModule, LlvmOperand,
    LlvmType::{I64, Ptr},
};

/// The emitted function that turns a weak id into the object or null.
pub(crate) const WEAK_READ: &str = "bn_arc_weak_read";

/// The object a weak binding or field reads from what it stores: the
/// object while it lives, else null.
pub(crate) fn weak_read(text: &mut LlvmModule, dest: &str, stored: &LlvmOperand) {
    text.assign(
        format!("{dest}_weakid"),
        LlvmInst::cast(CastOp::PtrToInt, Ptr, stored.clone(), I64),
    );
    text.assign(
        dest,
        LlvmInst::call(
            Ptr,
            WEAK_READ,
            vec![(I64, LlvmOperand::reg(format!("{dest}_weakid")))],
        ),
    );
}

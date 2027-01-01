// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! The releases of an object's fields, which wait in the queue of `bn_rt`
//! (`release_queue_abi`) instead of running inside each other.
//!
//! In a field release (`FunctionKind::ReleaseFields`) each reference, found as
//! in any other release, is handed to the queue with the step that gives it
//! up. A `STRING` is released at once: nobody observes its end.

use bn_ir::{FunctionKind, Instruction, Module, Type};

use crate::EmissionState;
use crate::ir::{
    CastOp, Declaration, InstSink as _, LlvmFunction, LlvmInst as I, LlvmModule, LlvmOperand as O,
    LlvmType as T,
};
use crate::runtime_abi::{
    ARC_RELEASE, EXEC_RESULT_CLOSE, EXIT, FILE_RELEASE, NET_ADDRESSES_FREE, NET_UDP_PACKET_RELEASE,
    RELEASE_DEFER, TRAP_REPORT_FAILURE,
};

/// What gives one deferred reference up.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Step {
    /// An object or a region, by its header.
    Object,
    /// An object of a native library, by its core id.
    Library,
    File,
    UdpPacket,
    ExecResult,
    Addresses,
}

const STEPS: [Step; 6] = [
    Step::Object,
    Step::Library,
    Step::File,
    Step::UdpPacket,
    Step::ExecResult,
    Step::Addresses,
];

impl Step {
    const fn symbol(self) -> &'static str {
        match self {
            Self::Object => "bn_release_step_object",
            Self::Library => "bn_release_step_library",
            Self::File => "bn_release_step_file",
            Self::UdpPacket => "bn_release_step_udp_packet",
            Self::ExecResult => "bn_release_step_exec_result",
            Self::Addresses => "bn_release_step_addresses",
        }
    }

    /// The runtime function that releases the handle a step of this kind
    /// holds, and its call; an object and a library object have a body of
    /// their own (`arc_runtime`).
    fn handle_release(self) -> Option<(&'static dyn Declaration, I)> {
        let handle = [O::reg("handle")];
        Some(match self {
            Self::Object | Self::Library => return None,
            Self::File => (&FILE_RELEASE, FILE_RELEASE.call(handle)),
            Self::UdpPacket => (&NET_UDP_PACKET_RELEASE, NET_UDP_PACKET_RELEASE.call(handle)),
            Self::ExecResult => (&EXEC_RESULT_CLOSE, EXEC_RESULT_CLOSE.call(handle)),
            Self::Addresses => (
                &NET_ADDRESSES_FREE,
                NET_ADDRESSES_FREE.call([O::reg("payload")]),
            ),
        })
    }
}

/// Defers `step` of `payload`, a pointer.
pub(crate) fn defer(text: &mut LlvmModule, step: Step, payload: &O, state: &EmissionState) {
    let (line, column) = crate::arc_ops::site(state);
    crate::ir::write_declarations(text, &[&RELEASE_DEFER]);
    text.emit(RELEASE_DEFER.call([
        O::global(step.symbol()),
        payload.clone(),
        O::int(line),
        O::int(column),
    ]));
}

/// Defers `step` of `handle`, an integer.
pub(crate) fn defer_handle(text: &mut LlvmModule, step: Step, handle: &O, state: &EmissionState) {
    let payload = format!("deferred{}", text.fresh_tag());
    text.assign(
        &payload,
        I::cast(CastOp::IntToPtr, T::I64, handle.clone(), T::Ptr),
    );
    defer(text, step, &O::reg(payload), state);
}

/// Whether the field release of `class` may defer something: it releases more
/// than texts, or runs the field release of a base class that does.
pub(crate) fn defers(module: &Module, class: &str) -> bool {
    (module.class_model.ancestors(class).into_iter())
        .filter_map(|class| module.function_of_kind(FunctionKind::ReleaseFields, class))
        .flat_map(|function| &function.blocks)
        .flat_map(|block| &block.instructions)
        .any(|instruction| {
            matches!(instruction, Instruction::TakeMember { ty, .. } if *ty != Type::String)
        })
}

/// Defines the steps the module's field releases name.
pub(crate) fn define_steps(text: &mut LlvmModule, module: &Module) {
    let referenced = text.referenced_globals();
    for step in STEPS {
        let symbol = step.symbol();
        if !referenced.contains(symbol) {
            continue;
        }
        let function = if let Some((release, call)) = step.handle_release() {
            crate::ir::write_declarations(text, &[release]);
            handle_step(symbol, call)
        } else {
            crate::ir::write_declarations(text, &[&ARC_RELEASE, &TRAP_REPORT_FAILURE, &EXIT]);
            if step == Step::Object {
                crate::arc_runtime::object_step(symbol, crate::frame_guard::has_destructors(module))
            } else {
                crate::arc_runtime::library_step(symbol)
            }
        };
        text.blank();
        text.function(function);
    }
}

fn handle_step(symbol: &str, release: I) -> LlvmFunction {
    let mut function = step_header(symbol);
    let entry = function.add_block("entry");
    entry.push_assign("handle", payload_handle());
    entry.push(release);
    entry.terminate(I::Ret { val: None });
    function
}

/// `%payload` as the integer it was made from.
pub(crate) fn payload_handle() -> I {
    I::cast(CastOp::PtrToInt, T::Ptr, O::reg("payload"), T::I64)
}

/// The signature every step has (`release_queue_abi::Step`).
pub(crate) fn step_header(symbol: &str) -> LlvmFunction {
    let mut function = LlvmFunction::new_definition(
        symbol,
        T::Void,
        vec![
            (T::Ptr, "payload".into()),
            (T::I32, "line".into()),
            (T::I32, "column".into()),
        ],
    );
    function.set_linkage("private");
    function
}

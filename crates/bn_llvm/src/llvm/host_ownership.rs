// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! One strong reference on a HOST value the runtime counts: an Exec result and
//! the values of `HOST.Net`. The handle of an `OR Error` result is counted only
//! when the result is not an error.

use super::{Ownership, emit_string_buffer};
use crate::deferred_release::{self, Step};
use crate::ir::{
    CastOp, InstSink, LlvmInst, LlvmOperand,
    LlvmType::{self, I32, I64, Ptr},
};
use crate::{EmissionState, Type, fresh, is_net_addresses_type, llvm_type};

/// A HOST value the runtime counts per binding, as it counts `FS.File`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum HostHandle {
    /// `HOST.Exec.Result`: an `i64` id.
    ExecResult,
    /// `HOST.Net.Addresses`: an id that travels as a pointer.
    Addresses,
    /// `HOST.Net.Address`, `CIDR`, `PingReply` and `Endpoint`: a counted text
    /// beside a number.
    NetText,
    /// `HOST.Net.UDPPacket`: an `i64` id beside the error record.
    UdpPacket,
}

pub(super) fn host_handle(ty: &Type) -> Option<HostHandle> {
    match ty {
        Type::Named(name) if name == bn_ir::names::exec_result() => Some(HostHandle::ExecResult),
        _ if is_net_addresses_type(ty) => Some(HostHandle::Addresses),
        Type::Named(name) if is_net_text(name) => Some(HostHandle::NetText),
        Type::Named(name) if name == bn_catalog::text("modules", "type.host_net_udp_packet") => {
            Some(HostHandle::UdpPacket)
        }
        Type::Alternative(members) => members.iter().find_map(host_handle),
        _ => None,
    }
}

/// The `HOST.Net` values whose storage is one counted text.
fn is_net_text(name: &str) -> bool {
    [
        "type.host_net_address",
        "type.host_net_endpoint",
        "type.host_net_ping_reply",
    ]
    .iter()
    .any(|key| bn_catalog::text("modules", key) == name)
        || bn_catalog::text("net", "type.cidr") == name
}

/// One strong reference on the text of a `HOST.Net` value, or on the error
/// record of an `OR Error` result: both are string buffers in the same field.
/// An `Endpoint` alone is `{ ptr, i32 }`; every other form has a flag first.
fn emit_net_text_count(
    text: &mut crate::ir::LlvmModule,
    op: Ownership,
    layout: LlvmType,
    operand: &crate::ir::LlvmOperand,
    state: &mut EmissionState,
) {
    let field = usize::from(layout != crate::layout::vector_ty());
    let tag = fresh(state, "nettext");
    text.assign(
        format!("{tag}_ptr"),
        LlvmInst::extract(layout, operand.clone(), field),
    );
    emit_string_buffer(text, op, &LlvmOperand::reg(format!("{tag}_ptr")));
}

/// One strong reference on a counted HOST value. In an `OR Error` result the
/// tag (field 0) is checked first: an error holds no handle, only its code.
/// A bare value is the handle itself (an `i64` behind a pointer).
pub(super) fn emit_host_handle_count(
    text: &mut crate::ir::LlvmModule,
    op: Ownership,
    handle: HostHandle,
    ty: &Type,
    operand: &crate::ir::LlvmOperand,
    state: &mut EmissionState,
) {
    let Some(layout) = llvm_type(ty) else {
        return;
    };
    // Bare-pointer `OR NULL` alternatives (such as `HOST.Exec.Result OR NULL`)
    // are not status aggregates; `HOST.Net` `OR NULL` uses status layouts.
    if layout == Ptr && matches!(ty, Type::Alternative(_)) {
        return;
    }
    if handle == HostHandle::NetText {
        emit_net_text_count(text, op, layout, operand, state);
        return;
    }
    let (symbol, returns) = match (handle, op) {
        (HostHandle::NetText, _) => return,
        (HostHandle::UdpPacket, Ownership::Retain) => ("bn_rt_net_udp_packet_retain", I32),
        (HostHandle::UdpPacket, Ownership::Release) => ("bn_rt_net_udp_packet_release", I32),
        (HostHandle::ExecResult, Ownership::Retain) => ("bn_rt_exec_result_retain", I32),
        (HostHandle::ExecResult, Ownership::Release) => ("bn_rt_exec_result_close", I32),
        (HostHandle::Addresses, Ownership::Retain) => ("bn_rt_net_addresses_retain", I32),
        (HostHandle::Addresses, Ownership::Release) => ("bn_rt_net_addresses_free", LlvmType::Void),
    };
    let tag = fresh(state, "hostown");
    let alternative = matches!(layout, LlvmType::Struct(_));
    if alternative {
        text.assign(
            format!("{tag}_err"),
            LlvmInst::extract(layout.clone(), operand.clone(), 0),
        );
        text.assign(
            format!("{tag}_errptr"),
            LlvmInst::extract(layout.clone(), operand.clone(), 1),
        );
        text.emit(LlvmInst::CondBr {
            cond: LlvmOperand::reg(format!("{tag}_err")),
            true_dest: format!("{tag}_errrec"),
            false_dest: format!("{tag}_walk"),
        });
        state.control_flow.label(text, format!("{tag}_errrec"));
        emit_string_buffer(text, op, &LlvmOperand::reg(format!("{tag}_errptr")));
        text.emit(LlvmInst::Br {
            dest: format!("{tag}_done"),
        });
        state.control_flow.label(text, format!("{tag}_walk"));
    }
    let argument = match (handle, alternative) {
        (HostHandle::ExecResult, true) | (HostHandle::UdpPacket | HostHandle::NetText, _) => {
            text.assign(
                format!("{tag}_handle"),
                LlvmInst::extract(layout, operand.clone(), 2),
            );
            (I64, LlvmOperand::reg(format!("{tag}_handle")))
        }
        (HostHandle::ExecResult, false) => {
            text.assign(
                format!("{tag}_handle"),
                LlvmInst::cast(CastOp::PtrToInt, Ptr, operand.clone(), I64),
            );
            (I64, LlvmOperand::reg(format!("{tag}_handle")))
        }
        (HostHandle::Addresses, true) => {
            text.assign(
                format!("{tag}_handle"),
                LlvmInst::extract(layout, operand.clone(), 1),
            );
            (Ptr, LlvmOperand::reg(format!("{tag}_handle")))
        }
        (HostHandle::Addresses, false) => (Ptr, operand.clone()),
    };
    if op == Ownership::Release && state.defers_releases {
        let payload = &argument.1;
        match handle {
            HostHandle::NetText => {}
            HostHandle::UdpPacket => {
                deferred_release::defer_handle(text, Step::UdpPacket, payload, state);
            }
            HostHandle::ExecResult => {
                deferred_release::defer_handle(text, Step::ExecResult, payload, state);
            }
            HostHandle::Addresses => deferred_release::defer(text, Step::Addresses, payload, state),
        }
    } else {
        text.emit(LlvmInst::call(returns, symbol, vec![argument]));
    }
    if alternative {
        text.emit(LlvmInst::Br {
            dest: format!("{tag}_done"),
        });
        state.control_flow.label(text, format!("{tag}_done"));
    }
}

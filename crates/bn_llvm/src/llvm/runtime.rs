// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

// The `bn_rt` C ABI declarations, support checks for HOST and library calls,
// the HOST call dispatcher (domain lowering lives in `runtime_net.rs` and
// `runtime_process.rs`), and the shared status-check helpers.
#![allow(
    clippy::wildcard_imports,
    clippy::match_same_arms,
    clippy::too_many_lines
)]
use super::*;
use crate::ir::LlvmType;

pub(crate) fn is_bn_rt_host_call(name: &str) -> bool {
    FS_CALLS.contains(&name)
        || DirectoryCall::of(name).is_some()
        || crate::runtime_net::NetMember::of(name).is_some()
        || matches!(
            name,
            "HOST.NumProcs"
                | "HOST.Clock.Now"
                | "HOST.Clock.Timer"
                | "HOST.Console.Cls"
                | "HOST.Console.Beep"
                | "HOST.Console.PrintAt"
                | "HOST.Console.NumCols"
                | "HOST.Console.NumRows"
                | bn_catalog::console::OPERATION_HIDE_CURSOR
                | bn_catalog::console::OPERATION_SHOW_CURSOR
                | bn_catalog::console::OPERATION_FLUSH
                | bn_catalog::console::OPERATION_READ_AT
                | bn_catalog::console::OPERATION_NUM_COLORS
                | bn_catalog::console::OPERATION_SET_FOREGROUND
                | "HOST.Env.Get"
                | bn_types::HOST_CONFIG_GET
                | bn_types::HOST_CONFIG_SET
                | bn_catalog::keyboard::OP_KEY_AVAILABLE
                | bn_catalog::keyboard::OP_POLL_KEY
                | bn_catalog::keyboard::OP_IS_DOWN
                | bn_catalog::keyboard::OP_FLUSH
                | "HOST.Env.Has"
                | "HOST.Exec.Run"
                | "HOST.Exec.Result.ReturnCode"
                | "HOST.Exec.Result.Stdout"
                | "HOST.Exec.Result.Stderr"
                | "HOST.Net.Address.Parse"
                | "HOST.Net.Address.ToString"
                | "HOST.Net.Endpoint.Create"
                | "HOST.Net.Endpoint.Port"
                | "HOST.Net.Endpoint.Address"
                | "HOST.Net.UDPBind"
                | "HOST.Net.TCPConnect"
                | "HOST.Net.TCPListen"
                | bn_catalog::modules::OPERATION_NET_TCP_LISTENER_ACCEPT
                | bn_catalog::modules::OPERATION_NET_TCP_LISTENER_LOCAL_ENDPOINT
                | bn_catalog::modules::OPERATION_NET_TCP_STREAM_WRITE
                | "HOST.Net.TCPStream.Read"
                | bn_catalog::modules::OPERATION_NET_TCP_STREAM_LOCAL_ENDPOINT
                | bn_catalog::modules::OPERATION_NET_TCP_STREAM_REMOTE_ENDPOINT
                | "HOST.Net.TCPStream.Close"
                | "HOST.Net.TCPListener.Close"
                | "HOST.Net.UDPSocket.Close"
                | bn_catalog::modules::OPERATION_NET_UDP_SOCKET_LOCAL_ENDPOINT
                | bn_catalog::modules::OPERATION_NET_UDP_SOCKET_SEND_TO
                | bn_catalog::modules::OPERATION_NET_UDP_SOCKET_RECEIVE
                | "HOST.Net.UDPPacket.Size"
                | "HOST.Net.UDPPacket.WasTruncated"
                | bn_catalog::modules::OPERATION_NET_UDP_PACKET_COPY_TO
                | bn_catalog::modules::OPERATION_NET_UDP_PACKET_SOURCE
                | "HOST.Net.Ping"
                | "HOST.Net.Reverse"
                | "HOST.Net.Neighbor"
                | "HOST.Net.Resolve"
                | bn_catalog::modules::OPERATION_NET_ADDRESSES_COUNT
                | "HOST.Net.Addresses.Get"
                | "HOST.Net.PingReply.RoundTripMicroseconds"
                | "HOST.Net.PingReply.Address"
        )
}

fn is_console_color_type(ty: &Type) -> bool {
    matches!(
        ty,
        Type::Integer(IntegerType::UInt32) | Type::IntegerLiteral(_)
    )
}

fn is_keyboard_code_type(ty: &Type) -> bool {
    matches!(
        ty,
        Type::Integer(
            IntegerType::Byte
                | IntegerType::Int8
                | IntegerType::Int16
                | IntegerType::Int32
                | IntegerType::UInt16
        ) | Type::IntegerLiteral(_)
    )
}

pub(crate) fn bn_rt_call_supported(
    name: &str,
    arguments: &[ValueId],
    values: &HashMap<ValueId, Type>,
) -> bool {
    if let Some(supported) = fs_call_supported(name, arguments, values) {
        return supported;
    }
    if let Some(member) = crate::runtime_net::NetMember::of(name) {
        return member.arguments_supported(arguments, values);
    }
    match name {
        "HOST.NumProcs"
        | "HOST.Clock.Now"
        | "HOST.Clock.Timer"
        | "HOST.Console.Beep"
        | "HOST.Console.NumCols"
        | "HOST.Console.NumRows"
        | bn_catalog::console::OPERATION_HIDE_CURSOR
        | bn_catalog::console::OPERATION_SHOW_CURSOR
        | bn_catalog::console::OPERATION_FLUSH
        | bn_catalog::console::OPERATION_NUM_COLORS
        | bn_catalog::keyboard::OP_KEY_AVAILABLE
        | bn_catalog::keyboard::OP_POLL_KEY
        | bn_catalog::keyboard::OP_FLUSH => arguments.is_empty(),
        bn_catalog::keyboard::OP_IS_DOWN => {
            arguments.len() == 1
                && arguments
                    .first()
                    .and_then(|value| values.get(value))
                    .is_some_and(is_keyboard_code_type)
        }
        "HOST.Console.Cls" => {
            arguments.is_empty()
                || (arguments.len() == 1
                    && arguments
                        .first()
                        .and_then(|value| values.get(value))
                        .is_some_and(is_console_color_type))
        }
        bn_catalog::console::OPERATION_SET_FOREGROUND => {
            arguments.len() == 1
                && arguments
                    .first()
                    .and_then(|value| values.get(value))
                    .is_some_and(is_console_color_type)
        }
        bn_catalog::console::OPERATION_READ_AT => {
            arguments.len() == 2
                && arguments.iter().all(|value| {
                    values
                        .get(value)
                        .and_then(llvm_type)
                        .is_some_and(|ty| ty.is_integer())
                })
        }
        bn_types::HOST_CONFIG_GET | "HOST.Env.Get" | "HOST.Env.Has" => {
            arguments.len() == 1 && values.get(&arguments[0]) == Some(&Type::String)
        }
        bn_types::HOST_CONFIG_SET => {
            arguments.len() == 2
                && arguments.iter().all(|argument| values.get(argument) == Some(&Type::String))
        }
        "HOST.Exec.Run" => {
            arguments.len() == 2
                && values.get(&arguments[0]) == Some(&Type::String)
                && values.get(&arguments[1]).and_then(llvm_type) == Some(crate::layout::vector_ty())
        }
        "HOST.Exec.Result.ReturnCode" | "HOST.Exec.Result.Stdout" | "HOST.Exec.Result.Stderr" => {
            arguments.len() == 1
                && values.get(&arguments[0]).and_then(llvm_type) == Some(crate::layout::handle_result_ty())
        }
        "HOST.Console.PrintAt" => {
            (arguments.len() == 3 || arguments.len() == 4)
                && arguments.first().is_some_and(|value| {
                    values
                        .get(value)
                        .and_then(llvm_type)
                        .is_some_and(|ty| ty.is_integer())
                })
                && arguments.get(1).is_some_and(|value| {
                    values
                        .get(value)
                        .and_then(llvm_type)
                        .is_some_and(|ty| ty.is_integer())
                })
                && arguments
                    .get(2)
                    .is_some_and(|value| values.get(value) == Some(&Type::String))
                && arguments
                    .get(3)
                    .is_none_or(|value| values.get(value).is_some_and(is_console_color_type))
        }
        "HOST.Net.Address.Parse" => {
            arguments.len() == 1
                && arguments
                    .first()
                    .is_some_and(|value| values.get(value) == Some(&Type::String))
        }
        "HOST.Net.Address.ToString" => {
            arguments.len() == 1
                && arguments.first().is_some_and(|value| {
                    values
                        .get(value)
                        .is_some_and(|ty| {
                            is_net_address_type(ty)
                                || matches!(ty, Type::Alternative(alternatives) if alternatives.iter().any(is_net_address_type) && alternatives.iter().any(is_error_type))
                        })
                })
        }
        "HOST.Net.Endpoint.Create" => {
            arguments.len() == 2
                && arguments.first().is_some_and(|value| {
                    values.get(value).and_then(llvm_type) == Some(crate::layout::handle_result_ty())
                })
                && arguments
                    .get(1)
                    .and_then(|value| values.get(value))
                    .and_then(llvm_type)
                    .is_some_and(|ty| ty.is_integer())
        }
        "HOST.Net.Endpoint.Port" => {
            arguments.len() == 1
                && arguments.first().is_some_and(|value| {
                    values.get(value).and_then(llvm_type).is_some_and(|ty| crate::layout::is_one_of(&ty, &[crate::layout::status_endpoint_ty(), crate::layout::vector_ty()]))
                })
        }
        "HOST.Net.Endpoint.Address" => {
            arguments.len() == 1
                && arguments.first().is_some_and(|value| {
                    values.get(value).and_then(llvm_type).is_some_and(|ty| crate::layout::is_one_of(&ty, &[crate::layout::status_endpoint_ty(), crate::layout::vector_ty()]))
                })
        }
        "HOST.Net.UDPBind" => endpoint_net_call_supported(arguments, values, 1),
        "HOST.Net.TCPConnect" => endpoint_net_call_supported(arguments, values, 2),
        "HOST.Net.TCPListen" => {
            // Native listeners hold one socket: a set of one endpoint.
            arguments.len() == 2
                && arguments.first().and_then(|value| values.get(value)).is_some_and(
                    |ty| matches!(ty, Type::Vector { dimensions, .. } if dimensions.as_slice() == [bn_types::Dimension::Fixed(1)]),
                )
                && arguments
                    .get(1)
                    .and_then(|value| values.get(value))
                    .and_then(llvm_type)
                    .is_some_and(|ty| ty.is_integer())
        }
        bn_catalog::modules::OPERATION_NET_TCP_LISTENER_ACCEPT => {
            arguments.len() == 2
                && arguments
                    .first()
                    .and_then(|value| values.get(value))
                    .and_then(llvm_type)
                    == Some(crate::layout::handle_result_ty())
                && arguments
                    .get(1)
                    .and_then(|value| values.get(value))
                    .and_then(llvm_type)
                    .is_some_and(|ty| ty.is_integer())
        }
        bn_catalog::modules::OPERATION_NET_TCP_LISTENER_LOCAL_ENDPOINT
        | bn_catalog::modules::OPERATION_NET_UDP_SOCKET_LOCAL_ENDPOINT => {
            arguments.len() == 1
                && arguments
                    .first()
                    .and_then(|value| values.get(value))
                    .and_then(llvm_type)
                    == Some(crate::layout::handle_result_ty())
        }
        bn_catalog::modules::OPERATION_NET_TCP_STREAM_WRITE => {
            arguments.len() == 3
                && arguments
                    .first()
                    .and_then(|value| values.get(value))
                    .and_then(llvm_type)
                    == Some(crate::layout::handle_result_ty())
                && arguments
                    .get(1)
                    .and_then(|value| values.get(value))
                    .and_then(llvm_type)
                    == Some(crate::layout::vector_ty())
                && arguments
                    .get(2)
                    .and_then(|value| values.get(value))
                    .and_then(llvm_type)
                    .is_some_and(|ty| ty.is_integer())
        }
        "HOST.Net.TCPStream.Read" => {
            arguments.len() == 3
                && arguments
                    .first()
                    .and_then(|value| values.get(value))
                    .and_then(llvm_type)
                    == Some(crate::layout::handle_result_ty())
                && arguments
                    .get(1)
                    .and_then(|value| values.get(value))
                    .and_then(llvm_type)
                    == Some(crate::layout::vector_ty())
                && arguments
                    .get(2)
                    .and_then(|value| values.get(value))
                    .and_then(llvm_type)
                    .is_some_and(|ty| ty.is_integer())
        }
        bn_catalog::modules::OPERATION_NET_TCP_STREAM_LOCAL_ENDPOINT
        | bn_catalog::modules::OPERATION_NET_TCP_STREAM_REMOTE_ENDPOINT => {
            arguments.len() == 1
                && arguments
                    .first()
                    .and_then(|value| values.get(value))
                    .and_then(llvm_type)
                    == Some(crate::layout::handle_result_ty())
        }
        "HOST.Net.TCPStream.Close" | "HOST.Net.TCPListener.Close" | "HOST.Net.UDPSocket.Close" => {
            arguments.len() == 1
                && arguments.first().is_some_and(|value| {
                    values.get(value).and_then(llvm_type) == Some(crate::layout::handle_result_ty())
                })
        }
        bn_catalog::modules::OPERATION_NET_UDP_SOCKET_SEND_TO => {
            arguments.len() == 4
                && arguments.first().is_some_and(|value| {
                    values.get(value).and_then(llvm_type) == Some(crate::layout::handle_result_ty())
                })
                && arguments.get(1).is_some_and(|value| {
                    values.get(value).and_then(llvm_type).is_some_and(|ty| crate::layout::is_one_of(&ty, &[crate::layout::vector_ty(), crate::layout::status_endpoint_ty()]))
                })
                && arguments.get(2).is_some_and(|value| {
                    values.get(value).and_then(llvm_type) == Some(crate::layout::vector_ty())
                })
                && arguments.get(3).is_some_and(|value| {
                    matches!(values.get(value).and_then(llvm_type), Some(LlvmType::I32 | LlvmType::I64))
                })
        }
        bn_catalog::modules::OPERATION_NET_UDP_SOCKET_RECEIVE => {
            arguments.len() == 3
                && arguments.first().is_some_and(|value| {
                    values.get(value).and_then(llvm_type) == Some(crate::layout::handle_result_ty())
                })
                && arguments
                    .get(1)
                    .and_then(|value| values.get(value))
                    .and_then(llvm_type)
                    .is_some_and(|ty| ty.is_integer())
                && arguments
                    .get(2)
                    .and_then(|value| values.get(value))
                    .and_then(llvm_type)
                    .is_some_and(|ty| ty.is_integer())
        }
        "HOST.Net.UDPPacket.Size"
        | "HOST.Net.UDPPacket.WasTruncated" => {
            arguments.len() == 1
                && arguments.first().is_some_and(|value| {
                    values.get(value).and_then(llvm_type) == Some(crate::layout::handle_result_ty())
                })
        }
        bn_catalog::modules::OPERATION_NET_UDP_PACKET_COPY_TO => {
            arguments.len() == 3
                && arguments.first().is_some_and(|value| {
                    values.get(value).and_then(llvm_type) == Some(crate::layout::handle_result_ty())
                })
                && arguments.get(1).is_some_and(|value| {
                    values.get(value).and_then(llvm_type) == Some(crate::layout::vector_ty())
                })
                && arguments
                    .get(2)
                    .and_then(|value| values.get(value))
                    .and_then(llvm_type)
                    .is_some_and(|ty| ty.is_integer())
        }
        bn_catalog::modules::OPERATION_NET_UDP_PACKET_SOURCE => {
            arguments.len() == 1
                && arguments.first().is_some_and(|value| {
                    values.get(value).and_then(llvm_type) == Some(crate::layout::handle_result_ty())
                })
        }
        "HOST.Net.Ping" | "HOST.Net.Reverse" => {
            arguments.len() == 2
                && arguments.first().is_some_and(|value| {
                    values
                        .get(value)
                        .is_some_and(|ty| llvm_type(ty) == Some(crate::layout::handle_result_ty()))
                })
                && arguments.get(1).is_some_and(|value| {
                    values
                        .get(value)
                        .and_then(llvm_type)
                        .is_some_and(|ty| ty.is_integer())
                })
        }
        "HOST.Net.Resolve" => {
            arguments.len() == 2
                && arguments
                    .first()
                    .is_some_and(|value| values.get(value) == Some(&Type::String))
                && arguments
                    .get(1)
                    .and_then(|value| values.get(value))
                    .and_then(llvm_type)
                    .is_some_and(|ty| ty.is_integer())
        }
        bn_catalog::modules::OPERATION_NET_ADDRESSES_COUNT => {
            arguments.len() == 1
                && arguments.first().is_some_and(|value| {
                    values.get(value).and_then(llvm_type) == Some(crate::layout::status_pointer_ty())
                })
        }
        "HOST.Net.Addresses.Get" => {
            arguments.len() == 2
                && arguments.first().is_some_and(|value| {
                    values.get(value).and_then(llvm_type) == Some(crate::layout::status_pointer_ty())
                })
                && arguments
                    .get(1)
                    .and_then(|value| values.get(value))
                    .and_then(llvm_type)
                    .is_some_and(|ty| ty.is_integer())
        }
        "HOST.Net.Neighbor"
        | "HOST.Net.PingReply.RoundTripMicroseconds"
        | "HOST.Net.PingReply.Address" => {
            arguments.len() == 1
                && arguments.first().is_some_and(|value| {
                    values
                        .get(value)
                        .is_some_and(|ty| llvm_type(ty) == Some(crate::layout::handle_result_ty()))
                })
        }
        _ => false,
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn lower_bn_rt_call(
    text: &mut crate::ir::LlvmModule,
    block_id: BlockId,
    destination: ValueId,
    name: &str,
    arguments: &[ValueId],
    analysis: &LoweringAnalysis<'_>,
    state: &mut EmissionState,
) {
    if lower_fs_call(
        text,
        block_id,
        destination,
        name,
        arguments,
        analysis,
        state,
    ) {
        return;
    }
    if name.starts_with("HOST.Net.") {
        lower_net_call(
            text,
            block_id,
            destination,
            name,
            arguments,
            analysis,
            state,
        );
    } else {
        lower_process_call(
            text,
            block_id,
            destination,
            name,
            arguments,
            analysis,
            state,
        );
    }
}

fn endpoint_net_call_supported(
    arguments: &[ValueId],
    values: &HashMap<ValueId, Type>,
    count: usize,
) -> bool {
    arguments.len() == count
        && arguments.first().is_some_and(|value| {
            values.get(value).and_then(llvm_type).is_some_and(|ty| {
                crate::layout::is_one_of(
                    &ty,
                    &[
                        crate::layout::vector_ty(),
                        crate::layout::status_endpoint_ty(),
                    ],
                )
            })
        })
}

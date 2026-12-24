// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

// HOST.Net lowering: addresses, endpoints, TCP, UDP, ping and name
// resolution calls into `bn_rt`.
#![allow(
    clippy::wildcard_imports,
    clippy::match_same_arms,
    clippy::too_many_lines
)]
use super::*;
use crate::ir::{
    BinaryOp, CastOp, ICmpCond, InstSink, LlvmInst, LlvmOperand,
    LlvmType::{self, I1, I8, I16, I32, I64, Ptr},
};
use crate::layout::{handle_result_ty, vector_ty};
use runtime_abi::{
    ERROR_TAKE, NET_ADDRESS_PARSE, NET_ADDRESSES_COUNT, NET_ADDRESSES_GET, NET_HANDLE_CLOSE,
    NET_NEIGHBOR, NET_PING, NET_RESOLVE, NET_REVERSE, NET_TCP_ACCEPT, NET_TCP_CONNECT,
    NET_TCP_LISTEN_WITH_BACKLOG, NET_TCP_LISTENER_LOCAL_ENDPOINT, NET_TCP_READ,
    NET_TCP_STREAM_LOCAL_ENDPOINT, NET_TCP_STREAM_REMOTE_ENDPOINT, NET_TCP_WRITE, NET_UDP_BIND,
    NET_UDP_LOCAL_ENDPOINT, NET_UDP_PACKET_COPY_TO, NET_UDP_PACKET_SIZE, NET_UDP_PACKET_SOURCE,
    NET_UDP_PACKET_TRUNCATED, NET_UDP_RECEIVE_HANDLE, NET_UDP_SEND_TO, STR_RETAIN,
};

#[path = "net_members.rs"]
mod net_members;
pub(crate) use crate::type_names::is_net_cidr_type;
pub(crate) use net_members::NetMember;

pub(crate) fn lower_net_call(
    text: &mut crate::ir::LlvmModule,
    block_id: BlockId,
    destination: ValueId,
    name: &str,
    arguments: &[ValueId],
    analysis: &LoweringAnalysis<'_>,
    state: &mut EmissionState,
) {
    if let Some(member) = NetMember::of(name) {
        member.lower(text, destination, arguments, analysis);
        return;
    }
    let dest = destination.0;
    let reg = LlvmOperand::reg;
    let i32_argument = |text: &mut crate::ir::LlvmModule, index: usize, what: &str| {
        extend_to_i32(
            text,
            arguments[index],
            analysis.values.get(&arguments[index]).expect(what),
        )
    };
    // `%nethandle<dest>`: the runtime handle inside a handle result.
    let net_handle = |text: &mut crate::ir::LlvmModule| {
        text.assign(
            format!("nethandle{dest}"),
            LlvmInst::extract(handle_result_ty(), value_reg(arguments[0]), 2),
        );
        reg(format!("nethandle{dest}"))
    };
    match name {
        bn_catalog::modules::OPERATION_NET_UDP_SOCKET_SEND_TO => {
            let handle = net_handle(text);
            let (address, port) = endpoint_parts(text, arguments[1], analysis);
            // `bn_rt_call_supported` admits only a `{ ptr, i32 }` buffer.
            text.assign(
                format!("netbytes{dest}"),
                LlvmInst::extract(vector_ty(), value_reg(arguments[2]), 0),
            );
            let len = i32_argument(text, 3, "validated length");
            let length = reg(format!("netlen{dest}"));
            text.assign(
                format!("netlen{dest}"),
                LlvmInst::binary(BinaryOp::Add, I32, len, LlvmOperand::int(0)),
            );
            text.assign(format!("netwritten{dest}"), LlvmInst::alloca(I32));
            emit_buffer_bound(
                text,
                block_id,
                destination,
                arguments[2],
                &length,
                "datagram exceeds the buffer",
                state,
            );
            text.assign(
                format!("netrc{dest}"),
                NET_UDP_SEND_TO.call([
                    handle,
                    address,
                    port,
                    reg(format!("netbytes{dest}")),
                    length,
                    reg(format!("netwritten{dest}")),
                ]),
            );
            text.assign(
                format!("netwrittenv{dest}"),
                LlvmInst::load(I32, reg(format!("netwritten{dest}"))),
            );
            text.assign(
                format!("netwritten64{dest}"),
                LlvmInst::cast(CastOp::SExt, I32, reg(format!("netwrittenv{dest}")), I64),
            );
            emit_handle_result(
                text,
                destination,
                &LlvmOperand::reg(format!("netrc{dest}")),
                &LlvmOperand::reg(format!("netwritten64{dest}")),
            );
        }
        "HOST.Net.TCPStream.Read"
        | bn_catalog::modules::OPERATION_NET_TCP_STREAM_WRITE
        | bn_catalog::modules::OPERATION_NET_UDP_PACKET_COPY_TO => {
            let handle = net_handle(text);
            text.assign(
                format!("netbuffer{dest}"),
                LlvmInst::extract(vector_ty(), value_reg(arguments[1]), 0),
            );
            let (what, out, bound) = match name {
                "HOST.Net.TCPStream.Read" => {
                    ("validated length", "netout", "read exceeds the buffer")
                }
                bn_catalog::modules::OPERATION_NET_TCP_STREAM_WRITE => {
                    ("validated length", "netout", "write exceeds the buffer")
                }
                _ => ("validated maximum", "netcopied", "copy exceeds the buffer"),
            };
            let length = i32_argument(text, 2, what);
            text.assign(format!("{out}{dest}"), LlvmInst::alloca(I32));
            emit_buffer_bound(
                text,
                block_id,
                destination,
                arguments[1],
                &length,
                bound,
                state,
            );
            let operands = [
                handle,
                reg(format!("netbuffer{dest}")),
                length,
                reg(format!("{out}{dest}")),
            ];
            let call = match name {
                "HOST.Net.TCPStream.Read" => NET_TCP_READ.call(operands),
                bn_catalog::modules::OPERATION_NET_TCP_STREAM_WRITE => NET_TCP_WRITE.call(operands),
                _ => NET_UDP_PACKET_COPY_TO.call(operands),
            };
            text.assign(format!("netrc{dest}"), call);
            if name == "HOST.Net.TCPStream.Read" {
                lower_tcp_read_result(text, destination);
            } else {
                let count = if out == "netout" {
                    "netwritten"
                } else {
                    "netcopiedv"
                };
                let wide = if out == "netout" {
                    "netwritten64"
                } else {
                    "netcopied64"
                };
                text.assign(
                    format!("{count}{dest}"),
                    LlvmInst::load(I32, reg(format!("{out}{dest}"))),
                );
                text.assign(
                    format!("{wide}{dest}"),
                    LlvmInst::cast(CastOp::SExt, I32, reg(format!("{count}{dest}")), I64),
                );
                emit_handle_result(
                    text,
                    destination,
                    &LlvmOperand::reg(format!("netrc{dest}")),
                    &LlvmOperand::reg(format!("{wide}{dest}")),
                );
            }
        }
        bn_catalog::modules::OPERATION_NET_TCP_STREAM_LOCAL_ENDPOINT
        | bn_catalog::modules::OPERATION_NET_TCP_STREAM_REMOTE_ENDPOINT
        | bn_catalog::modules::OPERATION_NET_TCP_LISTENER_LOCAL_ENDPOINT
        | bn_catalog::modules::OPERATION_NET_UDP_SOCKET_LOCAL_ENDPOINT
        | bn_catalog::modules::OPERATION_NET_UDP_PACKET_SOURCE => {
            let handle = net_handle(text);
            let address = if name == bn_catalog::modules::OPERATION_NET_UDP_PACKET_SOURCE {
                "netaddr"
            } else {
                "netaddress"
            };
            text.assign(format!("{address}{dest}"), LlvmInst::alloca(Ptr));
            text.assign(format!("netport{dest}"), LlvmInst::alloca(I32));
            let operands = [
                handle,
                reg(format!("{address}{dest}")),
                reg(format!("netport{dest}")),
            ];
            let call = match name {
                bn_catalog::modules::OPERATION_NET_TCP_STREAM_LOCAL_ENDPOINT => {
                    NET_TCP_STREAM_LOCAL_ENDPOINT.call(operands)
                }
                bn_catalog::modules::OPERATION_NET_TCP_STREAM_REMOTE_ENDPOINT => {
                    NET_TCP_STREAM_REMOTE_ENDPOINT.call(operands)
                }
                bn_catalog::modules::OPERATION_NET_TCP_LISTENER_LOCAL_ENDPOINT => {
                    NET_TCP_LISTENER_LOCAL_ENDPOINT.call(operands)
                }
                bn_catalog::modules::OPERATION_NET_UDP_SOCKET_LOCAL_ENDPOINT => {
                    NET_UDP_LOCAL_ENDPOINT.call(operands)
                }
                _ => NET_UDP_PACKET_SOURCE.call(operands),
            };
            text.assign(format!("netrc{dest}"), call);
            text.assign(
                format!("netaddrv{dest}"),
                LlvmInst::load(Ptr, reg(format!("{address}{dest}"))),
            );
            text.assign(
                format!("netportv{dest}"),
                LlvmInst::load(I32, reg(format!("netport{dest}"))),
            );
            emit_endpoint_result(
                text,
                destination,
                &LlvmOperand::reg(format!("netrc{dest}")),
                &LlvmOperand::reg(format!("netaddrv{dest}")),
                &LlvmOperand::reg(format!("netportv{dest}")),
            );
        }
        bn_catalog::modules::OPERATION_NET_UDP_SOCKET_RECEIVE => {
            let handle = net_handle(text);
            let maximum = i32_argument(text, 1, "validated maximum");
            let timeout = i32_argument(text, 2, "validated timeout");
            text.assign(format!("netout{dest}"), LlvmInst::alloca(I64));
            text.assign(
                format!("netrc{dest}"),
                NET_UDP_RECEIVE_HANDLE.call([
                    handle,
                    maximum,
                    timeout,
                    reg(format!("netout{dest}")),
                ]),
            );
            load_handle_result(text, destination);
        }
        "HOST.Net.UDPPacket.Size" | "HOST.Net.UDPPacket.WasTruncated" => {
            let handle = net_handle(text);
            let size = name.ends_with("Size");
            let call = if size {
                NET_UDP_PACKET_SIZE.call([handle])
            } else {
                NET_UDP_PACKET_TRUNCATED.call([handle])
            };
            text.assign(format!("netpacket{dest}"), call);
            let packet = reg(format!("netpacket{dest}"));
            text.assign(
                format!("v{dest}"),
                if size {
                    LlvmInst::binary(BinaryOp::Add, I32, packet, LlvmOperand::int(0))
                } else {
                    LlvmInst::icmp(ICmpCond::Ne, I32, packet, LlvmOperand::int(0))
                },
            );
        }
        "HOST.Net.Address.Parse" => {
            text.assign(format!("netout{dest}"), LlvmInst::alloca(Ptr));
            text.assign(
                format!("netrc{dest}"),
                NET_ADDRESS_PARSE.call([value_reg(arguments[0]), reg(format!("netout{dest}"))]),
            );
            emit_net_result(
                text,
                destination,
                &LlvmOperand::reg(format!("netrc{dest}")),
                &LlvmOperand::reg(format!("netout{dest}")),
                &LlvmOperand::int(0),
            );
        }
        "HOST.Net.Address.ToString" => {
            // The address owns this text. The caller releases the returned
            // string, so the return is a new reference, not the field itself.
            let owned = format!("v{dest}");
            text.assign(
                owned.clone(),
                LlvmInst::extract(handle_result_ty(), value_reg(arguments[0]), 1),
            );
            text.assign(
                format!("netretain{dest}"),
                STR_RETAIN.call([LlvmOperand::reg(owned)]),
            );
        }
        "HOST.Net.Endpoint.Create" => {
            let address = net_payload_ptr(text, arguments[0]);
            let port = i32_argument(text, 1, "validated port");
            // The endpoint holds the text of the address beside the address.
            text.assign(
                format!("netretain{dest}"),
                STR_RETAIN.call([address.clone()]),
            );
            let endpoint = LlvmType::struct_of([I1, Ptr, I32]);
            text.assign(
                format!("netep0{dest}"),
                LlvmInst::insert(vector_ty(), LlvmOperand::undef(), Ptr, address.clone(), 0),
            );
            text.assign(
                format!("netep1{dest}"),
                LlvmInst::insert(
                    vector_ty(),
                    reg(format!("netep0{dest}")),
                    I32,
                    port.clone(),
                    1,
                ),
            );
            text.assign(
                format!("netagg{dest}"),
                LlvmInst::insert(
                    endpoint.clone(),
                    LlvmOperand::undef(),
                    I1,
                    LlvmOperand::bool(false),
                    0,
                ),
            );
            text.assign(
                format!("netaggp{dest}"),
                LlvmInst::insert(
                    endpoint.clone(),
                    reg(format!("netagg{dest}")),
                    Ptr,
                    address,
                    1,
                ),
            );
            text.assign(
                format!("v{dest}"),
                LlvmInst::insert(endpoint, reg(format!("netaggp{dest}")), I32, port, 2),
            );
        }
        "HOST.Net.UDPBind" | "HOST.Net.TCPConnect" => {
            let (address, port) = endpoint_parts(text, arguments[0], analysis);
            let call = if name == "HOST.Net.UDPBind" {
                text.assign(format!("netout{dest}"), LlvmInst::alloca(I64));
                NET_UDP_BIND.call([address, port, reg(format!("netout{dest}"))])
            } else {
                let timeout = i32_argument(text, 1, "validated timeout");
                text.assign(format!("netout{dest}"), LlvmInst::alloca(I64));
                NET_TCP_CONNECT.call([address, port, timeout, reg(format!("netout{dest}"))])
            };
            text.assign(format!("netrc{dest}"), call);
            load_handle_result(text, destination);
        }
        "HOST.Net.TCPListen" => {
            let backlog = i32_argument(text, 1, "validated backlog");
            text.assign(
                format!("netvec{dest}"),
                LlvmInst::extract(vector_ty(), value_reg(arguments[0]), 0),
            );
            text.assign(
                format!("netaddress{dest}"),
                LlvmInst::load(Ptr, reg(format!("netvec{dest}"))),
            );
            text.assign(
                format!("netportptr{dest}"),
                LlvmInst::GetElementPtr {
                    inbounds: false,
                    elem_ty: I8,
                    ptr: reg(format!("netvec{dest}")),
                    indices: vec![(I64, LlvmOperand::int(8))],
                },
            );
            text.assign(
                format!("netport{dest}"),
                LlvmInst::load(I32, reg(format!("netportptr{dest}"))),
            );
            text.assign(format!("netout{dest}"), LlvmInst::alloca(I64));
            text.assign(
                format!("netrc{dest}"),
                NET_TCP_LISTEN_WITH_BACKLOG.call([
                    reg(format!("netaddress{dest}")),
                    reg(format!("netport{dest}")),
                    backlog,
                    reg(format!("netout{dest}")),
                ]),
            );
            load_handle_result(text, destination);
        }
        bn_catalog::modules::OPERATION_NET_TCP_LISTENER_ACCEPT => {
            let handle = net_handle(text);
            let timeout = i32_argument(text, 1, "validated timeout");
            text.assign(format!("netout{dest}"), LlvmInst::alloca(I64));
            text.assign(
                format!("netrc{dest}"),
                NET_TCP_ACCEPT.call([handle, timeout, reg(format!("netout{dest}"))]),
            );
            load_handle_result(text, destination);
        }
        "HOST.Net.TCPStream.Close" | "HOST.Net.TCPListener.Close" | "HOST.Net.UDPSocket.Close" => {
            let handle = net_handle(text);
            emit_void_call_result(text, destination, NET_HANDLE_CLOSE.call([handle]));
        }
        "HOST.Net.Endpoint.Port" => {
            let ty = analysis
                .values
                .get(&arguments[0])
                .and_then(llvm_type)
                .unwrap_or(crate::layout::status_endpoint_ty());
            let index = if ty == crate::layout::vector_ty() {
                1
            } else {
                2
            };
            text.assign(
                format!("netport{dest}"),
                LlvmInst::extract(ty, value_reg(arguments[0]), index),
            );
            let port = reg(format!("netport{dest}"));
            let narrow = llvm_type(
                analysis
                    .values
                    .get(&destination)
                    .expect("validated port result"),
            ) == Some(LlvmType::I16);
            text.assign(
                format!("v{dest}"),
                if narrow {
                    LlvmInst::cast(CastOp::Trunc, I32, port, I16)
                } else {
                    LlvmInst::binary(BinaryOp::Add, I32, port, LlvmOperand::int(0))
                },
            );
        }
        "HOST.Net.Endpoint.Address" => {
            let ty = analysis
                .values
                .get(&arguments[0])
                .and_then(llvm_type)
                .unwrap_or(crate::layout::status_endpoint_ty());
            let index = usize::from(ty != crate::layout::vector_ty());
            text.assign(
                format!("netaddr{dest}"),
                LlvmInst::extract(ty, value_reg(arguments[0]), index),
            );
            lower_address_result(text, dest);
        }
        "HOST.Net.Ping" | "HOST.Net.Reverse" => {
            let address = net_payload_ptr(text, arguments[0]);
            let timeout = i32_argument(text, 1, "validated timeout");
            text.assign(format!("netout{dest}"), LlvmInst::alloca(Ptr));
            let payload = if name == "HOST.Net.Ping" {
                text.assign(format!("netrtt{dest}"), LlvmInst::alloca(I64));
                text.assign(
                    format!("netrc{dest}"),
                    NET_PING.call([
                        address,
                        timeout,
                        reg(format!("netout{dest}")),
                        reg(format!("netrtt{dest}")),
                    ]),
                );
                text.assign(
                    format!("netrttv{dest}"),
                    LlvmInst::load(I64, reg(format!("netrtt{dest}"))),
                );
                reg(format!("netrttv{dest}"))
            } else {
                text.assign(
                    format!("netrc{dest}"),
                    NET_REVERSE.call([address, timeout, reg(format!("netout{dest}"))]),
                );
                LlvmOperand::int(0)
            };
            emit_net_result(
                text,
                destination,
                &LlvmOperand::reg(format!("netrc{dest}")),
                &LlvmOperand::reg(format!("netout{dest}")),
                &payload,
            );
        }
        "HOST.Net.Resolve" => {
            let timeout = i32_argument(text, 1, "validated timeout");
            lower_resolve(text, dest, value_reg(arguments[0]), timeout);
        }
        bn_catalog::modules::OPERATION_NET_ADDRESSES_COUNT => {
            text.assign(
                format!("netaddr{dest}"),
                LlvmInst::extract(LlvmType::struct_of([I1, Ptr]), value_reg(arguments[0]), 1),
            );
            text.assign(
                format!("v{dest}"),
                NET_ADDRESSES_COUNT.call([reg(format!("netaddr{dest}"))]),
            );
        }
        "HOST.Net.Addresses.Get" => {
            let index = i32_argument(text, 1, "validated index");
            text.assign(
                format!("netaddr{dest}"),
                LlvmInst::extract(LlvmType::struct_of([I1, Ptr]), value_reg(arguments[0]), 1),
            );
            text.assign(format!("netout{dest}"), LlvmInst::alloca(Ptr));
            text.assign(
                format!("netrc{dest}"),
                NET_ADDRESSES_GET.call([
                    reg(format!("netaddr{dest}")),
                    index,
                    reg(format!("netout{dest}")),
                ]),
            );
            emit_net_result(
                text,
                destination,
                &LlvmOperand::reg(format!("netrc{dest}")),
                &LlvmOperand::reg(format!("netout{dest}")),
                &LlvmOperand::int(0),
            );
        }
        "HOST.Net.Neighbor" => {
            let address = net_payload_ptr(text, arguments[0]);
            text.assign(format!("netout{dest}"), LlvmInst::alloca(Ptr));
            text.assign(
                format!("netrc{dest}"),
                NET_NEIGHBOR.call([address, reg(format!("netout{dest}"))]),
            );
            emit_net_result(
                text,
                destination,
                &LlvmOperand::reg(format!("netrc{dest}")),
                &LlvmOperand::reg(format!("netout{dest}")),
                &LlvmOperand::int(0),
            );
        }
        "HOST.Net.PingReply.RoundTripMicroseconds" => text.assign(
            format!("v{dest}"),
            LlvmInst::extract(handle_result_ty(), value_reg(arguments[0]), 2),
        ),
        "HOST.Net.PingReply.Address" => {
            text.assign(
                format!("netaddr{dest}"),
                LlvmInst::extract(handle_result_ty(), value_reg(arguments[0]), 1),
            );
            lower_address_result(text, dest);
        }
        _ => unreachable!("validated HOST.Net call"),
    }
}

/// `TCPStream.Read`: zero bytes on success is EOF, status 4 for the shared
/// result builder.
fn lower_tcp_read_result(text: &mut crate::ir::LlvmModule, destination: ValueId) {
    let dest = destination.0;
    let reg = LlvmOperand::reg;
    text.assign(
        format!("netread{dest}"),
        LlvmInst::load(I32, reg(format!("netout{dest}"))),
    );
    text.assign(
        format!("netread64{dest}"),
        LlvmInst::cast(CastOp::SExt, I32, reg(format!("netread{dest}")), I64),
    );
    text.assign(
        format!("netok{dest}"),
        LlvmInst::icmp(
            ICmpCond::Eq,
            I32,
            reg(format!("netrc{dest}")),
            LlvmOperand::int(0),
        ),
    );
    text.assign(
        format!("netnone{dest}"),
        LlvmInst::icmp(
            ICmpCond::Eq,
            I32,
            reg(format!("netread{dest}")),
            LlvmOperand::int(0),
        ),
    );
    text.assign(
        format!("neteof{dest}"),
        LlvmInst::binary(
            BinaryOp::And,
            I1,
            reg(format!("netok{dest}")),
            reg(format!("netnone{dest}")),
        ),
    );
    text.assign(
        format!("netstatus{dest}"),
        LlvmInst::select(
            reg(format!("neteof{dest}")),
            I32,
            LlvmOperand::int(4),
            reg(format!("netrc{dest}")),
        ),
    );
    emit_status_result(
        text,
        destination,
        &LlvmOperand::reg(format!("netstatus{dest}")),
        Some(4),
        &LlvmOperand::null(),
        &LlvmOperand::reg(format!("netread64{dest}")),
    );
}

/// Loads the handle `bn_rt` wrote to `%netout<dest>` and builds the result.
fn load_handle_result(text: &mut crate::ir::LlvmModule, destination: ValueId) {
    let dest = destination.0;
    text.assign(
        format!("netdata{dest}"),
        LlvmInst::load(I64, LlvmOperand::reg(format!("netout{dest}"))),
    );
    emit_handle_result(
        text,
        destination,
        &LlvmOperand::reg(format!("netrc{dest}")),
        &LlvmOperand::reg(format!("netdata{dest}")),
    );
}

/// Wraps the address in `%netaddr<dest>`, which another value owns, as a new
/// reference in an `Address` result.
fn lower_address_result(text: &mut crate::ir::LlvmModule, dest: u32) {
    let reg = LlvmOperand::reg;
    text.assign(
        format!("netretain{dest}"),
        STR_RETAIN.call([reg(format!("netaddr{dest}"))]),
    );
    text.assign(
        format!("netfat0{dest}"),
        LlvmInst::insert(
            handle_result_ty(),
            LlvmOperand::undef(),
            I1,
            LlvmOperand::bool(false),
            0,
        ),
    );
    text.assign(
        format!("netfat1{dest}"),
        LlvmInst::insert(
            handle_result_ty(),
            reg(format!("netfat0{dest}")),
            Ptr,
            reg(format!("netaddr{dest}")),
            1,
        ),
    );
    text.assign(
        format!("v{dest}"),
        LlvmInst::insert(
            handle_result_ty(),
            reg(format!("netfat1{dest}")),
            I64,
            LlvmOperand::int(0),
            2,
        ),
    );
}

/// `Resolve`: the address list, or the error record the runtime kept
/// (code, message, cause).
fn lower_resolve(
    text: &mut crate::ir::LlvmModule,
    dest: u32,
    host: LlvmOperand,
    timeout: LlvmOperand,
) {
    let reg = LlvmOperand::reg;
    let result = LlvmType::struct_of([I1, Ptr]);
    text.assign(format!("netout{dest}"), LlvmInst::alloca(Ptr));
    text.assign(
        format!("netrc{dest}"),
        NET_RESOLVE.call([host, timeout, reg(format!("netout{dest}"))]),
    );
    text.assign(
        format!("neterr{dest}"),
        LlvmInst::icmp(
            ICmpCond::Ne,
            I32,
            reg(format!("netrc{dest}")),
            LlvmOperand::int(0),
        ),
    );
    text.assign(
        format!("netdata{dest}"),
        LlvmInst::load(Ptr, reg(format!("netout{dest}"))),
    );
    text.assign(
        format!("neterrint{dest}"),
        LlvmInst::cast(CastOp::ZExt, I1, reg(format!("neterr{dest}")), I32),
    );
    text.assign(
        format!("netrecord{dest}"),
        ERROR_TAKE.call([reg(format!("neterrint{dest}")), LlvmOperand::null()]),
    );
    text.assign(
        format!("netptr{dest}"),
        LlvmInst::select(
            reg(format!("neterr{dest}")),
            Ptr,
            reg(format!("netrecord{dest}")),
            reg(format!("netdata{dest}")),
        ),
    );
    text.assign(
        format!("netagg{dest}"),
        LlvmInst::insert(
            result.clone(),
            LlvmOperand::undef(),
            I1,
            reg(format!("neterr{dest}")),
            0,
        ),
    );
    text.assign(
        format!("v{dest}"),
        LlvmInst::insert(
            result,
            reg(format!("netagg{dest}")),
            Ptr,
            reg(format!("netptr{dest}")),
            1,
        ),
    );
}

fn net_payload_ptr(text: &mut crate::ir::LlvmModule, value: ValueId) -> crate::ir::LlvmOperand {
    let temp = format!("netpay{}", value.0);
    text.assign(
        temp.clone(),
        LlvmInst::extract(handle_result_ty(), value_reg(value), 1),
    );
    LlvmOperand::reg(&temp)
}

/// The address and port registers of an `Endpoint` (`{ ptr, i32 }`) or an
/// endpoint result (`{ i1, ptr, i32 }`).
fn endpoint_parts(
    text: &mut crate::ir::LlvmModule,
    value: ValueId,
    analysis: &LoweringAnalysis<'_>,
) -> (LlvmOperand, LlvmOperand) {
    let ty = analysis
        .values
        .get(&value)
        .and_then(llvm_type)
        .unwrap_or(crate::layout::vector_ty());
    let first = usize::from(ty != crate::layout::vector_ty());
    let address = format!("netepaddr{}", value.0);
    let port = format!("netepport{}", value.0);
    text.assign(
        address.clone(),
        LlvmInst::extract(ty.clone(), value_reg(value), first),
    );
    text.assign(
        port.clone(),
        LlvmInst::extract(ty, value_reg(value), first + 1),
    );
    (LlvmOperand::reg(address), LlvmOperand::reg(port))
}

/// A `HOST.Net` result whose success value is in `out_slot`: the value, or
/// the `Error` the runtime recorded (`emit_status_result`); `payload` is the
/// success `i64` (a round-trip time).
fn emit_net_result(
    text: &mut crate::ir::LlvmModule,
    destination: ValueId,
    rc: &LlvmOperand,
    out_slot: &LlvmOperand,
    payload: &LlvmOperand,
) {
    let dest = destination.0;
    text.assign(
        format!("netdata{dest}"),
        LlvmInst::load(Ptr, out_slot.clone()),
    );
    emit_status_result(
        text,
        destination,
        rc,
        None,
        &LlvmOperand::reg(format!("netdata{dest}")),
        payload,
    );
}

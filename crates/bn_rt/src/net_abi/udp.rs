// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! C ABI for `HOST.Net` UDP sockets and packets, and handle close. The
//! operations are the shared core (`net::udp`); a failure records its
//! `Error` (status 1, or 2 for a policy denial) for the emitted code to read.

use super::*;

/// Runs `f` on a clone of the socket behind `handle`, outside the
/// handle-table lock (a blocking Receive must not stall other sockets); a
/// closed or unknown handle is `None` (`Net.CLOSED` in the core).
fn with_socket<T>(
    handle: i64,
    f: impl FnOnce(Option<&net::UdpSocket>) -> Result<T, NetError>,
) -> Result<T, NetError> {
    let socket = handles::with(handle, |value| match value {
        Handle::UdpSocket(socket) => socket.try_clone().ok(),
        _ => None,
    })
    .ok()
    .flatten()
    .flatten();
    f(socket.as_ref())
}

/// Runs `f` on the socket behind `handle` by reference under the lock:
/// non-blocking metadata operations must not clone the socket descriptor.
fn with_socket_ref<T>(
    handle: i64,
    f: impl FnOnce(Option<&net::UdpSocket>) -> Result<T, NetError>,
) -> Result<T, NetError> {
    let mut f = Some(f);
    if let Ok(Some(Some(result))) = handles::with(handle, |value| match value {
        Handle::UdpSocket(socket) => f.take().map(|f| f(Some(socket))),
        _ => None,
    }) {
        return result;
    }
    f.take().map_or_else(
        || Err(NetError::new("", "", Failure::Closed)),
        |run| run(None),
    )
}

/// Runs `f` on the packet behind `handle` (packets do no I/O).
fn with_packet<T>(handle: i64, f: impl FnOnce(&net::UdpPacket) -> T) -> Option<T> {
    handles::with(handle, |value| match value {
        Handle::UdpPacket(held) => Some(f(&held.packet)),
        _ => None,
    })
    .ok()
    .flatten()
    .flatten()
}

/// A byte count from emitted code, within the datagram bound.
fn datagram_bytes<'a>(
    bytes: *const u8,
    length: i32,
    operation: &'static str,
    action: &str,
) -> Result<&'a [u8], NetError> {
    let maximum = net::datagram_max();
    let length = usize::try_from(length)
        .ok()
        .filter(|length| *length <= maximum)
        .ok_or_else(|| {
            NetError::new(
                operation,
                action,
                Failure::InvalidArgument(bn_catalog::fill(
                    "net",
                    "msg.datagram_size_range",
                    &[("maximum", &maximum), ("length", &length)],
                )),
            )
        })?;
    if length == 0 || bytes.is_null() {
        return Ok(&[]);
    }
    // SAFETY: emitted code passes a live buffer of `length` bytes (the BYTE
    // vector's fat pointer).
    #[allow(unsafe_code)]
    Ok(unsafe { std::slice::from_raw_parts(bytes, length) })
}

/// `HOST.Net.UDPBind`: `out` receives the socket handle.
#[allow(unsafe_code)] // C ABI export.
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_net_udp_bind(address: *const c_char, port: i32, out: *mut i64) -> i32 {
    guarded(OnPanic::Fail("member.udp.bind", 1), || {
        const OPERATION: &str = "HOST.Net.UDPBind";
        status(
            endpoint_argument(address, port, OPERATION, "bind")
                .and_then(net::udp_bind)
                .and_then(|socket| store(Handle::UdpSocket(socket), OPERATION, "bind"))
                .map(|handle| write_out(out, handle)),
        )
    })
}

/// `Close` of a stream, listener, or socket. Idempotent (host-net.md): a
/// handle that is already closed is not an error.
#[allow(unsafe_code)] // C ABI export.
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_net_handle_close(handle: i64) -> i32 {
    guarded(OnPanic::End, || {
        let _ = handles::remove(handle);
        0
    })
}

/// `HOST.Net.UDPSocket.LocalEndpoint`.
#[allow(unsafe_code)] // C ABI export.
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_net_udp_local_endpoint(
    handle: i64,
    out_address: *mut *mut c_char,
    out_port: *mut i32,
) -> i32 {
    guarded(OnPanic::Fail("member.udp.socket_local_endpoint", 1), || {
        status(
            with_socket_ref(handle, net::udp_local_endpoint)
                .map(|endpoint| write_endpoint(endpoint, out_address, out_port)),
        )
    })
}

/// `HOST.Net.UDPSocket.SendTo`: `out_written` receives the bytes sent.
#[allow(unsafe_code)] // C ABI export.
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_net_udp_send_to(
    handle: i64,
    address: *const c_char,
    port: i32,
    bytes: *const u8,
    length: i32,
    out_written: *mut i32,
) -> i32 {
    guarded(OnPanic::Fail("member.udp.socket_send_to", 1), || {
        const OPERATION: &str = bn_catalog::modules::OPERATION_NET_UDP_SOCKET_SEND_TO;
        write_out(out_written, 0);
        status(
            endpoint_argument(address, port, OPERATION, "send a datagram")
                .and_then(|endpoint| {
                    let data = datagram_bytes(bytes, length, OPERATION, "send a datagram")?;
                    with_socket(handle, |socket| net::udp_send_to(socket, endpoint, data))
                })
                .map(|written| write_out(out_written, i32::try_from(written).unwrap_or(i32::MAX))),
        )
    })
}

fn receive(handle: i64, maximum: i32, timeout_ms: i32) -> Result<net::UdpPacket, NetError> {
    const OPERATION: &str = bn_catalog::modules::OPERATION_NET_UDP_SOCKET_RECEIVE;
    authorized(OPERATION, "receive a datagram")?;
    with_socket(handle, |socket| {
        net::udp_receive(socket, maximum.into(), timeout_ms.into())
    })
}

/// `HOST.Net.UDPSocket.Receive`: `out` receives a packet handle with one
/// holder, released with `bn_rt_net_udp_packet_release`.
#[allow(unsafe_code)] // C ABI export.
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_net_udp_receive_handle(
    handle: i64,
    maximum: i32,
    timeout_ms: i32,
    out: *mut i64,
) -> i32 {
    guarded(OnPanic::Fail("member.udp.socket_receive", 1), || {
        status(
            receive(handle, maximum, timeout_ms)
                .and_then(|packet| {
                    store(
                        Handle::UdpPacket(handles::HeldPacket::new(packet)),
                        bn_catalog::modules::OPERATION_NET_UDP_SOCKET_RECEIVE,
                        "keep the datagram",
                    )
                })
                .map(|packet| write_out(out, packet)),
        )
    })
}

/// The id of a slot whose packet was moved out: it holds nothing.
const NO_PACKET: i64 = 0;

/// One more binding holds the packet `handle`; 1 when it is unknown.
#[allow(unsafe_code)] // C ABI export.
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_net_udp_packet_retain(handle: i64) -> i32 {
    if handle == NO_PACKET {
        return 0;
    }
    guarded(OnPanic::End, || {
        let held = handles::with_mut(handle, |value| match value {
            Handle::UdpPacket(held) => Some(held.retain()),
            _ => None,
        })
        .ok()
        .flatten()
        .flatten();
        match held {
            Some(true) => 0,
            Some(false) => crate::arc_abi::abort_retain_overflow(),
            None => 1,
        }
    })
}

/// One binding fewer holds the packet `handle`; the last one frees it. 1 when
/// it is unknown.
#[allow(unsafe_code)] // C ABI export.
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_net_udp_packet_release(handle: i64) -> i32 {
    if handle == NO_PACKET {
        return 0;
    }
    guarded(OnPanic::End, || {
        let last = handles::with_mut(handle, |value| match value {
            Handle::UdpPacket(held) => Some(held.release()),
            _ => None,
        })
        .ok()
        .flatten()
        .flatten();
        if last == Some(true) {
            drop(handles::remove(handle));
        }
        i32::from(last.is_none())
    })
}

/// `HOST.Net.UDPPacket.Size` (-1 for an unknown packet handle).
#[allow(unsafe_code)] // C ABI export.
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_net_udp_packet_size(handle: i64) -> i32 {
    guarded(OnPanic::End, || {
        with_packet(handle, |packet| {
            i32::try_from(packet.bytes().len()).unwrap_or(i32::MAX)
        })
        .unwrap_or(-1)
    })
}

/// `HOST.Net.UDPPacket.WasTruncated` (-1 for an unknown packet handle).
#[allow(unsafe_code)] // C ABI export.
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_net_udp_packet_truncated(handle: i64) -> i32 {
    guarded(OnPanic::End, || {
        with_packet(handle, |packet| i32::from(packet.truncated())).unwrap_or(-1)
    })
}

/// `HOST.Net.UDPPacket.CopyTo`: copies at most `length` bytes, as the
/// interpreter does; `out_copied` receives the count.
#[allow(unsafe_code)] // C ABI export.
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_net_udp_packet_copy_to(
    handle: i64,
    buffer: *mut u8,
    length: i32,
    out_copied: *mut i32,
) -> i32 {
    guarded(OnPanic::Fail("member.udp.packet_copy_to", 1), || {
        const OPERATION: &str = bn_catalog::modules::OPERATION_NET_UDP_PACKET_COPY_TO;
        write_out(out_copied, 0);
        let result = with_packet(handle, |packet| {
            let count = packet
                .bytes()
                .len()
                .min(usize::try_from(length).unwrap_or(0));
            if count > 0 && !buffer.is_null() {
                // SAFETY: emitted code passes a live buffer of at least `length`
                // bytes, and `count <= length`.
                unsafe { std::slice::from_raw_parts_mut(buffer, count) }
                    .copy_from_slice(&packet.bytes()[..count]);
            }
            count
        })
        .ok_or_else(|| NetError::new(OPERATION, "copy the datagram", Failure::Closed));
        status(result.map(|count| write_out(out_copied, i32::try_from(count).unwrap_or(i32::MAX))))
    })
}

/// `HOST.Net.UDPPacket.Source`.
#[allow(unsafe_code)] // C ABI export.
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_net_udp_packet_source(
    handle: i64,
    out_address: *mut *mut c_char,
    out_port: *mut i32,
) -> i32 {
    guarded(OnPanic::Fail("member.udp.packet_source", 1), || {
        let result = with_packet(handle, net::UdpPacket::source).ok_or_else(|| {
            NetError::new(
                bn_catalog::modules::OPERATION_NET_UDP_PACKET_SOURCE,
                "read the datagram's source",
                Failure::Closed,
            )
        });
        status(result.map(|endpoint| write_endpoint(endpoint, out_address, out_port)))
    })
}

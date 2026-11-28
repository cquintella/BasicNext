// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! `HOST.Net` core shared by the interpreter (`bn_host_net`) and compiled
//! binaries (`bn_rt` `net_abi`): address/endpoint types, bounded
//! resolve/reverse, ICMP ping, trusted-path ARP/NDP neighbor lookup, sockets.
//! Moved out of `bn_rt` so external networking libraries can share it.

#![allow(
    clippy::panic,
    clippy::expect_used,
    clippy::string_slice,
    clippy::let_underscore_must_use,
    clippy::allow_attributes_without_reason,
    unreachable_pub,
    reason = "DEC-55 tier 3"
)]

mod addressing;
mod cidr;
pub mod error;
mod icmp;
mod lookup;
mod lookup_pool;
mod neighbor;
mod reverse;
mod socket;
mod tcp;
mod udp;

pub use socket::{
    QuotaExceeded, SocketPermit, TcpListener, TcpStream, UdpPacket, UdpSocket, is_quota_error,
    local_socket_count, release_local_socket, set_quota_hooks, try_acquire_local_socket,
};
pub use tcp::{
    listener_endpoint, quota_exceeded, tcp_accept, tcp_connect, tcp_endpoint, tcp_listen, tcp_read,
    tcp_set_timeouts, tcp_shutdown, tcp_write,
};
pub use udp::{datagram_max, udp_bind, udp_local_endpoint, udp_receive, udp_send_to};

static SOCKET_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[doc(hidden)]
pub fn socket_test_lock() -> std::sync::MutexGuard<'static, ()> {
    SOCKET_TEST_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

use std::{net::IpAddr, str::FromStr};

pub use addressing::{parse_address, parse_cidr};
pub use cidr::Cidr;
pub use icmp::{PingError, PingReply, ping};
pub use lookup::{address_index, neighbor_of, ping_address, resolve_host, reverse_lookup};
pub use lookup_pool::{LOOKUP_WORKERS, LOOKUPS_IN_FLIGHT_MAX, LookupPool, Refusal};
pub use neighbor::{NeighborError, neighbor};
pub use reverse::{ReverseError, reverse_timeout};

pub const OP_ADDRESS_PARSE: &str = bn_catalog::net::MEMBER_ADDRESS_PARSE;
pub const OP_ADDRESS_TO_STRING: &str = bn_catalog::net::MEMBER_ADDRESS_TO_STRING;
pub const OP_ADDRESSES_COUNT: &str = bn_catalog::net::MEMBER_ADDRESSES_COUNT;
pub const OP_ADDRESSES_GET: &str = bn_catalog::net::MEMBER_ADDRESSES_GET;
pub const OP_CIDR_CONTAINS: &str = bn_catalog::net::MEMBER_CIDR_CONTAINS;
pub const OP_CIDR_NETWORK: &str = bn_catalog::net::MEMBER_CIDR_NETWORK;
pub const OP_CIDR_PARSE: &str = bn_catalog::net::MEMBER_CIDR_PARSE;
pub const OP_CIDR_PREFIX_LENGTH: &str = bn_catalog::net::MEMBER_CIDR_PREFIX_LENGTH;
pub const OP_ENDPOINT_ADDRESS: &str = bn_catalog::net::MEMBER_ENDPOINT_ADDRESS;
pub const OP_ENDPOINT_CREATE: &str = bn_catalog::net::MEMBER_ENDPOINT_CREATE;
pub const OP_ENDPOINT_PORT: &str = bn_catalog::net::MEMBER_ENDPOINT_PORT;
pub const OP_PING_REPLY_ADDRESS: &str = bn_catalog::net::MEMBER_PING_REPLY_ADDRESS;
pub const OP_PING_REPLY_RTT_US: &str = bn_catalog::net::MEMBER_PING_REPLY_ROUND_TRIP_MICROSECONDS;
pub const OP_TCP_LISTENER_ACCEPT: &str = bn_catalog::net::MEMBER_TCP_LISTENER_ACCEPT;
pub const OP_TCP_LISTENER_CLOSE: &str = bn_catalog::net::MEMBER_TCP_LISTENER_CLOSE;
pub const OP_TCP_LISTENER_LOCAL_ENDPOINT: &str =
    bn_catalog::net::MEMBER_TCP_LISTENER_LOCAL_ENDPOINT;
pub const OP_TCP_STREAM_CLOSE: &str = bn_catalog::net::MEMBER_TCP_STREAM_CLOSE;
pub const OP_TCP_STREAM_LOCAL_ENDPOINT: &str = bn_catalog::net::MEMBER_TCP_STREAM_LOCAL_ENDPOINT;
pub const OP_TCP_STREAM_READ: &str = bn_catalog::net::MEMBER_TCP_STREAM_READ;
pub const OP_TCP_STREAM_REMOTE_ENDPOINT: &str = bn_catalog::net::MEMBER_TCP_STREAM_REMOTE_ENDPOINT;
pub const OP_TCP_STREAM_SET_TIMEOUTS: &str = bn_catalog::net::MEMBER_TCP_SET_TIMEOUTS;
pub const OP_TCP_STREAM_SHUTDOWN_READ: &str = bn_catalog::net::MEMBER_TCP_SHUTDOWN_READ;
pub const OP_TCP_STREAM_SHUTDOWN_WRITE: &str = bn_catalog::net::MEMBER_TCP_SHUTDOWN_WRITE;
pub const OP_TCP_STREAM_WRITE: &str = bn_catalog::net::MEMBER_TCP_STREAM_WRITE;
pub const OP_UDP_PACKET_COPY_TO: &str = bn_catalog::net::MEMBER_UDP_PACKET_COPY_TO;
pub const OP_UDP_PACKET_SIZE: &str = bn_catalog::net::MEMBER_UDP_PACKET_SIZE;
pub const OP_UDP_PACKET_SOURCE: &str = bn_catalog::net::MEMBER_UDP_PACKET_SOURCE;
pub const OP_UDP_PACKET_WAS_TRUNCATED: &str = bn_catalog::net::MEMBER_UDP_PACKET_WAS_TRUNCATED;
pub const OP_UDP_SOCKET_CLOSE: &str = bn_catalog::net::MEMBER_UDP_SOCKET_CLOSE;
pub const OP_UDP_SOCKET_LOCAL_ENDPOINT: &str = bn_catalog::net::MEMBER_UDP_SOCKET_LOCAL_ENDPOINT;
pub const OP_UDP_SOCKET_RECEIVE: &str = bn_catalog::net::MEMBER_UDP_SOCKET_RECEIVE;
pub const OP_UDP_SOCKET_SEND_TO: &str = bn_catalog::net::MEMBER_UDP_SOCKET_SEND_TO;
pub const ERR_DATAGRAM_EXCEEDS_BUFFER: &str = bn_catalog::net::BUFFER_DATAGRAM_EXCEEDS;
pub const ERR_WRITE_EXCEEDS_BUFFER: &str = bn_catalog::net::BUFFER_WRITE_EXCEEDS;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub struct Endpoint {
    address: Address,
    port: u16,
}

impl std::fmt::Display for Endpoint {
    /// `127.0.0.1:80`, `[::1]:80`.
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::net::SocketAddr::new(self.address.as_std(), self.port).fmt(formatter)
    }
}

impl Endpoint {
    #[must_use]
    pub const fn new(address: Address, port: u16) -> Self {
        Self { address, port }
    }

    #[must_use]
    pub const fn address(self) -> Address {
        self.address
    }

    #[must_use]
    pub const fn port(self) -> u16 {
        self.port
    }
}

/// Opaque compiled-runtime result for HOST.Net.Resolve.
///
/// The LLVM ABI owns this allocation until `bn_rt_net_addresses_free` is called.
#[derive(Debug)]
pub struct AddressesHandle {
    values: Vec<Address>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub struct Address(IpAddr);

impl Address {
    /// Parses a strict IPv4 or IPv6 address.
    ///
    /// # Errors
    ///
    /// Returns the parser error when `text` is not an address.
    pub fn parse(text: &str) -> Result<Self, std::net::AddrParseError> {
        text.parse().map(Self)
    }

    #[must_use]
    pub(crate) const fn from_ip(address: IpAddr) -> Self {
        Self(address)
    }

    #[must_use]
    pub const fn as_std(self) -> IpAddr {
        self.0
    }
}

impl std::fmt::Display for Address {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(formatter)
    }
}

impl FromStr for Address {
    type Err = std::net::AddrParseError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        Self::parse(text)
    }
}

/// Resolves a host name to unique addresses, in resolver order. The port is
/// kept for resolver callers and does not change the addresses.
///
/// # Errors
///
/// `InvalidInput` for an empty name or one with a space or control character,
/// `NotFound` when the name has no address, or the resolver's failure.
pub fn resolve(host: &str, _port: u16, maximum: usize) -> std::io::Result<Vec<Address>> {
    if host.is_empty()
        || host.len() > 253
        || host
            .chars()
            .any(|character| character.is_whitespace() || character.is_control())
    {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            bn_catalog::text("net", "resolve.host_name.cause"),
        ));
    }
    if maximum == 0 {
        return Ok(Vec::new());
    }
    // `getaddrinfo` through `dns_lookup` keeps the resolver's error kind: a
    // name without records is `NotFound`, not a generic I/O failure.
    let found =
        dns_lookup::getaddrinfo(Some(host), None, None).map_err(|error| match error.kind() {
            dns_lookup::LookupErrorKind::NoName | dns_lookup::LookupErrorKind::NoData => {
                std::io::Error::new(std::io::ErrorKind::NotFound, std::io::Error::from(error))
            }
            _ => std::io::Error::from(error),
        })?;
    let mut seen = std::collections::HashSet::new();
    let mut addresses = Vec::new();
    for entry in found {
        let address = Address(entry?.sockaddr.ip());
        if seen.insert(address) {
            addresses.push(address);
            if addresses.len() == maximum {
                break;
            }
        }
    }
    Ok(addresses)
}

/// Resolves on the shared lookup workers with a timeout; `Ok(None)` means the
/// timeout elapsed (the lookup is cancelled if it has not started, and its
/// late answer is dropped if it has).
///
/// # Errors
///
/// The OS resolution error; `QuotaExceeded` when [`LOOKUPS_IN_FLIGHT_MAX`]
/// lookups are already in flight, `Other` when the lookup died.
pub fn resolve_timeout(
    host: &str,
    port: u16,
    maximum: usize,
    timeout: std::time::Duration,
) -> std::io::Result<Option<Vec<Address>>> {
    let pool = LookupPool::global().map_err(|refusal| refusal_error(&refusal))?;
    resolve_timeout_in(pool, host, port, maximum, timeout)
}

/// [`resolve_timeout`] on a given pool.
fn resolve_timeout_in(
    pool: &LookupPool,
    host: &str,
    port: u16,
    maximum: usize,
    timeout: std::time::Duration,
) -> std::io::Result<Option<Vec<Address>>> {
    let host = host.to_owned();
    match pool.run(timeout, move || resolve(&host, port, maximum)) {
        Ok(Some(result)) => result.map(Some),
        Ok(None) => Ok(None),
        Err(Refusal::Full { .. }) => Err(std::io::Error::from(std::io::ErrorKind::QuotaExceeded)),
        Err(refusal @ (Refusal::Lost | Refusal::Unavailable)) => Err(refusal_error(&refusal)),
    }
}

/// The I/O error a refused lookup reports.
fn refusal_error(refusal: &Refusal) -> std::io::Error {
    match refusal {
        Refusal::Full { .. } => std::io::Error::from(std::io::ErrorKind::QuotaExceeded),
        Refusal::Lost => {
            std::io::Error::other(bn_catalog::text("net", "resolve.worker_lost.cause"))
        }
        Refusal::Unavailable => {
            std::io::Error::other(bn_catalog::text("net", "resolve.workers_unavailable.cause"))
        }
    }
}

impl AddressesHandle {
    /// Resolves at most `maximum` unique addresses.
    ///
    /// # Errors
    ///
    /// Returns the operating-system resolver error.
    pub fn resolve(host: &str, port: u16, maximum: usize) -> std::io::Result<Self> {
        Ok(Self {
            values: resolve(host, port, maximum)?,
        })
    }

    /// Resolves at most `maximum` addresses before the timeout expires.
    ///
    /// # Errors
    ///
    /// Returns the resolver error; `Ok(None)` indicates timeout.
    pub fn resolve_timeout(
        host: &str,
        port: u16,
        maximum: usize,
        timeout: std::time::Duration,
    ) -> std::io::Result<Option<Self>> {
        Ok(resolve_timeout(host, port, maximum, timeout)?.map(|values| Self { values }))
    }

    /// A collection of already resolved addresses.
    #[must_use]
    pub const fn from_addresses(values: Vec<Address>) -> Self {
        Self { values }
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.values.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.values.is_empty()
    }

    #[must_use]
    pub fn get(&self, index: usize) -> Option<Address> {
        self.values.get(index).copied()
    }
}

#[cfg(test)]
mod tests {
    use super::{AddressesHandle, LookupPool, resolve_timeout_in};
    use std::time::Duration;

    #[test]
    fn resolve_handle_honors_zero_bound_without_network_access() {
        let handle = AddressesHandle::resolve("invalid.invalid", 80, 0)
            .expect("zero bound must not resolve");
        assert!(handle.is_empty());
        assert_eq!(handle.len(), 0);
        assert_eq!(handle.get(0), None);
    }

    #[test]
    fn a_full_pool_is_a_quota_error_not_a_thread() {
        let pool = LookupPool::new(1, 0).expect("start the pool");
        let error = resolve_timeout_in(&pool, "localhost", 0, 1, Duration::from_millis(1))
            .expect_err("no place in the pool");
        assert_eq!(error.kind(), std::io::ErrorKind::QuotaExceeded);
        for (constant, key) in [
            (super::OP_ADDRESS_PARSE, "member.address.parse"),
            (super::OP_ADDRESS_TO_STRING, "member.address.to_string"),
            (super::OP_ADDRESSES_COUNT, "member.addresses.count"),
            (super::OP_ADDRESSES_GET, "member.addresses.get"),
            (super::OP_CIDR_CONTAINS, "member.cidr.contains"),
            (super::OP_CIDR_NETWORK, "member.cidr.network"),
            (super::OP_CIDR_PARSE, "member.cidr.parse"),
            (super::OP_CIDR_PREFIX_LENGTH, "member.cidr.prefix_length"),
            (super::OP_ENDPOINT_ADDRESS, "member.endpoint.address"),
            (super::OP_ENDPOINT_CREATE, "member.endpoint.create"),
            (super::OP_ENDPOINT_PORT, "member.endpoint.port"),
            (super::OP_PING_REPLY_ADDRESS, "member.ping_reply.address"),
            (
                super::OP_PING_REPLY_RTT_US,
                "member.ping_reply.round_trip_microseconds",
            ),
            (super::OP_TCP_LISTENER_ACCEPT, "member.tcp.listener_accept"),
            (super::OP_TCP_LISTENER_CLOSE, "member.tcp.listener_close"),
            (
                super::OP_TCP_LISTENER_LOCAL_ENDPOINT,
                "member.tcp.listener_local_endpoint",
            ),
            (super::OP_TCP_STREAM_CLOSE, "member.tcp.stream_close"),
            (
                super::OP_TCP_STREAM_LOCAL_ENDPOINT,
                "member.tcp.stream_local_endpoint",
            ),
            (super::OP_TCP_STREAM_READ, "member.tcp.stream_read"),
            (
                super::OP_TCP_STREAM_REMOTE_ENDPOINT,
                "member.tcp.stream_remote_endpoint",
            ),
            (super::OP_TCP_STREAM_SET_TIMEOUTS, "member.tcp.set_timeouts"),
            (
                super::OP_TCP_STREAM_SHUTDOWN_READ,
                "member.tcp.shutdown_read",
            ),
            (
                super::OP_TCP_STREAM_SHUTDOWN_WRITE,
                "member.tcp.shutdown_write",
            ),
            (super::OP_TCP_STREAM_WRITE, "member.tcp.stream_write"),
            (super::OP_UDP_PACKET_COPY_TO, "member.udp.packet_copy_to"),
            (super::OP_UDP_PACKET_SIZE, "member.udp.packet_size"),
            (super::OP_UDP_PACKET_SOURCE, "member.udp.packet_source"),
            (
                super::OP_UDP_PACKET_WAS_TRUNCATED,
                "member.udp.packet_was_truncated",
            ),
            (super::OP_UDP_SOCKET_CLOSE, "member.udp.socket_close"),
            (
                super::OP_UDP_SOCKET_LOCAL_ENDPOINT,
                "member.udp.socket_local_endpoint",
            ),
            (super::OP_UDP_SOCKET_RECEIVE, "member.udp.socket_receive"),
            (super::OP_UDP_SOCKET_SEND_TO, "member.udp.socket_send_to"),
            (
                super::ERR_DATAGRAM_EXCEEDS_BUFFER,
                "buffer.datagram_exceeds",
            ),
            (super::ERR_WRITE_EXCEEDS_BUFFER, "buffer.write_exceeds"),
        ] {
            assert_eq!(constant, bn_catalog::text("net", key));
        }
    }
}

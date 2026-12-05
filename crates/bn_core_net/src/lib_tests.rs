use super::{AddressesHandle, LookupPool, resolve_timeout_in};
use std::time::Duration;

#[test]
fn resolve_handle_honors_zero_bound_without_network_access() {
    let handle =
        AddressesHandle::resolve("invalid.invalid", 80, 0).expect("zero bound must not resolve");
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

use super::{SocketPermit, UdpSocket};
use crate::{Address, Endpoint};
use std::time::Duration;

fn loopback_socket() -> UdpSocket {
    let socket = UdpSocket::bind(Endpoint::new(
        Address::parse("127.0.0.1").expect("loopback"),
        0,
    ))
    .expect("bind loopback");
    socket
        .set_read_timeout(Some(Duration::from_secs(5)))
        .expect("timeout");
    socket
}

/// One datagram of `length` bytes (`7`s) from a second socket to `target`.
fn send_datagram(target: &UdpSocket, length: usize) {
    let sender = loopback_socket();
    let to = target.local_endpoint().expect("local endpoint");
    assert_eq!(
        sender.send_to(to, &vec![7_u8; length]).expect("send"),
        length
    );
}

/// Truncation is exact whatever the datagram size: the buffer the socket
/// reads into holds any UDP payload, because Windows fails a receive into
/// a smaller buffer and loses the source, and Unix drops the excess
/// silently. The packet keeps `maximum` bytes and says it was cut.
#[test]
fn a_datagram_larger_than_the_request_is_cut_and_flagged() {
    let _lock = super::socket_test_lock();
    let socket = loopback_socket();
    // 8 000 bytes: above any request here, below the loopback send limit of
    // macOS (about 9 KB by default).
    for (length, maximum) in [(100, 1), (100, 99), (8_000, 10)] {
        send_datagram(&socket, length);
        let packet = socket.receive(maximum).expect("receive");
        assert_eq!(
            packet.bytes().len(),
            maximum,
            "{length} bytes, maximum {maximum}"
        );
        assert!(packet.truncated(), "{length} bytes, maximum {maximum}");
    }
}

#[test]
fn a_datagram_that_fits_is_whole_and_not_flagged() {
    let _lock = super::socket_test_lock();
    let socket = loopback_socket();
    for (length, maximum) in [(1, 1), (100, 100), (100, 4096)] {
        send_datagram(&socket, length);
        let packet = socket.receive(maximum).expect("receive");
        assert_eq!(packet.bytes().len(), length);
        assert!(!packet.truncated());
    }
}

/// The socket does not keep one datagram's bytes for the next receive.
#[test]
fn consecutive_datagrams_do_not_leak_into_each_other() {
    let _lock = super::socket_test_lock();
    let socket = loopback_socket();
    send_datagram(&socket, 50);
    assert_eq!(socket.receive(64).expect("first").bytes(), &[7_u8; 50][..]);
    let sender = loopback_socket();
    let to = socket.local_endpoint().expect("local endpoint");
    sender.send_to(to, &[1, 2, 3]).expect("send");
    assert_eq!(socket.receive(64).expect("second").bytes(), &[1, 2, 3][..]);
}

#[test]
fn socket_quota_is_enforced_across_process_and_released_on_drop() {
    let _lock = super::socket_test_lock();
    let max = bn_limits::net_limits().socket_handles_max;
    let mut sockets = Vec::new();
    while SocketPermit::active_count() < max {
        sockets.push(loopback_socket());
    }
    // One more socket must exceed the process quota.
    let overflow = UdpSocket::bind(Endpoint::new(
        Address::parse("127.0.0.1").expect("loopback"),
        0,
    ));
    assert!(
        overflow.is_err(),
        "socket bind beyond quota ({max}) must fail"
    );
    let error = overflow.unwrap_err();
    assert!(
        super::is_quota_error(&error),
        "error must be quota error, got: {error:?}"
    );

    // Dropping one socket allows another to be bound.
    drop(sockets.pop());
    let replacement = UdpSocket::bind(Endpoint::new(
        Address::parse("127.0.0.1").expect("loopback"),
        0,
    ));
    assert!(
        replacement.is_ok(),
        "binding must succeed after releasing a socket"
    );
}

#[test]
fn into_std_returns_socket_and_permit_without_releasing_quota() {
    let _lock = super::socket_test_lock();
    let listener = super::TcpListener::bind(Endpoint::new(
        Address::parse("127.0.0.1").expect("loopback"),
        0,
    ))
    .expect("bind listener");
    let endpoint = listener.local_endpoint().expect("local endpoint");
    let stream = super::TcpStream::connect(endpoint, Duration::from_secs(1)).expect("connect");
    let before_count = SocketPermit::active_count();
    let (_std_stream, permit) = stream.into_std();
    assert_eq!(
        SocketPermit::active_count(),
        before_count,
        "into_std must not release the socket quota"
    );
    drop(permit);
    assert_eq!(
        SocketPermit::active_count(),
        before_count - 1,
        "dropping permit releases the socket quota"
    );
}

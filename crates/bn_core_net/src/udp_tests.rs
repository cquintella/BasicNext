use super::{datagram_max, udp_bind, udp_receive, udp_send_to};
use crate::{Address, Endpoint};
use bn_types::error_codes::net;

#[test]
fn udp_errors_carry_portable_codes() {
    let _lock = crate::socket::socket_test_lock();
    let loopback = Address::parse("127.0.0.1").unwrap();
    let socket = udp_bind(Endpoint::new(loopback, 0)).unwrap();
    let taken = socket.local_endpoint().unwrap();
    assert_eq!(udp_bind(taken).unwrap_err().code(), net::ADDRESS_IN_USE);
    let error = udp_receive(Some(&socket), 16, 1).unwrap_err();
    assert_eq!(error.code(), net::TIMEOUT);
    assert_eq!(error.operation(), "HOST.Net.UDPSocket.Receive");
    let error = udp_receive(Some(&socket), 0, 100).unwrap_err();
    assert_eq!(error.code(), net::INVALID_ARGUMENT);
    assert_eq!(error.cause(), "a receive takes at least 1 byte; got 0");
    let error = udp_receive(Some(&socket), 16, 0).unwrap_err();
    assert_eq!(error.code(), net::INVALID_ARGUMENT);
    let oversized = vec![0; datagram_max() + 1];
    let error = udp_send_to(Some(&socket), taken, &oversized).unwrap_err();
    assert_eq!(error.code(), net::INVALID_ARGUMENT);
    let broadcast = Endpoint::new(Address::parse("255.255.255.255").unwrap(), 9);
    let error = udp_send_to(Some(&socket), broadcast, b"x").unwrap_err();
    assert_eq!(error.code(), net::PERMISSION_DENIED);
    let error = udp_receive(None, 16, 100).unwrap_err();
    assert_eq!(error.code(), net::CLOSED);
    assert_eq!(error.cause(), "it was closed by Close");
}

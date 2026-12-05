use super::{tcp_connect, tcp_listen, tcp_read};
use crate::{Address, Endpoint};
use bn_types::error_codes::net;

#[test]
fn tcp_errors_carry_portable_codes() {
    let _lock = crate::socket::socket_test_lock();
    let loopback = Address::parse("127.0.0.1").unwrap();
    let listeners = tcp_listen(&[Endpoint::new(loopback, 0)], 8).unwrap();
    let taken = listeners[0].local_endpoint().unwrap();
    let error = tcp_listen(&[taken], 8).unwrap_err();
    assert_eq!(error.code(), net::ADDRESS_IN_USE);
    assert_eq!(error.message(), format!("cannot listen on {taken}"));
    let error = tcp_listen(&[taken], 0).unwrap_err();
    assert_eq!(error.cause(), "the backlog must be within 1..128; got 0");
    drop(listeners);
    // Windows reports a loopback refusal only after ~2 s of SYN retries.
    let error = tcp_connect(taken, 10_000).unwrap_err();
    assert_eq!(error.code(), net::CONNECTION_REFUSED);
    assert_eq!(error.operation(), "HOST.Net.TCPConnect");
    let error = tcp_read(None, &mut [0; 4]).unwrap_err();
    assert_eq!(error.code(), net::CLOSED);
    assert_eq!(error.cause(), "it was closed by Close");
}

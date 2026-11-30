use super::{Failure, NetError};
use bn_types::error_codes::net;
use std::io;

#[test]
fn io_kinds_map_to_portable_codes() {
    let connect = |kind| {
        NetError::new(
            "HOST.Net.TCPConnect",
            "connect to 127.0.0.1:9",
            Failure::Io(io::Error::from(kind)),
        )
    };
    assert_eq!(
        connect(io::ErrorKind::ConnectionRefused).code(),
        net::CONNECTION_REFUSED
    );
    assert_eq!(connect(io::ErrorKind::TimedOut).code(), net::TIMEOUT);
    assert_eq!(
        connect(io::ErrorKind::AddrInUse).code(),
        net::ADDRESS_IN_USE
    );
    assert_eq!(
        connect(io::ErrorKind::ConnectionReset).code(),
        net::CONNECTION_CLOSED
    );
    assert_eq!(connect(io::ErrorKind::Other).code(), net::IO_FAILED);
    let error = NetError::new(
        "HOST.Net.TCPConnect",
        "connect to 127.0.0.1:9",
        Failure::InvalidArgument("the timeout must be within 1..60000 ms; got 0".into()),
    );
    assert_eq!(error.code(), net::INVALID_ARGUMENT);
    assert_eq!(error.message(), "cannot connect to 127.0.0.1:9");
    assert_eq!(
        error.cause(),
        "the timeout must be within 1..60000 ms; got 0"
    );
}

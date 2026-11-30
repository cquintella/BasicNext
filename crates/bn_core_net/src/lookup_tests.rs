use super::{ping_address, resolve_host};
use crate::Address;
use bn_types::error_codes::net;

#[test]
fn timeouts_outside_the_bound_are_invalid_arguments() {
    let address = Address::parse("127.0.0.1").unwrap();
    let error = ping_address(address, 0).unwrap_err();
    assert_eq!(error.code(), net::INVALID_ARGUMENT);
    assert_eq!(error.message(), "cannot ping 127.0.0.1");
    assert_eq!(
        error.cause(),
        "the timeout must be within 1..60000 ms; got 0"
    );
    let error = resolve_host("localhost", 60_001, 4).unwrap_err();
    assert_eq!(error.operation(), "HOST.Net.Resolve");
    assert_eq!(error.message(), "cannot resolve \"localhost\"");
}

/// A name without records is `NOT_FOUND` and a malformed name is
/// `INVALID_ARGUMENT`, not a generic I/O failure. `.invalid` never exists
/// (RFC 6761 §6.4): the resolver answers without public DNS.
#[test]
fn resolution_failures_have_their_own_codes() {
    let missing = resolve_host("nonexistent.invalid", 5_000, 4).unwrap_err();
    assert_eq!(missing.code(), net::NOT_FOUND, "{}", missing.cause());
    for name in ["", "bad host", "tab\tname"] {
        let error = resolve_host(name, 5_000, 4).unwrap_err();
        assert_eq!(error.code(), net::INVALID_ARGUMENT, "{name:?}");
    }
    let local = resolve_host("127.0.0.1", 5_000, 4).unwrap();
    assert_eq!(local.len(), 1);
}

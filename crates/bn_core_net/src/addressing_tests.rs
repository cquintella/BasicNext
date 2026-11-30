use super::{parse_address, parse_cidr};
use bn_types::error_codes::net;

#[test]
fn parse_errors_name_the_text_and_the_rule() {
    let error = parse_address("10.0.0.300").unwrap_err();
    assert_eq!(error.code(), net::INVALID_ARGUMENT);
    assert_eq!(error.operation(), "HOST.Net.Address.Parse");
    assert_eq!(
        error.message(),
        "cannot parse \"10.0.0.300\" as an IP address"
    );
    let error = parse_cidr("10.0.0.1/33").unwrap_err();
    assert_eq!(
        error.cause(),
        "the prefix length is wider than the 32 bits of the address"
    );
    assert!(parse_address("::ffff:127.0.0.1").unwrap().is_loopback());
    assert!(parse_address("fd00::1").unwrap().is_private());
}

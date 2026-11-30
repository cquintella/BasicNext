use super::Cidr;

#[test]
fn the_prefix_is_plain_decimal_and_the_address_is_the_network() {
    for accepted in [
        "10.0.0.0/8",
        "0.0.0.0/0",
        "192.168.1.0/24",
        "2001:db8::/32",
        "::/0",
    ] {
        assert!(Cidr::parse(accepted).is_ok(), "{accepted}");
    }
    for refused in [
        "10.0.0.0/08",
        "10.0.0.0/008",
        "10.0.0.0/+8",
        "10.0.0.0/ 8",
        "10.0.0.0/8 ",
        "10.0.0.0/",
        "10.0.0.0/00",
        "2001:db8::/032",
        "10.0.0.1/8",
        "192.168.1.9/24",
        "2001:db8::1/64",
        "10.0.0.0/33",
    ] {
        assert!(Cidr::parse(refused).is_err(), "{refused}");
    }
    assert_eq!(
        Cidr::parse("10.0.0.1/8"),
        Err(bn_catalog::text("net", "cidr.host_bits"))
    );
}

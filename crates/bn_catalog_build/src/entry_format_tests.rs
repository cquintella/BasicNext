use super::{const_name, escape, parse, unescape};

#[test]
fn escape_and_unescape_are_inverse_at_the_edges_and_inside() {
    for value in [
        "plain",
        "  two leading",
        "trailing ",
        "a\nb\tc\\d\re",
        "CONFIG_INVALID: ",
        " ",
        "",
    ] {
        assert_eq!(unescape(&escape(value)).as_deref(), Ok(value), "{value:?}");
    }
    assert_eq!(escape("x "), "x\\s");
}

#[test]
fn parse_skips_comments_and_rejects_unknown_escapes() {
    let entries = parse("# c\n\na.b = x\\sy\nc-d = \\\\{e}\n").expect("parse");
    assert_eq!(
        entries,
        [("a.b", "x y".to_owned()), ("c-d", "\\{e}".to_owned())]
    );
    assert!(parse("k = \\q\n").is_err());
    assert!(parse("no separator\n").is_err());
}

#[test]
fn const_names_are_identifiers() {
    assert_eq!(const_name("cidr.host_bits"), "CIDR_HOST_BITS");
    assert_eq!(const_name("retain-overflow"), "RETAIN_OVERFLOW");
    assert_eq!(const_name("1x"), "K_1X");
}

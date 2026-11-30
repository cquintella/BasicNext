use super::typed_member_public_name;

#[test]
fn a_typed_member_names_its_public_form() {
    assert_eq!(typed_member_public_name("ABS_INT64"), Some("ABS"));
    assert_eq!(typed_member_public_name("MIN_FLOAT32"), Some("MIN"));
    assert_eq!(typed_member_public_name("Dot_BYTE"), Some("Dot"));
    assert_eq!(typed_member_public_name("MIN_INT64_VECTOR"), Some("MIN"));
    assert_eq!(typed_member_public_name("MAX_FLOAT32_VECTOR"), Some("MAX"));
}

#[test]
fn any_other_name_is_not_typed() {
    for name in [
        "ABS",
        "ABS_INTEGER",
        "ABS_FLOAT",
        "_INT64",
        "ABS_STRING",
        "StudentTPvalue",
        "MIN_VECTOR",
        "MIN_STRING_VECTOR",
    ] {
        assert_eq!(typed_member_public_name(name), None, "{name}");
    }
}

use super::{typed_member_public_name, typed_member_type_word};

#[test]
fn a_typed_member_names_its_public_form() {
    assert_eq!(typed_member_public_name("ABS_INT64"), Some("ABS"));
    assert_eq!(typed_member_public_name("MIN_FLOAT32"), Some("MIN"));
    assert_eq!(typed_member_public_name("Dot_BYTE"), Some("Dot"));
    assert_eq!(typed_member_public_name("MIN_INT64_VECTOR"), Some("MIN"));
    assert_eq!(typed_member_public_name("MAX_FLOAT32_VECTOR"), Some("MAX"));
    assert_eq!(typed_member_type_word("ABS_BYTE"), Some("BYTE"));
    assert_eq!(typed_member_type_word("ABS_INT8"), Some("INT8"));
    assert_eq!(typed_member_type_word("MIN_UINT64_VECTOR"), Some("UINT64"));
    assert_eq!(
        typed_member_type_word("MAX_FLOAT32_VECTOR"),
        Some("FLOAT32")
    );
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
        assert_eq!(typed_member_type_word(name), None, "{name}");
    }
}

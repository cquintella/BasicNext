use super::{IntegerType, integer_type_name, operator_spelling};

#[test]
fn diagnostics_spell_operators_and_types_as_source_does() {
    assert_eq!(operator_spelling("Percent"), "%");
    assert_eq!(operator_spelling("DIV"), "DIV");
    assert_eq!(operator_spelling("Star"), "*");
    assert_eq!(operator_spelling("Assign"), "=");
    assert_eq!(integer_type_name(IntegerType::Int32), "INT32");
    assert_eq!(integer_type_name(IntegerType::UInt64), "UINT64");
}

#[test]
fn every_integer_type_has_the_range_of_its_width() {
    let expected = [
        (IntegerType::Byte, i128::from(u8::MIN), i128::from(u8::MAX)),
        (IntegerType::Int8, i128::from(i8::MIN), i128::from(i8::MAX)),
        (
            IntegerType::Int16,
            i128::from(i16::MIN),
            i128::from(i16::MAX),
        ),
        (
            IntegerType::Int32,
            i128::from(i32::MIN),
            i128::from(i32::MAX),
        ),
        (
            IntegerType::Int64,
            i128::from(i64::MIN),
            i128::from(i64::MAX),
        ),
        (
            IntegerType::UInt16,
            i128::from(u16::MIN),
            i128::from(u16::MAX),
        ),
        (
            IntegerType::UInt32,
            i128::from(u32::MIN),
            i128::from(u32::MAX),
        ),
        (
            IntegerType::UInt64,
            i128::from(u64::MIN),
            i128::from(u64::MAX),
        ),
    ];
    for (kind, minimum, maximum) in expected {
        assert_eq!(kind.range(), (minimum, maximum), "{kind:?}");
    }
}

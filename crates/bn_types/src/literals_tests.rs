use super::*;

fn error() -> Type {
    Type::Named("Error".into())
}

#[test]
fn default_type_wins_then_the_only_alternative_of_the_class() {
    let float32 = Type::Float(FloatType::Float32);
    let float64 = Type::Float(FloatType::Float64);
    let int32 = Type::Integer(IntegerType::Int32);
    let int64 = Type::Integer(IntegerType::Int64);
    let alternatives = [float32.clone(), float64.clone()];
    assert_eq!(
        numeric_alternative(&alternatives, NumericClass::Float),
        Some(&float64)
    );
    let alternatives = [int64.clone(), int32.clone()];
    assert_eq!(
        numeric_alternative(&alternatives, NumericClass::Integer),
        Some(&int32)
    );
    let alternatives = [int64.clone(), error()];
    assert_eq!(
        numeric_alternative(&alternatives, NumericClass::Integer),
        Some(&int64)
    );
    let alternatives = [float32.clone(), int32];
    assert_eq!(
        numeric_alternative(&alternatives, NumericClass::Float),
        Some(&float32)
    );
}

#[test]
fn ambiguous_or_missing_class_takes_no_alternative() {
    let alternatives = [
        Type::Integer(IntegerType::Int8),
        Type::Integer(IntegerType::Int16),
    ];
    assert_eq!(
        numeric_alternative(&alternatives, NumericClass::Integer),
        None
    );
    let alternatives = [Type::String, error()];
    assert_eq!(
        numeric_alternative(&alternatives, NumericClass::Float),
        None
    );
}

#[test]
fn integer_literals_parse_in_every_radix() {
    assert_eq!(super::parse_integer("42"), Some(42));
    assert_eq!(super::parse_integer("0b101"), Some(5));
    assert_eq!(super::parse_integer("0xff"), Some(255));
    assert_eq!(super::parse_integer("0x"), None);
    assert_eq!(super::parse_integer("12a"), None);
    assert_eq!(super::IntegerType::Byte.width(), 8);
    assert_eq!(super::IntegerType::UInt64.width(), 64);
}

#[test]
fn a_signed_integer_literal_reads_its_sign_then_its_base() {
    assert_eq!(parse_signed_integer("42"), Some(42));
    assert_eq!(parse_signed_integer("-42"), Some(-42));
    assert_eq!(parse_signed_integer("-0x10"), Some(-16));
    assert_eq!(parse_signed_integer("0b101"), Some(5));
    assert_eq!(
        parse_signed_integer("-9223372036854775808"),
        Some(i128::from(i64::MIN))
    );
    assert_eq!(parse_signed_integer("-"), None);
    assert_eq!(parse_signed_integer("0xZZ"), None);
}

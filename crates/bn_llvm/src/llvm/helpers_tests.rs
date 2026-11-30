use super::integer_constant;
use crate::ir::LlvmType;

#[test]
fn integer_constants_keep_the_signed_bit_pattern_without_a_cast_wrap() {
    assert_eq!(integer_constant(255, &LlvmType::I8).to_string(), "-1");
    assert_eq!(integer_constant(-129, &LlvmType::I8).to_string(), "127");
    assert_eq!(integer_constant(65_536, &LlvmType::I16).to_string(), "0");
    assert_eq!(
        integer_constant(-9_223_372_036_854_775_809, &LlvmType::I64).to_string(),
        "9223372036854775807"
    );
}

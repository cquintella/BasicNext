use super::*;

#[test]
fn primitive_types_display() {
    assert_eq!(LlvmType::Void.to_string(), "void");
    assert_eq!(LlvmType::I1.to_string(), "i1");
    assert_eq!(LlvmType::I8.to_string(), "i8");
    assert_eq!(LlvmType::I16.to_string(), "i16");
    assert_eq!(LlvmType::I32.to_string(), "i32");
    assert_eq!(LlvmType::I64.to_string(), "i64");
    assert_eq!(LlvmType::I128.to_string(), "i128");
    assert_eq!(LlvmType::Float.to_string(), "float");
    assert_eq!(LlvmType::Double.to_string(), "double");
    assert_eq!(LlvmType::Ptr.to_string(), "ptr");
}

#[test]
fn composite_types_display() {
    let arr = LlvmType::Array(10, Box::new(LlvmType::I32));
    assert_eq!(arr.to_string(), "[10 x i32]");

    let tuple = LlvmType::Struct(vec![LlvmType::I1, LlvmType::Double]);
    assert_eq!(tuple.to_string(), "{ i1, double }");

    let nested = LlvmType::Struct(vec![
        LlvmType::I1,
        LlvmType::Struct(vec![LlvmType::Ptr, LlvmType::I64]),
    ]);
    assert_eq!(nested.to_string(), "{ i1, { ptr, i64 } }");
}

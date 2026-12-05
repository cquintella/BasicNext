use super::*;

#[test]
fn register_rendering() {
    assert_eq!(LlvmOperand::reg("v1").to_string(), "%v1");
    assert_eq!(LlvmOperand::reg("%v2").to_string(), "%v2");
}

#[test]
fn global_rendering() {
    assert_eq!(LlvmOperand::global("printf").to_string(), "@printf");
    assert_eq!(LlvmOperand::global("@puts").to_string(), "@puts");
}

#[test]
fn constants_rendering() {
    assert_eq!(LlvmOperand::int(42).to_string(), "42");
    assert_eq!(LlvmOperand::int(-100).to_string(), "-100");
    assert_eq!(
        LlvmOperand::uint(18_446_744_073_709_551_615).to_string(),
        "18446744073709551615"
    );
    assert_eq!(LlvmOperand::bool(true).to_string(), "true");
    assert_eq!(LlvmOperand::bool(false).to_string(), "false");
    assert_eq!(LlvmOperand::null().to_string(), "null");
    assert_eq!(LlvmOperand::undef().to_string(), "undef");
    assert_eq!(
        LlvmOperand::zero_initializer().to_string(),
        "zeroinitializer"
    );
}

#[test]
fn float_rendering() {
    assert_eq!(LlvmOperand::float(0.0).to_string(), "0.0");
    assert_eq!(LlvmOperand::float(1.25).to_string(), "1.25");
    assert_eq!(LlvmOperand::float(10.0).to_string(), "10.0");
}

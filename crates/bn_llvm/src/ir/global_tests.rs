use super::{Linkage, LlvmGlobal};
use crate::ir::{LlvmOperand, LlvmType};

#[test]
fn globals_render_as_the_backend_wrote_them() {
    let na = LlvmGlobal::c_string(".bn_na", b"NA\0".to_vec(), true);
    assert_eq!(
        na.to_string(),
        "@.bn_na = private unnamed_addr constant [3 x i8] c\"NA\\00\""
    );
    let flag = LlvmGlobal::variable("bn_init_Box", LlvmType::I1, LlvmOperand::bool(false));
    assert_eq!(flag.to_string(), "@bn_init_Box = global i1 false");
    let eof = LlvmGlobal::string_literal(".bn_eof", "EOF", false);
    assert_eq!(
        eof.to_string(),
        "@.bn_eof = private constant { i64, i64, [4 x i8] } { i64 -1, i64 3, [4 x i8] c\"EOF\\00\" }, align 8"
    );
    let out = LlvmGlobal::external("__stdoutp", LlvmType::Ptr);
    assert_eq!(out.to_string(), "@__stdoutp = external global ptr");
    let buffer = LlvmGlobal::variable("bn_vret_f", LlvmType::I64, LlvmOperand::zero_initializer())
        .with_linkage(Linkage::Internal)
        .thread_local();
    assert_eq!(
        buffer.to_string(),
        "@bn_vret_f = internal thread_local global i64 zeroinitializer"
    );
}

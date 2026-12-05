use super::*;
use crate::ir::{instructions::LlvmInst, operands::LlvmOperand};

#[test]
fn function_definition_rendering() {
    let mut def = LlvmFunction::new_definition(
        "add",
        LlvmType::I32,
        vec![
            (LlvmType::I32, "a".to_string()),
            (LlvmType::I32, "b".to_string()),
        ],
    );
    let entry = def.add_block("entry");
    entry.push_assign(
        "res",
        LlvmInst::Binary {
            op: crate::ir::instructions::BinaryOp::Add,
            ty: LlvmType::I32,
            lhs: LlvmOperand::reg("a"),
            rhs: LlvmOperand::reg("b"),
        },
    );
    entry.terminate(LlvmInst::Ret {
        val: Some((LlvmType::I32, LlvmOperand::reg("res"))),
    });

    let expected = "\
define i32 @add(i32 %a, i32 %b) nounwind {
entry:
  %res = add i32 %a, %b
  ret i32 %res
}
";
    assert_eq!(def.to_string(), expected);
}

use super::*;
use crate::ir::{operands::LlvmOperand, types::LlvmType};

#[test]
fn basic_block_construction_and_display() {
    let mut bb = BasicBlock::new("entry");
    assert!(!bb.is_terminated());

    bb.push_assign(
        "ptr",
        LlvmInst::Alloca {
            ty: LlvmType::I32,
            align: Some(4),
            count: None,
        },
    );
    bb.push(LlvmInst::Store {
        ty: LlvmType::I32,
        val: LlvmOperand::int(10),
        ptr: LlvmOperand::reg("ptr"),
        align: Some(4),
    });
    bb.terminate(LlvmInst::Ret {
        val: Some((LlvmType::I32, LlvmOperand::int(0))),
    });

    assert!(bb.is_terminated());
    let expected = "\
entry:
  %ptr = alloca i32, align 4
  store i32 10, ptr %ptr, align 4
  ret i32 0
";
    assert_eq!(bb.to_string(), expected);
}

#[test]
fn duplicate_terminate_ignored() {
    let mut bb = BasicBlock::new("block");
    bb.terminate(LlvmInst::Unreachable);
    bb.terminate(LlvmInst::Ret { val: None });
    assert_eq!(bb.instructions.len(), 1);
    assert_eq!(bb.instructions[0].inst, LlvmInst::Unreachable);
}

use super::*;

#[test]
fn alloca_and_load_store() {
    let a = InstructionEntry::assign(
        "x",
        LlvmInst::Alloca {
            ty: LlvmType::I32,
            align: Some(4),
            count: None,
        },
    );
    assert_eq!(a.to_string(), "  %x = alloca i32, align 4");

    let ld = InstructionEntry::assign(
        "val",
        LlvmInst::Load {
            ty: LlvmType::I32,
            ptr: LlvmOperand::reg("x"),
            align: Some(4),
        },
    );
    assert_eq!(ld.to_string(), "  %val = load i32, ptr %x, align 4");

    let st = InstructionEntry::void(LlvmInst::Store {
        ty: LlvmType::I32,
        val: LlvmOperand::int(42),
        ptr: LlvmOperand::reg("x"),
        align: Some(4),
    });
    assert_eq!(st.to_string(), "  store i32 42, ptr %x, align 4");
}

#[test]
fn binary_and_compare() {
    let add = InstructionEntry::assign(
        "sum",
        LlvmInst::Binary {
            op: BinaryOp::Add,
            ty: LlvmType::I64,
            lhs: LlvmOperand::reg("a"),
            rhs: LlvmOperand::int(1),
        },
    );
    assert_eq!(add.to_string(), "  %sum = add i64 %a, 1");

    let cmp = InstructionEntry::assign(
        "cond",
        LlvmInst::ICmp {
            cond: ICmpCond::Sgt,
            ty: LlvmType::I32,
            lhs: LlvmOperand::reg("count"),
            rhs: LlvmOperand::int(0),
        },
    );
    assert_eq!(cmp.to_string(), "  %cond = icmp sgt i32 %count, 0");
}

#[test]
fn call_instruction() {
    let call = InstructionEntry::assign(
        "res",
        LlvmInst::Call {
            ret_ty: LlvmType::I32,
            func: LlvmOperand::global("bn_rt_exit"),
            args: vec![(LlvmType::I32, LlvmOperand::int(0))],
            tail: false,
            variadic: None,
        },
    );
    assert_eq!(call.to_string(), "  %res = call i32 @bn_rt_exit(i32 0)");
}

#[test]
fn aggregates_and_gep() {
    let extract = InstructionEntry::assign(
        "item",
        LlvmInst::ExtractValue {
            agg_ty: LlvmType::Struct(vec![LlvmType::I1, LlvmType::Double]),
            agg: LlvmOperand::reg("tuple"),
            indices: vec![1],
        },
    );
    assert_eq!(
        extract.to_string(),
        "  %item = extractvalue { i1, double } %tuple, 1"
    );

    let insert = InstructionEntry::assign(
        "tuple1",
        LlvmInst::InsertValue {
            agg_ty: LlvmType::Struct(vec![LlvmType::I1, LlvmType::Double]),
            agg: LlvmOperand::reg("tuple0"),
            elem_ty: LlvmType::I1,
            elem: LlvmOperand::bool(true),
            indices: vec![0],
        },
    );
    assert_eq!(
        insert.to_string(),
        "  %tuple1 = insertvalue { i1, double } %tuple0, i1 true, 0"
    );

    let gep = InstructionEntry::assign(
        "slot",
        LlvmInst::GetElementPtr {
            inbounds: true,
            elem_ty: LlvmType::I32,
            ptr: LlvmOperand::reg("base"),
            indices: vec![(LlvmType::I32, LlvmOperand::int(2))],
        },
    );
    assert_eq!(
        gep.to_string(),
        "  %slot = getelementptr inbounds i32, ptr %base, i32 2"
    );
}

#[test]
fn control_flow_instructions() {
    let br = InstructionEntry::void(LlvmInst::Br {
        dest: "loop.exit".to_string(),
    });
    assert_eq!(br.to_string(), "  br label %loop.exit");

    let cond_br = InstructionEntry::void(LlvmInst::CondBr {
        cond: LlvmOperand::reg("c"),
        true_dest: "then".to_string(),
        false_dest: "else".to_string(),
    });
    assert_eq!(cond_br.to_string(), "  br i1 %c, label %then, label %else");

    let ret = InstructionEntry::void(LlvmInst::Ret {
        val: Some((LlvmType::I32, LlvmOperand::int(0))),
    });
    assert_eq!(ret.to_string(), "  ret i32 0");
}

#[test]
fn debug_metadata_annotation() {
    let ret = InstructionEntry::void(LlvmInst::Ret {
        val: Some((LlvmType::I32, LlvmOperand::int(0))),
    })
    .with_dbg(42);
    assert_eq!(ret.to_string(), "  ret i32 0, !dbg !42");
}

use super::*;
use LlvmType::{I32, I64, Ptr};

#[test]
fn sink_renders_one_canonical_line_per_instruction() {
    let mut text = crate::ir::LlvmModule::new();
    text.assign("out1", LlvmInst::alloca(I64));
    text.emit(LlvmInst::store(
        I64,
        LlvmOperand::int(0),
        LlvmOperand::reg("out1"),
    ));
    text.assign(
        "rc1",
        LlvmInst::call(
            I32,
            "bn_rt_f",
            vec![(Ptr, LlvmOperand::reg("v3")), (I32, LlvmOperand::int(7))],
        ),
    );
    text.assign(
        "w1",
        LlvmInst::cast(CastOp::SExt, I32, LlvmOperand::reg("rc1"), I64),
    );
    text.assign(
        "p1",
        LlvmInst::extract(LlvmType::struct_of([Ptr, I32]), LlvmOperand::reg("v2"), 0),
    );
    text.assign(
        "s1",
        LlvmInst::select(
            LlvmOperand::reg("e1"),
            I64,
            LlvmOperand::reg("w1"),
            LlvmOperand::int(0),
        ),
    );
    assert_eq!(
        text.render(),
        "  %out1 = alloca i64\n  \
             store i64 0, ptr %out1\n  \
             %rc1 = call i32 @bn_rt_f(ptr %v3, i32 7)\n  \
             %w1 = sext i32 %rc1 to i64\n  \
             %p1 = extractvalue { ptr, i32 } %v2, 0\n  \
             %s1 = select i1 %e1, i64 %w1, i64 0\n"
    );
}

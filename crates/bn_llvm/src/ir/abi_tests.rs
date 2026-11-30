use super::*;

const EXEC_RUN: RuntimeFn<4> = RuntimeFn {
    name: "bn_rt_exec_run",
    ret: AbiType::I32,
    params: [AbiType::Ptr, AbiType::Ptr, AbiType::I32, AbiType::Ptr],
};

#[test]
fn signature_types_every_argument_and_renders_its_declaration() {
    let call = EXEC_RUN.call([
        LlvmOperand::reg("v0"),
        LlvmOperand::reg("args"),
        LlvmOperand::reg("argc"),
        LlvmOperand::reg("out"),
    ]);
    assert_eq!(
        call.to_string(),
        "call i32 @bn_rt_exec_run(ptr %v0, ptr %args, i32 %argc, ptr %out)"
    );
    assert_eq!(
        EXEC_RUN.declaration(),
        "declare i32 @bn_rt_exec_run(ptr, ptr, i32, ptr)"
    );
    let none: RuntimeFn<0> = RuntimeFn {
        name: "bn_rt_none",
        ret: AbiType::Void,
        params: [],
    };
    assert_eq!(none.declaration(), "declare void @bn_rt_none()");
}

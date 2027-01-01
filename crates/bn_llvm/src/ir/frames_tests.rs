use super::super::{InstSink as _, LlvmFunction, LlvmInst, LlvmModule, LlvmOperand, LlvmType};

fn function(module: &mut LlvmModule, name: &str, elements: usize, calls: &[&str]) {
    module.begin_function(LlvmFunction::new_definition(name, LlvmType::Void, vec![]));
    module.label("b0");
    let vector = LlvmType::Array(elements, Box::new(LlvmType::I32));
    module.assign("v", LlvmInst::alloca(vector));
    let callees = calls.iter().map(|name| (*name).to_owned()).collect();
    module.stack_check("over", LlvmOperand::reg("frame"), callees);
    module.end_function();
}

#[test]
fn a_check_counts_the_largest_frame_it_may_enter_even_one_emitted_later() {
    let mut module = LlvmModule::new();
    function(&mut module, "caller", 4, &["small", "large"]);
    function(&mut module, "small", 8, &["unknown"]);
    function(&mut module, "large", 1000, &[]);
    module.resolve_frames();
    let text = module.render();
    assert!(
        text.contains("@bn_rt_stack_check(ptr %frame, i64 4000)"),
        "{text}"
    );
    assert_eq!(text.matches("i64 0)").count(), 2, "{text}");
    assert_eq!(text.matches("noinline").count(), 1, "{text}");
    assert!(
        text.contains("define void @large() nounwind noinline {"),
        "{text}"
    );
}

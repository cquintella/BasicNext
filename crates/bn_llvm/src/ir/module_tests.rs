use super::LlvmModule;
use crate::ir::{ExternalSignature, InstSink as _, LlvmFunction, LlvmInst, LlvmOperand, LlvmType};

/// A slot asked for inside a loop block is reserved at the top of the
/// entry block, and a position taken before it still holds.
#[test]
fn an_entry_alloca_lands_in_the_entry_block_and_keeps_positions() {
    let mut module = LlvmModule::new();
    module.begin_function(LlvmFunction::new_definition("f", LlvmType::Void, vec![]));
    module.comment("prologue");
    module.entry_alloca("early", LlvmType::I32);
    module.label("b0");
    module.emit(LlvmInst::Br {
        dest: "loop".into(),
    });
    module.label("loop");
    let position = module.position();
    module.entry_alloca("slot", LlvmType::Ptr);
    module.emit(LlvmInst::Ret { val: None });
    let phi = LlvmInst::Phi {
        ty: LlvmType::I32,
        incoming: vec![(LlvmOperand::int(1), "b0".into())],
    };
    module.insert_assign(position, "x", phi);
    module.end_function();
    let expected = "define void @f() nounwind {\n; prologue\nb0:\n  %early = alloca i32\n  %slot = alloca ptr\n  br label %loop\nloop:\n  %x = phi i32 [ 1, %b0 ]\n  ret void\n}\n";
    assert_eq!(module.render(), expected);
}

#[test]
fn a_module_renders_what_was_emitted_and_inserts_at_a_position() {
    let mut module = LlvmModule::new();
    module.begin_function(LlvmFunction::new_definition("f", LlvmType::Void, vec![]));
    module.label("b0");
    let position = module.position();
    module.emit(LlvmInst::Ret { val: None });
    let phi = LlvmInst::Phi {
        ty: LlvmType::I32,
        incoming: vec![(LlvmOperand::int(1), "b1".into())],
    };
    module.insert_assign(position, "x", phi);
    module.end_function();
    let expected = "define void @f() nounwind {\nb0:\n  %x = phi i32 [ 1, %b1 ]\n  ret void\n}\n";
    assert_eq!(module.render(), expected);
    let typed = LlvmInst::store(LlvmType::I32, LlvmOperand::int(1), LlvmOperand::reg("s"));
    module.emit(typed);
    assert!(module.render().ends_with("  store i32 1, ptr %s\n"));
}

/// A symbol declared while a function is written goes after the module's
/// pieces, so a deferred `phi` stays at the position taken before it.
#[test]
fn a_declaration_inside_a_function_keeps_a_deferred_phi_after_its_label() {
    let mut module = LlvmModule::new();
    module.begin_function(LlvmFunction::new_definition("f", LlvmType::Void, vec![]));
    module.label("b0");
    module.label("b1");
    let position = module.position();
    let external = || ExternalSignature {
        name: "bn_test_member".into(),
        ret: LlvmType::I32,
        params: vec![LlvmType::Ptr],
        variadic: false,
    };
    module.declare_external(external());
    module.declare_external(external());
    module.emit(LlvmInst::Ret { val: None });
    let phi = LlvmInst::Phi {
        ty: LlvmType::I32,
        incoming: vec![(LlvmOperand::int(1), "b0".into())],
    };
    module.insert_assign(position, "x", phi);
    module.end_function();
    let expected = "define void @f() nounwind {\nb0:\nb1:\n  %x = phi i32 [ 1, %b0 ]\n  ret void\n}\ndeclare i32 @bn_test_member(ptr)\n";
    assert_eq!(module.render(), expected);
}

/// Every fixed-size `alloca` written through `assign` is reserved once at the
/// top of the entry block, whatever block is open when it is asked for, so a
/// slot used inside a loop cannot grow the stack per iteration.
#[test]
fn an_assigned_alloca_in_a_loop_block_lands_in_the_entry_block() {
    let mut module = LlvmModule::new();
    module.begin_function(LlvmFunction::new_definition("f", LlvmType::Void, vec![]));
    module.label("b0");
    module.emit(LlvmInst::Br {
        dest: "loop".into(),
    });
    module.label("loop");
    module.assign("slot", LlvmInst::alloca(LlvmType::I32));
    module.emit(LlvmInst::Br {
        dest: "loop".into(),
    });
    module.end_function();
    let expected = "define void @f() nounwind {\nb0:\n  %slot = alloca i32\n  br label %loop\nloop:\n  br label %loop\n}\n";
    assert_eq!(module.render(), expected);
}

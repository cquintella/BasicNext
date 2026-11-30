use super::*;
use bn_ir::binding::{BindingTable, HandleBinding};
use std::sync::Arc;

fn sample_module() -> (Module, ModuleId) {
    let mut module = Module::default();
    let web_id = ModuleId(42);
    let mut table = BindingTable {
        version: 1,
        archive: "test_lib".to_string(),
        ..Default::default()
    };
    table.handles.insert(
        "Client".to_string(),
        HandleBinding::Arc {
            destructor: "bn_rt_test_client_destroy".to_string(),
        },
    );
    module.library_bindings.insert(web_id, Arc::new(table));
    (module, web_id)
}

#[test]
fn descriptor_handle_holds_counted_library() {
    let (module, web_id) = sample_module();
    let client_ty = Type::ImportedNamed {
        module: bn_types::ModuleId(web_id.0),
        name: "Client".to_string(),
    };
    assert!(holds_counted_library(&module, &client_ty));

    let alt_ty = Type::Alternative(vec![client_ty, Type::Named("Error".to_string())]);
    assert!(holds_counted_library(&module, &alt_ty));

    let other_ty = Type::ImportedNamed {
        module: bn_types::ModuleId(web_id.0),
        name: "Unknown".to_string(),
    };
    assert!(!holds_counted_library(&module, &other_ty));
}

#[test]
fn descriptor_handle_retains_and_releases() {
    let (module, web_id) = sample_module();
    let client_ty = Type::ImportedNamed {
        module: bn_types::ModuleId(web_id.0),
        name: "Client".to_string(),
    };

    let mut text = crate::ir::LlvmModule::new();
    let mut state = crate::EmissionState::for_tests();
    let operand = LlvmOperand::reg("handle_ptr");

    assert!(emit_if_counted(
        &mut text,
        &module,
        Ownership::Retain,
        &client_ty,
        &operand,
        &mut state,
        crate::arc_ops::emit_ownership
    ));
    assert!(emit_if_counted(
        &mut text,
        &module,
        Ownership::Release,
        &client_ty,
        &operand,
        &mut state,
        crate::arc_ops::emit_ownership
    ));

    let rendered = text.to_string();
    assert!(
        rendered.contains("declare i32 @bn_rt_arc_retain(i64, i32, i32)"),
        "declares retain: {rendered}"
    );
    assert!(
        rendered.contains("declare i32 @bn_rt_arc_release(i64, i32, i32)"),
        "declares release: {rendered}"
    );
    assert!(
        rendered.contains("call i32 @bn_rt_arc_retain("),
        "calls retain: {rendered}"
    );
    assert!(
        rendered.contains("call i32 @bn_rt_arc_release("),
        "calls release: {rendered}"
    );
}

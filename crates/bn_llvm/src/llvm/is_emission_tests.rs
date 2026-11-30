use super::emit_is;
use bn_ir::ValueId;
use bn_types::{IntegerType, Type};

#[test]
fn eof_type_name_uses_the_eof_marker_for_alternative_values() {
    let mut llvm = crate::ir::LlvmModule::new();
    assert!(emit_is(
        &mut llvm,
        ValueId(2),
        ValueId(1),
        &Type::Alternative(vec![
            Type::Integer(IntegerType::Int32),
            Type::EndOfFile,
            Type::Named("Error".into()),
        ]),
        &Type::TypeName("EOF".into()),
    ));
    let llvm = llvm.render();
    assert!(llvm.contains("icmp eq ptr"));
    assert!(llvm.contains("@.bn_eof"));
}

#[test]
fn nullable_region_length_test_reads_the_stored_count() {
    let mut llvm = crate::ir::LlvmModule::new();
    let region = Type::Alternative(vec![
        Type::Pointer {
            element: Box::new(Type::Integer(IntegerType::Int32)),
            length: bn_types::PointerLength::Dynamic,
        },
        Type::Null,
    ]);
    assert!(emit_is(
        &mut llvm,
        ValueId(2),
        ValueId(1),
        &region,
        &Type::TypeName("POINTER TO INTEGER[3]".into()),
    ));
    let rendered = llvm.render();
    assert!(rendered.contains("extractvalue"), "{rendered}");
    assert!(rendered.contains("icmp eq i32"), "{rendered}");
    assert!(rendered.contains(", 3"), "{rendered}");
    assert!(rendered.contains("and i1"), "{rendered}");
}

#[test]
fn nullable_region_void_is_a_non_null_pointer() {
    let mut llvm = crate::ir::LlvmModule::new();
    let region = Type::Alternative(vec![
        Type::Pointer {
            element: Box::new(Type::Integer(IntegerType::Int32)),
            length: bn_types::PointerLength::Dynamic,
        },
        Type::Null,
    ]);
    assert!(emit_is(
        &mut llvm,
        ValueId(2),
        ValueId(1),
        &region,
        &Type::TypeName("POINTER TO VOID".into()),
    ));
    let rendered = llvm.render();
    assert!(rendered.contains("icmp ne ptr"), "{rendered}");
    assert!(
        !rendered.contains("extractvalue { ptr, i32 } %v1, 1"),
        "{rendered}"
    );
}

#[test]
fn imported_alternative_matches_only_the_names_lowering_emits() {
    let member = Type::ImportedNamed {
        module: bn_types::ModuleId(0),
        name: "Logger".into(),
    };
    assert!(crate::type_names::alternative_is(&member, "Logger"));
    assert!(crate::type_names::alternative_is(&member, "#0.Logger"));
    assert!(!crate::type_names::alternative_is(&member, "Log.Logger"));
    assert!(!crate::type_names::alternative_is(&member, "Foo.Logger"));
    assert!(!crate::type_names::alternative_is(&member, "#1.Logger"));
}

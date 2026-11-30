use super::{Callee, CalleeTable, FunctionId, validate_callees};
use crate::{
    BasicBlock, BlockId, Constant, Function, FunctionKind, Instruction, Module, ModuleId,
    Terminator, ValueId,
};
use bn_source::{Position, Revision, SourceId, Span};
use bn_types::Type;
use std::collections::{HashMap, HashSet};

fn span() -> Span {
    let position = Position {
        source_id: SourceId(1),
        revision: Revision(1),
        offset: 0,
        line: 1,
        column: 1,
    };
    Span {
        start: position,
        end: position,
    }
}

/// A function that holds one `Constant::Function` per name in `calls`.
fn function(name: &str, owner: Option<&str>, calls: &[&str]) -> Function {
    let instructions = calls
        .iter()
        .zip(0_u32..)
        .map(|(callee, index)| Instruction::Constant {
            destination: ValueId(index),
            value: Constant::Function((*callee).to_owned()),
            ty: Type::Unknown,
            span: span(),
        })
        .collect();
    Function {
        name: name.to_owned(),
        kind: FunctionKind::User,
        owner: owner.map(str::to_owned),
        asynchronous: false,
        parameters: Vec::new(),
        weak_symbols: HashSet::new(),
        return_type: Type::Unknown,
        entry: BlockId(0),
        blocks: vec![BasicBlock {
            id: BlockId(0),
            instructions,
            terminator: Terminator::Return { value: None },
        }],
        symbol_names: HashMap::new(),
        span: span(),
    }
}

fn module_with_shapes(calls: &[&str]) -> Module {
    let mut module = Module::default();
    module.class_model.add_base("Circle", "Shape");
    for class in ["Shape", "Circle"] {
        module.field_layouts.insert(
            class.to_owned(),
            crate::FieldLayout {
                owner: class.to_owned(),
                fields: Vec::new(),
                span: span(),
            },
        );
    }
    module
        .library_modules
        .insert(ModuleId(3), "BNAbiShapes".into());
    module.functions = vec![
        function("Start", None, calls),
        function("Shape.Area", Some("Shape"), &[]),
        function("Shape.Name", Some("Shape"), &[]),
        function("Circle.Area", Some("Circle"), &[]),
    ];
    module
}

#[test]
fn callee_ids_classify_every_spelling_once() {
    let module = module_with_shapes(&[
        "Shape.Area",
        "@super:Shape.Area",
        "#3.MEAN",
        "HOST.Clock.Now",
        "IShape.Perimeter",
        "ASC",
    ]);
    let table = CalleeTable::new(&module);
    assert_eq!(
        table.callee("Shape.Area"),
        Some(&Callee::Function {
            id: FunctionId(1),
            method: Some("Area".into())
        })
    );
    assert_eq!(
        table.callee("@super:Shape.Area"),
        Some(&Callee::Super(FunctionId(1)))
    );
    assert_eq!(
        table.callee("#3.MEAN"),
        Some(&Callee::Library {
            module: ModuleId(3),
            member: "MEAN".into(),
            member_id: None,
            binding: None,
        })
    );
    assert_eq!(
        table.callee("HOST.Clock.Now"),
        Some(&Callee::Host {
            capability: "Clock".into(),
            member: "Now".into()
        })
    );
    assert_eq!(
        table.callee("IShape.Perimeter"),
        Some(&Callee::Virtual {
            method: "Perimeter".into()
        })
    );
    assert_eq!(table.callee("ASC"), Some(&Callee::Builtin));
    assert_eq!(
        table.callee("Start"),
        Some(&Callee::Function {
            id: FunctionId(0),
            method: None
        }),
        "every function is callable by name, the internal calls included"
    );
}

#[test]
fn callee_ids_resolve_methods_by_the_nearest_ancestor() {
    let module = module_with_shapes(&[]);
    let table = CalleeTable::new(&module);
    assert_eq!(table.method(&module, "Circle", "Area"), Some(FunctionId(3)));
    assert_eq!(table.method(&module, "Circle", "Name"), Some(FunctionId(2)));
    assert_eq!(table.method(&module, "Shape", "Area"), Some(FunctionId(1)));
    assert_eq!(table.method(&module, "Shape", "Radius"), None);
}

#[test]
fn callee_ids_reject_an_unresolved_qualified_callee() {
    assert!(validate_callees(&module_with_shapes(&["#3.MEAN", "@super:Shape.Area"])).is_ok());
    assert!(validate_callees(&module_with_shapes(&["#x.MEAN"])).is_err());
    assert!(validate_callees(&module_with_shapes(&["#2.IShape.Area"])).is_ok());
    assert!(validate_callees(&module_with_shapes(&["@super:Shape.Missing"])).is_err());
}

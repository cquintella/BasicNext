use super::resolve_method;
use crate::{BasicBlock, BlockId, Function, FunctionKind, Module, Terminator};
use bn_source::{Position, Revision, SourceId, Span};
use bn_types::Type;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

fn test_span() -> Span {
    let position = Position {
        source_id: SourceId(1),
        revision: Revision(1),
        offset: 0,
        line: 1,
        column: 1,
    };
    Span::new(position, position)
}

fn make_test_module() -> Module {
    Module {
        source_name: None,
        functions: Vec::new(),
        field_names: Vec::new(),
        field_layouts: BTreeMap::new(),
        weak_statics: BTreeSet::new(),
        class_model: bn_types::class_model::ClassModel::default(),
        interfaces: BTreeSet::new(),
        library_modules: HashMap::new(),
        library_bindings: HashMap::new(),
        filesystem_import: None,
        host_uses: crate::HostUses::default(),
        console_import: None,
        native_without_library: None,
    }
}

fn add_fn(module: &mut Module, name: &str) {
    module.functions.push(Function {
        name: name.to_string(),
        kind: FunctionKind::User,
        owner: None,
        asynchronous: false,
        parameters: Vec::new(),
        weak_symbols: HashSet::new(),
        return_type: Type::Unknown,
        entry: BlockId(0),
        blocks: vec![BasicBlock {
            id: BlockId(0),
            instructions: Vec::new(),
            terminator: Terminator::Return { value: None },
        }],
        symbol_names: std::collections::HashMap::new(),
        jumps: std::collections::HashMap::new(),
        span: test_span(),
    });
}

#[test]
fn intermediate_override_resolves_to_mid() {
    let mut module = make_test_module();
    module.class_model.add_base("Mid", "Base");
    module.class_model.add_base("Sub", "Mid");

    add_fn(&mut module, "Base.Name");
    add_fn(&mut module, "Mid.Name");

    // Sub inherits Name from Mid (override)
    assert_eq!(resolve_method(&module, "Sub", "Name"), Some("Mid.Name"));
    assert_eq!(resolve_method(&module, "Mid", "Name"), Some("Mid.Name"));
    assert_eq!(resolve_method(&module, "Base", "Name"), Some("Base.Name"));
}

#[test]
fn qualified_names_do_not_collide() {
    let mut module = make_test_module();
    module.class_model.add_base("Dog", "Animal");
    module.class_model.add_base("#0.Dog", "#0.Animal");

    add_fn(&mut module, "Animal.Speak");
    add_fn(&mut module, "Dog.Speak");
    add_fn(&mut module, "#0.Animal.Speak");
    add_fn(&mut module, "#0.Dog.Speak");

    assert_eq!(resolve_method(&module, "Dog", "Speak"), Some("Dog.Speak"));
    assert_eq!(
        resolve_method(&module, "#0.Dog", "Speak"),
        Some("#0.Dog.Speak")
    );
}

#[test]
fn interface_targets_cover_every_implementing_class() {
    let mut module = make_test_module();
    module.class_model.add_interface("Base", "Shape");
    module.class_model.add_base("Sub", "Base");
    module.class_model.add_interface("Other", "Shape");
    for class in ["Shape", "Base", "Sub", "Other", "Unrelated"] {
        module.field_layouts.insert(
            class.to_string(),
            crate::FieldLayout {
                owner: class.to_string(),
                fields: Vec::new(),
                span: test_span(),
            },
        );
    }
    add_fn(&mut module, "Base.Name");
    add_fn(&mut module, "Other.Name");
    add_fn(&mut module, "Unrelated.Name");

    assert_eq!(
        super::dispatch_targets(&module, "Shape", "Name"),
        vec![
            ("Base", "Base.Name"),
            ("Other", "Other.Name"),
            ("Sub", "Base.Name")
        ]
    );
}

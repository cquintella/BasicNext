use super::{EmittedNameKind, classify, constructor_name};

#[test]
fn constructor_name_classifies_as_a_constructor() {
    assert_eq!(constructor_name("Counter"), "Counter.CONSTRUCTOR");
    assert_eq!(
        classify(&constructor_name("Counter")),
        Some(EmittedNameKind::Constructor)
    );
}

#[test]
fn documented_shapes_classify() {
    assert_eq!(classify("Start"), Some(EmittedNameKind::Entry));
    assert_eq!(
        classify("Counter.CONSTRUCTOR"),
        Some(EmittedNameKind::Constructor)
    );
    assert_eq!(
        classify("Counter.DESTRUCTOR"),
        Some(EmittedNameKind::Destructor)
    );
    assert_eq!(
        classify("Counter.$fields"),
        Some(EmittedNameKind::FieldInit)
    );
    assert_eq!(classify("Counter.$init"), Some(EmittedNameKind::Init));
    assert_eq!(classify("Point.$default"), Some(EmittedNameKind::Default));
    assert_eq!(classify("Counter.Inc"), Some(EmittedNameKind::User));
    assert_eq!(classify("Helper"), Some(EmittedNameKind::User));
    assert_eq!(classify("#3.Greeting.Value"), Some(EmittedNameKind::User));
    assert_eq!(classify("#3.Box.$default"), Some(EmittedNameKind::Default));
    assert_eq!(classify("@super:Animal.Speak"), Some(EmittedNameKind::User));
    assert_eq!(
        classify("@super:Animal.DESTRUCTOR"),
        Some(EmittedNameKind::Destructor)
    );
}

#[test]
fn intrinsics_are_callees_not_functions() {
    assert!(super::is_intrinsic("$for_condition"));
    assert!(!super::is_intrinsic("$for_step"));
    assert_eq!(
        classify("$for_condition"),
        None,
        "intrinsics never appear as functions"
    );
}

#[test]
fn undocumented_shapes_are_rejected() {
    for bogus in [
        "",
        ".",
        "Counter.",
        ".Inc",
        "Counter.$bogus",
        "Counter.$fields.extra",
        "#x.Name",
        "#.Name",
        "3Name",
        "Counter.Inc.Twice",
        "$bogus_intrinsic",
    ] {
        assert_eq!(classify(bogus), None, "{bogus:?} must not classify");
    }
}

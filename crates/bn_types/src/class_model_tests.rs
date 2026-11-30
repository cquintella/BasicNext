use super::ClassModel;

#[test]
fn two_level_inheritance_chain_and_ancestors() {
    let mut model = ClassModel::new();
    model.add_base("Mid", "Base");
    model.add_base("Sub", "Mid");

    assert_eq!(model.ancestors("Sub"), vec!["Sub", "Mid", "Base"]);
    assert_eq!(model.ancestors("Mid"), vec!["Mid", "Base"]);
    assert_eq!(model.ancestors("Base"), vec!["Base"]);
    assert_eq!(model.ancestors("Unrelated"), vec!["Unrelated"]);

    assert!(model.is_upcast("Sub", "Mid"));
    assert!(model.is_upcast("Sub", "Base"));
    assert!(model.is_upcast("Sub", "Sub"));
    assert!(!model.is_upcast("Base", "Sub"));
    assert!(!model.is_upcast("Mid", "Sub"));
}

#[test]
fn interface_on_base_and_interface_on_class() {
    let mut model = ClassModel::new();
    model.add_base("Mid", "Base");
    model.add_base("Sub", "Mid");
    model.add_interface("Base", "Shape");
    model.add_interface("Sub", "Drawable");

    // Interface on base is inherited by Sub
    assert!(model.is_upcast("Base", "Shape"));
    assert!(model.is_upcast("Mid", "Shape"));
    assert!(model.is_upcast("Sub", "Shape"));

    // Interface on Sub is not implemented by Base or Mid
    assert!(model.is_upcast("Sub", "Drawable"));
    assert!(!model.is_upcast("Mid", "Drawable"));
    assert!(!model.is_upcast("Base", "Drawable"));
}

#[test]
fn unrelated_class_and_cycle_guard() {
    let mut model = ClassModel::new();
    model.add_base("A", "B");
    model.add_base("B", "A"); // Cycle guard test

    assert_eq!(model.ancestors("A"), vec!["A", "B"]);
    assert!(model.is_upcast("A", "B"));
    assert!(!model.is_upcast("A", "Unrelated"));
}

#[test]
fn classes_from_other_modules_qualified() {
    let mut model = ClassModel::new();
    model.add_base("Dog", "Animal");
    model.add_base("#0.Dog", "#0.Animal");
    model.add_interface("#0.Dog", "#0.Pet");

    assert!(model.is_upcast("Dog", "Animal"));
    assert!(!model.is_upcast("Dog", "#0.Animal"));
    assert!(model.is_upcast("#0.Dog", "#0.Animal"));
    assert!(model.is_upcast("#0.Dog", "#0.Pet"));
    assert!(!model.is_upcast("Dog", "#0.Pet"));
}

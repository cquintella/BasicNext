use crate::test_support::register_outside;

/// A binary built outside the core composes its libraries: the driver
/// registers them beside its own, for every command.
#[test]
fn a_composed_library_is_registered() {
    super::compose(register_outside);
    let libraries = super::default_libraries(&[]).instantiate();
    assert!(libraries.contains_key("Outside"));
}

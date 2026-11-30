use super::*;

#[test]
fn restore_matching_code_and_length() {
    assert_eq!(check_restore(0x04, 3, 0x04, Some(3)), RestoreCheck::Ok);
    assert_eq!(check_restore(0x0A, 5, 0x0A, None), RestoreCheck::Ok);
}

#[test]
fn restore_different_code() {
    assert_eq!(
        check_restore(0x0A, 3, 0x04, Some(3)),
        RestoreCheck::TypeMismatch
    );
    assert_eq!(
        check_restore(0x01, 10, 0x02, None),
        RestoreCheck::TypeMismatch
    );
}

#[test]
fn restore_different_length() {
    assert_eq!(
        check_restore(0x04, 3, 0x04, Some(4)),
        RestoreCheck::LengthMismatch
    );
    assert_eq!(
        check_restore(0x04, 0, 0x04, Some(1)),
        RestoreCheck::LengthMismatch
    );
}

#[test]
fn restore_single_pointer() {
    assert_eq!(check_restore(0x04, 1, 0x04, Some(1)), RestoreCheck::Ok);
    assert_eq!(check_restore(0x04, 1, 0x04, None), RestoreCheck::Ok);
    assert_eq!(
        check_restore(0x04, 1, 0x04, Some(2)),
        RestoreCheck::LengthMismatch
    );
}

#[test]
fn pointer_is_reads_the_allocation() {
    assert_eq!(pointer_is_holds(0x04, 3, "POINTER TO VOID"), Some(true));
    assert_eq!(
        pointer_is_holds(0x04, 3, "POINTER TO INTEGER LeftBracket RightBracket"),
        Some(true)
    );
    assert_eq!(
        pointer_is_holds(0x04, 3, "POINTER TO INTEGER LeftBracket 3 RightBracket"),
        Some(true)
    );
    assert_eq!(
        pointer_is_holds(0x04, 3, "POINTER TO INTEGER [ 3 ]"),
        Some(true)
    );
    assert_eq!(
        pointer_is_holds(0x0A, 3, "POINTER TO INTEGER[]"),
        Some(false)
    );
    assert_eq!(pointer_is_holds(0x04, 3, "POINTER TO INTEGER"), Some(false));
    assert_eq!(pointer_is_holds(0x04, 3, "INTEGER"), None);
}

#[test]
fn imported_pointer_member_matches_the_emitted_name() {
    let member = Type::Pointer {
        element: Box::new(Type::ImportedNamed {
            module: crate::ModuleId(0),
            name: "Logger".into(),
        }),
        length: PointerLength::One,
    };
    assert!(pointer_member_matches(&member, "POINTER TO Logger"));
    assert!(pointer_member_matches(&member, "POINTER TO #0.Logger"));
    assert!(!pointer_member_matches(&member, "POINTER TO Log.Logger"));
    assert!(!pointer_member_matches(&member, "POINTER TO Foo.Logger"));
}

#[test]
fn region_element_match_ignores_length() {
    let member = Type::Pointer {
        element: Box::new(Type::Integer(crate::IntegerType::Int32)),
        length: PointerLength::Dynamic,
    };
    assert!(pointer_element_matches(&member, "POINTER TO INTEGER[3]"));
    assert!(pointer_element_matches(&member, "POINTER TO INTEGER[]"));
    assert!(pointer_element_matches(&member, "POINTER TO INTEGER[0]"));
    assert!(!pointer_member_matches(&member, "POINTER TO INTEGER[3]"));
    assert!(pointer_member_matches(&member, "POINTER TO INTEGER[]"));
    assert!(!pointer_element_matches(&member, "POINTER TO FLOAT64[]"));
    assert!(!pointer_element_matches(&member, "POINTER TO VOID"));
}

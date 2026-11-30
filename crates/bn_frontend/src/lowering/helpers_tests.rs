use bn_source::{Position, Revision, SourceId, Span};

use super::type_test_name;
use crate::ast::TypeAtom;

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

fn atom(name: &str, parts: &[&str]) -> TypeAtom {
    TypeAtom {
        name: name.into(),
        parts: parts.iter().map(|part| (*part).to_string()).collect(),
        dimensions: Vec::new(),
        span: span(),
    }
}

#[test]
fn qualified_pointer_test_keeps_pointer_to_spaced() {
    assert_eq!(
        type_test_name(&atom("POINTER", &["TO", "Log", "Dot", "Logger"])),
        "POINTER TO Log.Logger"
    );
}

#[test]
fn bracket_pointer_test_stays_spaced() {
    assert_eq!(
        type_test_name(&atom(
            "POINTER",
            &["TO", "INTEGER", "LeftBracket", "3", "RightBracket"]
        )),
        "POINTER TO INTEGER LeftBracket 3 RightBracket"
    );
}

#[test]
fn qualified_type_test_stays_dotted() {
    assert_eq!(
        type_test_name(&atom("Log", &["Dot", "Logger"])),
        "Log.Logger"
    );
}

#[test]
fn imported_pointer_identity_replaces_only_the_element() {
    assert_eq!(
        super::pointer_test_with_identity("POINTER TO Log.Logger", "Logger"),
        "POINTER TO Logger"
    );
    assert_eq!(
        super::pointer_test_with_identity(
            "POINTER TO Log.Logger LeftBracket 3 RightBracket",
            "#2.Logger"
        ),
        "POINTER TO #2.Logger LeftBracket 3 RightBracket"
    );
}

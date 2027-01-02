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
    Span::new(position, position)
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

/// `IR_LOWERING` is an internal invariant: the semantic pass records a type for
/// every declaration it accepts, so lowering never finds one missing. The guard
/// is proved here, in the phase that emits it, with a model that recorded none.
#[test]
fn a_declaration_without_a_recorded_type_is_an_ir_lowering_error() {
    let mut at = span();
    let mut point = at.start();
    point.line = 6;
    point.column = 9;
    at = bn_source::Span::new(point, point);
    let error = super::type_at(&crate::semantic::SemanticModel::default(), at)
        .expect_err("the model recorded no type");
    assert_eq!(error.code, bn_diag::DiagId::IR_LOWERING.code());
    assert_eq!((error.span.start().line, error.span.start().column), (6, 9));
    let spec = error.structured.as_ref().expect("structured diagnostic");
    assert_eq!(spec.id, bn_diag::DiagId::IR_LOWERING);
    assert_eq!(spec.id.fluent_id(), "ir-lowering");
    let rendered = bn_diag::Catalog::selected(None)
        .expect("load default catalog")
        .render(spec)
        .expect("catalog renders diagnostic spec");
    assert_eq!(rendered.code, "IR_LOWERING");
}

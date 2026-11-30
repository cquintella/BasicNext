use super::*;
use bn_types::Type;

/// These unit tests pack outside any program, so no call site exists.
fn test_span() -> Span {
    let position = bn_source::Position {
        source_id: bn_source::SourceId::UNKNOWN,
        revision: bn_source::Revision::UNKNOWN,
        offset: 0,
        line: 1,
        column: 1,
    };
    Span {
        start: position,
        end: position,
    }
}

#[test]
fn element_codes_match_the_compiled_program() {
    let int32 = Layout::of("INTEGER").expect("INTEGER");
    assert_eq!(
        int32.code(),
        NumericElement::Integer(IntegerType::Int32).code()
    );
    let float = Layout::of("FLOAT").expect("FLOAT");
    assert_eq!(
        float.code(),
        NumericElement::Float(FloatType::Float64).code()
    );
    assert_eq!(Layout::of("BOOLEAN").map(Layout::code), Some(0));
    assert_eq!(Layout::of("STRING").map(Layout::code), Some(0));
    assert!(Layout::of("Event").is_none());
    assert!(matches!(
        bn_types::scalar_test_type("INTEGER"),
        Some(Type::Integer(IntegerType::Int32))
    ));
}

#[test]
fn an_element_that_does_not_fit_is_an_overflow() {
    let mut held = Vec::new();
    let items = [Value::Integer(300, IntegerType::Int32)];
    assert!(
        Layout::of("BYTE")
            .expect("BYTE")
            .pack(&items, &mut held, test_span())
            .is_err()
    );
    let packed = Layout::of("INT16")
        .expect("INT16")
        .pack(&items, &mut held, test_span())
        .expect("pack");
    let argument = packed
        .argument(Layout::of("INT16").expect("INT16"), test_span())
        .expect("argument");
    assert_eq!(argument.length, 1);
    assert!(!argument.pointer.is_null());
}

#[test]
fn an_empty_vector_passes_a_null_pointer() {
    let mut held = Vec::new();
    let layout = Layout::of("FLOAT").expect("FLOAT");
    let packed = layout.pack(&[], &mut held, test_span()).expect("pack");
    let argument = packed.argument(layout, test_span()).expect("argument");
    assert!(argument.pointer.is_null());
    assert_eq!(argument.length, 0);
}

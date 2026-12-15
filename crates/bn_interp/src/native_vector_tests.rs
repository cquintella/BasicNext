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

fn ints(kind: IntegerType, items: &[i128]) -> Vec<Value> {
    items
        .iter()
        .map(|item| Value::Integer(*item, kind))
        .collect()
}

fn same(left: &[Value], right: &[Value]) -> bool {
    left.len() == right.len()
        && left
            .iter()
            .zip(right)
            .all(|(a, b)| crate::compare::equals(a, b))
}

#[test]
fn every_integer_kind_packs_and_reads_back_the_same_elements() {
    for (name, kind, items) in [
        ("BYTE", IntegerType::Byte, vec![0, 1, 255]),
        ("INT8", IntegerType::Int8, vec![-128, 0, 127]),
        ("INT16", IntegerType::Int16, vec![-32768, 0, 32767]),
        (
            "INT32",
            IntegerType::Int32,
            vec![i128::from(i32::MIN), 0, i128::from(i32::MAX)],
        ),
        (
            "INT64",
            IntegerType::Int64,
            vec![i128::from(i64::MIN), 0, i128::from(i64::MAX)],
        ),
        ("UINT16", IntegerType::UInt16, vec![0, 1, 65535]),
        (
            "UINT32",
            IntegerType::UInt32,
            vec![0, 1, i128::from(u32::MAX)],
        ),
        (
            "UINT64",
            IntegerType::UInt64,
            vec![0, 1, i128::from(u64::MAX)],
        ),
    ] {
        let layout = Layout::of(name).unwrap_or_else(|| panic!("{name}"));
        assert_eq!(
            Layout::of_value(&Value::Integer(0, kind)).map(Layout::code),
            Some(layout.code())
        );
        let values = ints(kind, &items);
        let packed = layout
            .pack(&values, &mut Vec::new(), test_span())
            .expect(name);
        assert!(same(&packed.values(), &values), "{name}");
        let argument = packed.argument(layout, test_span()).expect(name);
        assert_eq!(argument.length, 3, "{name}");
        assert_eq!(argument.element, layout.code(), "{name}");
        assert!(layout.is_number(), "{name}");
    }
}

#[test]
fn an_integer_just_past_its_kind_is_refused_at_each_end() {
    for (name, too_low, too_high) in [
        ("BYTE", -1, 256),
        ("INT8", -129, 128),
        ("INT16", -32769, 32768),
        ("UINT16", -1, 65536),
        ("UINT32", -1, i128::from(u32::MAX) + 1),
        ("UINT64", -1, i128::from(u64::MAX) + 1),
    ] {
        let layout = Layout::of(name).expect(name);
        for bad in [too_low, too_high] {
            let items = [Value::Integer(bad, IntegerType::Int64)];
            assert!(
                layout.pack(&items, &mut Vec::new(), test_span()).is_err(),
                "{name} {bad}"
            );
        }
    }
}

#[test]
fn floats_booleans_and_strings_pack_by_their_own_layout() {
    let floats = [
        Value::Float(0.25, FloatType::Float64),
        Value::Float(-1.5, FloatType::Float64),
    ];
    let layout = Layout::of("FLOAT").expect("FLOAT");
    assert!(same(
        &layout
            .pack(&floats, &mut Vec::new(), test_span())
            .unwrap()
            .values(),
        &floats
    ));
    let single = Layout::of("FLOAT32").expect("FLOAT32");
    let narrowed = [Value::Float(0.5, FloatType::Float32)];
    assert!(same(
        &single
            .pack(&narrowed, &mut Vec::new(), test_span())
            .unwrap()
            .values(),
        &narrowed
    ));
    assert_eq!(
        Layout::of_value(&narrowed[0]).map(Layout::code),
        Some(single.code())
    );
    assert!(
        layout
            .pack(
                &[Value::Integer(1, IntegerType::Int32)],
                &mut Vec::new(),
                test_span()
            )
            .is_err()
    );

    let flags = [Value::Boolean(true), Value::Boolean(false)];
    let boolean = Layout::of("BOOLEAN").expect("BOOLEAN");
    assert!(same(
        &boolean
            .pack(&flags, &mut Vec::new(), test_span())
            .unwrap()
            .values(),
        &flags
    ));
    assert!(
        boolean
            .pack(&[Value::Null], &mut Vec::new(), test_span())
            .is_err()
    );
    assert!(!boolean.is_number());
    assert_eq!(Layout::of_value(&flags[0]).map(Layout::code), Some(0));

    let mut held = Vec::new();
    let text = Layout::of("STRING").expect("STRING");
    let packed = text
        .pack(
            &[Value::String(bn_value::shared_string("hi"))],
            &mut held,
            test_span(),
        )
        .expect("a string packs");
    assert_eq!(held.len(), 1, "the copy is held for release after the call");
    assert!(
        packed.values().is_empty(),
        "a string buffer is never read back"
    );
    assert!(
        text.pack(&[Value::Boolean(true)], &mut Vec::new(), test_span())
            .is_err()
    );
    assert_eq!(
        Layout::of_value(&Value::String(bn_value::shared_string("x"))).map(Layout::code),
        Some(0)
    );
    assert!(Layout::of_value(&Value::Null).is_none());
    for pointer in held {
        let _ = bn_rt::string::bn_rt_str_release(pointer);
    }
}

#[test]
fn a_numeric_buffer_holds_only_numbers_and_an_empty_argument_is_null() {
    let layout = Layout::of("INT32").expect("INT32");
    let items = ints(IntegerType::Int32, &[1, 2]);
    assert!(NumericBuffer::pack(layout, &items, test_span()).is_ok());
    let boolean = Layout::of("BOOLEAN").expect("BOOLEAN");
    assert!(NumericBuffer::pack(boolean, &[Value::Boolean(true)], test_span()).is_err());
    let empty = layout
        .pack(&[], &mut Vec::new(), test_span())
        .expect("empty");
    let argument = empty.argument(layout, test_span()).expect("argument");
    assert_eq!(argument.length, 0);
    assert!(argument.pointer.is_null());
}

#[test]
fn empty_writable_region_passes_null_and_detects_stale_handle_on_writeback() {
    let span = test_span();
    let mut heap = Heap::default();
    let handle = bn_value::Handle {
        slot: 0,
        generation: 1,
    };
    heap.insert(handle, 0, Value::Float(0.0, FloatType::Float64), span)
        .expect("insert empty region");
    let ptr = Value::Pointer { handle, element: 9 };
    let words = [Word::Region("FLOAT")];

    let (prepared, regions) = read_regions(&words, &[ptr], &heap, span).expect("read empty");
    assert_eq!(regions.len(), 1);
    let layout = Layout::of("FLOAT").expect("FLOAT");
    let packed = match &prepared[0] {
        Value::Vector(items) => layout
            .pack(items, &mut Vec::new(), span)
            .expect("pack empty"),
        other => panic!("expected vector, got {other:?}"),
    };
    let argument = packed.argument(layout, span).expect("argument");
    assert_eq!(argument.length, 0);
    assert!(argument.pointer.is_null());
    assert_eq!(argument.element, 9);

    write_regions(&mut heap, &regions, vec![Vec::new()], span).expect("writeback live empty");
    let _ = heap.remove(handle);
    assert!(
        write_regions(&mut heap, &regions, vec![Vec::new()], span).is_err(),
        "released empty region must fail stale-handle check on writeback"
    );
}

#[test]
fn region_writeback_preserves_declared_element_widths_without_widening() {
    let span = test_span();
    let mut heap = Heap::default();

    let int8_handle = bn_value::Handle {
        slot: 0,
        generation: 1,
    };
    heap.insert(int8_handle, 2, Value::Integer(0, IntegerType::Int8), span)
        .expect("insert i8");
    let float_handle = bn_value::Handle {
        slot: 1,
        generation: 1,
    };
    heap.insert(float_handle, 1, Value::Float(0.0, FloatType::Float32), span)
        .expect("insert f32");
    let uint_handle = bn_value::Handle {
        slot: 2,
        generation: 1,
    };
    heap.insert(uint_handle, 1, Value::Integer(0, IntegerType::UInt64), span)
        .expect("insert u64");

    let words = [
        Word::Region("INT8"),
        Word::Region("FLOAT32"),
        Word::Region("UINT64"),
    ];
    let args = [
        Value::Pointer {
            handle: int8_handle,
            element: 1,
        },
        Value::Pointer {
            handle: float_handle,
            element: 8,
        },
        Value::Pointer {
            handle: uint_handle,
            element: 7,
        },
    ];
    let (_prepared, regions) = read_regions(&words, &args, &heap, span).expect("read typed");

    let int8_packed = Packed::Int8(vec![-5, 127]);
    let float_packed = Packed::Float32(vec![1.5]);
    let uint_packed = Packed::UInt64(vec![u64::MAX]);
    write_regions(
        &mut heap,
        &regions,
        vec![
            int8_packed.values(),
            float_packed.values(),
            uint_packed.values(),
        ],
        span,
    )
    .expect("writeback typed");

    assert!(
        matches!(
            heap.get(int8_handle, 0, span).expect("i8 0"),
            Value::Integer(-5, IntegerType::Int8)
        ),
        "INT8 writeback must keep IntegerType::Int8"
    );
    assert!(
        matches!(
            heap.get(float_handle, 0, span).expect("f32 0"),
            Value::Float(v, FloatType::Float32) if (*v - 1.5).abs() < 1e-12
        ),
        "FLOAT32 writeback must keep FloatType::Float32"
    );
    let expected_u64 = i128::from(u64::MAX);
    assert!(
        matches!(
            heap.get(uint_handle, 0, span).expect("u64 0"),
            Value::Integer(v, IntegerType::UInt64) if *v == expected_u64
        ),
        "UINT64 writeback must keep IntegerType::UInt64"
    );
}

#[test]
fn read_regions_refuses_non_pointer_and_released_handles() {
    let span = test_span();
    let mut heap = Heap::default();
    let handle = bn_value::Handle {
        slot: 0,
        generation: 1,
    };
    heap.insert(handle, 1, Value::Integer(1, IntegerType::Int32), span)
        .expect("insert");
    let _ = heap.remove(handle);

    let words = [Word::Region("INTEGER")];
    assert!(
        read_regions(
            &words,
            &[Value::Integer(5, IntegerType::Int32)],
            &heap,
            span
        )
        .is_err(),
        "non-pointer region argument must fail"
    );
    assert!(
        read_regions(
            &words,
            &[Value::Pointer { handle, element: 3 }],
            &heap,
            span
        )
        .is_err(),
        "released region handle must fail"
    );
}

use super::*;

fn scalar_members() -> Vec<Type> {
    let mut members = [
        IntegerType::Byte,
        IntegerType::Int8,
        IntegerType::Int16,
        IntegerType::Int32,
        IntegerType::Int64,
        IntegerType::UInt16,
        IntegerType::UInt32,
        IntegerType::UInt64,
    ]
    .map(Type::Integer)
    .to_vec();
    members.extend([
        Type::Float(FloatType::Float32),
        Type::Float(FloatType::Float64),
        Type::Boolean,
        Type::String,
        Type::Null,
        Type::NotAvailable,
        Type::EndOfFile,
        Type::Named("Error".into()),
        Type::Named("DATE".into()),
        Type::Named("TIME".into()),
        Type::Named("TIMEZONE".into()),
        Type::Named("Box".into()),
    ]);
    members
}

#[test]
fn every_distinct_member_kind_has_its_own_code() {
    let codes = scalar_members()
        .iter()
        .map(|member| member_code(member).expect("storable member"))
        .collect::<Vec<_>>();
    let unique = codes.iter().collect::<std::collections::HashSet<_>>();
    assert_eq!(unique.len(), codes.len(), "codes collide: {codes:?}");
}

#[test]
fn vectors_and_pointers_carry_their_element() {
    let vector = |element: Type| Type::Vector {
        element: Box::new(element),
        dimensions: vec![crate::Dimension::Open],
    };
    let ints = vector(Type::Integer(IntegerType::Int32));
    let strings = vector(Type::String);
    assert_ne!(member_code(&ints), member_code(&strings));
    assert_eq!(member_code(&ints), Some(VECTOR + 0x04));
    assert_eq!(
        member_code(&vector(ints)),
        None,
        "no code for nested vectors"
    );
}

#[test]
fn imported_and_local_spellings_share_a_code() {
    let imported = |name: &str| Type::ImportedNamed {
        module: crate::ModuleId(3),
        name: name.into(),
    };
    let local_class = member_code(&Type::Named("Box".into()));
    assert_eq!(member_code(&imported("Box")), local_class);
    // A class of a program named `Error` is a class: the type of the language
    // belongs to no module.
    assert_eq!(member_code(&imported("Error")), local_class);
    assert_ne!(member_code(&Type::Named("Error".into())), local_class);
    assert_eq!(member_code(&Type::IntegerLiteral("1".into())), None);
}

fn shaped(element: Type, dimensions: &[Dimension]) -> Type {
    Type::Vector {
        element: Box::new(element),
        dimensions: dimensions.to_vec(),
    }
}

fn integers(dimensions: &[Dimension]) -> Type {
    shaped(Type::Integer(IntegerType::Int32), dimensions)
}

#[test]
fn the_dimensions_of_a_vector_are_in_its_code() {
    use Dimension::{Computed, Fixed, Open};
    let mut shapes: Vec<Vec<Dimension>> = (0..200)
        .chain([1 << 19, (1 << 20) - 1])
        .map(|length| vec![Fixed(length)])
        .collect();
    shapes.push(vec![Open]);
    for first in 0..60 {
        shapes.push(vec![Fixed(first), Open]);
        shapes.push(vec![Open, Fixed(first)]);
        shapes.extend((0..60).map(|second| vec![Fixed(first), Fixed(second)]));
    }
    shapes.push(vec![Open, Open]);
    let codes: std::collections::HashSet<u32> = shapes
        .iter()
        .map(|shape| member_code(&integers(shape)).expect("a vector member"))
        .collect();
    assert_eq!(codes.len(), shapes.len());
    for shape in [vec![Fixed(2)], vec![Fixed(u64::MAX)], vec![Fixed(2); 5]] {
        let code = member_code(&integers(&shape)).expect("a vector member");
        assert_eq!(element_part(code), VECTOR + 0x04, "{shape:?}");
    }
    assert_eq!(
        member_code(&integers(&[Computed, Fixed(2)])),
        member_code(&integers(&[Open, Fixed(2)]))
    );
    assert_ne!(
        member_code(&integers(&[Fixed(1), Fixed(2), Fixed(3)])),
        member_code(&integers(&[Fixed(3), Fixed(2), Fixed(1)]))
    );
}

#[test]
fn a_vector_is_stored_as_the_member_closest_to_its_type() {
    use Dimension::{Computed, Fixed, Open};
    let members = [
        Type::Null,
        integers(&[Computed]),
        integers(&[Fixed(2)]),
        shaped(Type::String, &[Fixed(3)]),
        integers(&[Computed, Computed]),
        integers(&[Computed, Fixed(3)]),
    ];
    assert!(has_same_element_vectors(&members));
    assert!(!has_same_element_vectors(&members[2..4]));
    let stored = |dimensions: &[Dimension]| member_taking(&integers(dimensions), &members);
    assert_eq!(stored(&[Fixed(2)]), Some(&members[2]));
    assert_eq!(stored(&[Fixed(3)]), Some(&members[1]));
    assert_eq!(stored(&[Computed]), Some(&members[1]));
    assert_eq!(stored(&[Open]), Some(&members[1]));
    assert_eq!(stored(&[Fixed(2), Fixed(3)]), Some(&members[5]));
    assert_eq!(stored(&[Fixed(2), Fixed(2)]), Some(&members[4]));
    assert_eq!(member_taking(&Type::Null, &members), None);
    assert_eq!(member_taking(&integers(&[Open]), &members[2..4]), None);
}

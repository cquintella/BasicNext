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

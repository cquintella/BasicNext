use super::*;

const SOURCE: &str = "\
// A comment with FUNCTION Fake() in it\n\
EXPORT STRUCT Event\n\
    code AS INTEGER\n\
    text AS STRING\n\
END STRUCT\n\
EXPORT INTERFACE Value\n\
    FUNCTION Skipped() AS INTEGER\n\
END INTERFACE\n\
EXPORT CLASS Logger IMPLEMENTS Value\n\
    PUBLIC STATIC FUNCTION New(label AS STRING, sizes AS INTEGER[]) AS Logger OR Error\n\
    END FUNCTION\n\
    PUBLIC FUNCTION CONSTRUCTOR(start AS INT64)\n\
    END FUNCTION\n\
END CLASS\n\
EXPORT FUNCTION TOHOUR(stamp AS INT64) AS INTEGER\n\
END FUNCTION\n";

#[test]
fn members_are_named_as_the_descriptor_names_them() {
    let module = ModuleSource::parse(SOURCE).expect("parse");
    let new = module.signature("Logger.New").expect("Logger.New");
    assert_eq!(new.parameters, ["STRING", "INTEGER[]"]);
    assert_eq!(new.result, "Logger");
    let constructor = module.signature("Logger.CONSTRUCTOR").expect("constructor");
    assert_eq!(constructor.parameters, ["INT64"]);
    assert!(constructor.result.is_empty());
    assert_eq!(
        module.signature("TOHOUR").expect("TOHOUR").result,
        "INTEGER"
    );
    assert!(module.signature("Skipped").is_none());
    assert!(module.signature("Value.Skipped").is_none());
    assert!(module.signature("Fake").is_none());
}

#[test]
fn structs_keep_their_field_order() {
    let module = ModuleSource::parse(SOURCE).expect("parse");
    let event = module.struct_def("Event").expect("Event");
    let kinds: Vec<FieldType> = event.fields.iter().map(|field| field.kind).collect();
    assert_eq!(kinds, [FieldType::Int64, FieldType::String]);
}

#[test]
fn an_unclosed_struct_or_parameter_list_is_refused() {
    assert!(ModuleSource::parse("EXPORT STRUCT A\n    x AS INTEGER\n").is_err());
    assert!(ModuleSource::parse("FUNCTION F(a AS INTEGER\n").is_err());
    let skipped =
        ModuleSource::parse("EXPORT STRUCT A\n    x AS FLOAT\nEND STRUCT\n").expect("parse");
    assert!(skipped.struct_def("A").is_none());
}

#[test]
fn string_literals_with_double_slashes_are_not_split_as_comments() {
    let source = "\
EXPORT CONST URL AS STRING = \"http://example.com//path\"
EXPORT FUNCTION Ping(label AS STRING) AS STRING
END FUNCTION
";
    let module = ModuleSource::parse(source).expect("parse");
    assert_eq!(
        module.exported_constants(),
        &[(
            "URL".to_owned(),
            "STRING".to_owned(),
            "http://example.com//path".to_owned()
        )]
    );
    assert!(module.signature("Ping").is_some());
}

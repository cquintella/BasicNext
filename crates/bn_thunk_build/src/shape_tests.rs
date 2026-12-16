use super::*;

const SOURCE: &str = "\
IMPORT OtherLib AS Other\n\
EXPORT CLASS Shapes\n\
    PUBLIC FUNCTION Frame() AS Other.Box OR Error\n\
    END FUNCTION\n\
    PUBLIC STATIC FUNCTION Sum(values AS INTEGER[], scale AS FLOAT) AS INT64 OR NA OR Error\n\
    END FUNCTION\n\
    PUBLIC FUNCTION Fill(dest AS POINTER TO INTEGER[]) AS VOID OR Error\n\
    END FUNCTION\n\
    PUBLIC FUNCTION Name() AS STRING\n\
    END FUNCTION\n\
END CLASS\n";

fn thunk_of(record: &str) -> Result<Thunk, String> {
    let table = BindingTable::parse(&format!("binding\t2\nabi\t0\narchive\tshapes\n{record}\n"))
        .map_err(|error| format!("{error:?}"))?;
    let module = ModuleSource::parse(SOURCE)?;
    library_thunks(&table, &module, &Callee::C)?
        .into_iter()
        .next()
        .ok_or_else(|| "no thunk".to_owned())
}

#[test]
fn a_vector_and_a_tri_state_result_keep_their_declared_types() {
    let thunk =
        thunk_of("native\tShapes.Sum\tsum\tstatic\tvector,f64\ti64|na|error").expect("thunk");
    assert_eq!(
        thunk.params,
        [Param::Vector("INTEGER".to_owned()), Param::Float64]
    );
    assert_eq!(thunk.result, Return::Int64OrNaOrError);
    assert_eq!(thunk.declared, "INT64");
}

#[test]
fn an_instance_member_takes_its_receiver_first() {
    let thunk = thunk_of("native\tShapes.Name\tname\tself\t-\tstring").expect("thunk");
    assert_eq!(thunk.params, [Param::Handle]);
    assert_eq!(thunk.result, Return::String);
    assert!(thunk.declared.is_empty());
}

#[test]
fn a_word_the_module_does_not_declare_is_refused() {
    assert!(thunk_of("native\tShapes.Sum\tsum\tstatic\tvector,i64\ti64|na|error").is_err());
    assert!(thunk_of("native\tShapes.Sum\tsum\tstatic\tvector,f64\tf64|na|error").is_err());
    assert!(thunk_of("native\tShapes.Name\tname\tself\t-\ti64").is_err());
}

#[test]
fn a_handle_result_names_its_class_and_the_library_that_owns_it() {
    let thunk = thunk_of("native\tShapes.Frame\tframe\tself\t-\thandle|error").expect("thunk");
    assert_eq!(thunk.result, Return::HandleOrError);
    assert_eq!(thunk.declared, "OtherLib.Box");
}

#[test]
fn a_stop_member_crosses_as_a_status_and_an_out_value() {
    let thunk = thunk_of("native\tShapes.Sum\tsum\tstatic\tvector,f64\ti64|stop:NUMERIC_OVERFLOW")
        .expect("thunk");
    assert_eq!(thunk.result, Return::Int64OrError);
    assert_eq!(thunk.declared, "INT64");
}

#[test]
fn a_numeric_region_is_a_writable_region() {
    let thunk = thunk_of("native\tShapes.Fill\tfill\tself\tregion\tvoid|error").expect("thunk");
    assert_eq!(
        thunk.params,
        [Param::Handle, Param::Region("INTEGER".to_owned())]
    );
    assert!(thunk_of("native\tShapes.Fill\tfill\tself\tvector\tvoid|error").is_err());
}

/// A provider export is checked against the exact C signature the toolchain
/// calls: context first, the vector as pointer, length and element, the
/// value out-slot and the `NA` flag, then the status.
#[test]
fn a_signature_check_states_the_c_signature_the_toolchain_calls() {
    let thunk =
        thunk_of("native\tShapes.Sum\tsum\tstatic\tvector,f64\ti64|na|error").expect("thunk");
    assert_eq!(
        crate::render::signature_check(&thunk, "crate::bn_ctx", "crate"),
        "const _: unsafe extern \"C\" fn(*const crate::bn_ctx, *const u8, i32, i32, f64, *mut i64, *mut u8) -> i32 = crate::sum;\n"
    );
}

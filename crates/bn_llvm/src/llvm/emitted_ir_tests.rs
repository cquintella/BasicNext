//! The IR the backend emits for programs, checked by LLVM's own verifier
//! (`opt -passes=verify`) and on its shape: a BN program goes through the
//! real frontend, so the emitters see what the product gives them.

use std::collections::BTreeMap;
use std::io::Write as _;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use bn_frontend::frontend_session::FrontendSession;
use bn_frontend::lowering::lower_graph_validated;
use bn_frontend::module_graph::load_with_overlays;
use bn_frontend::semantic::analyze_modules;

/// `opt` from PATH, else the one beside the `clang` on PATH (a distribution
/// directory such as `/usr/lib/llvm-22/bin` need not be on PATH itself).
fn find_opt() -> Option<PathBuf> {
    let name = if cfg!(windows) { "opt.exe" } else { "opt" };
    let directories: Vec<PathBuf> = std::env::split_paths(&std::env::var_os("PATH")?).collect();
    let beside_clang = directories
        .iter()
        .map(|directory| directory.join(if cfg!(windows) { "clang.exe" } else { "clang" }))
        .find(|clang| clang.is_file())
        .and_then(|clang| clang.canonicalize().ok())
        .and_then(|clang| clang.parent().map(std::path::Path::to_path_buf));
    directories
        .into_iter()
        .chain(beside_clang)
        .map(|directory| directory.join(name))
        .find(|candidate| candidate.is_file())
}

/// The LLVM IR of the BN program `source`, which `opt -passes=verify` accepts.
fn verified_ir(source: &str) -> String {
    let entry = PathBuf::from("/virtual/main.bn");
    let overlays = BTreeMap::from([(entry.clone(), source.to_string())]);
    let mut session = FrontendSession::default();
    let graph = load_with_overlays(&entry, &mut session, &overlays).expect("load the program");
    let models = analyze_modules(&graph).expect("analyze the program");
    let validated = lower_graph_validated(&graph, &models).expect("lower the program");
    let ir = crate::lower_validated_module_for_target(&validated).expect("emit the program");
    // A missing `opt` is a failure on every OS: without it the IR would be
    // checked for its shape only. On Windows the LLVM installer has no `opt`;
    // the full `clang+llvm-*-windows-msvc` archive does.
    let Some(opt) = find_opt() else {
        panic!("`opt` is on neither PATH nor beside clang (install the LLVM tools)");
    };
    let mut verifier = Command::new(opt)
        .args(["-passes=verify", "-disable-output", "-"])
        .stdin(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("run opt (LLVM tools must be on PATH)");
    verifier
        .stdin
        .take()
        .expect("opt stdin")
        .write_all(ir.as_bytes())
        .expect("send the IR to opt");
    let output = verifier.wait_with_output().expect("wait for opt");
    assert!(
        output.status.success(),
        "opt rejected the IR: {}\n{ir}",
        String::from_utf8_lossy(&output.stderr)
    );
    ir
}

/// The lines of `ir` that contain every one of `parts`.
fn lines_with<'a>(ir: &'a str, parts: &[&str]) -> Vec<&'a str> {
    ir.lines()
        .filter(|line| parts.iter().all(|part| line.contains(part)))
        .collect()
}

const ANIMALS: &str = "CLASS Animal\n    PUBLIC FUNCTION CONSTRUCTOR()\n    END FUNCTION\n    PUBLIC FUNCTION Sound() AS STRING\n        RETURN \"...\"\n    END FUNCTION\nEND CLASS\n\nCLASS Dog EXTENDS Animal\n    PUBLIC FUNCTION CONSTRUCTOR()\n    END FUNCTION\n    PUBLIC OVERRIDE FUNCTION Sound() AS STRING\n        RETURN \"woof\"\n    END FUNCTION\nEND CLASS\n\nCLASS Cat EXTENDS Animal\n    PUBLIC FUNCTION CONSTRUCTOR()\n    END FUNCTION\n    PUBLIC OVERRIDE FUNCTION Sound() AS STRING\n        RETURN \"meow\"\n    END FUNCTION\nEND CLASS\n\nFUNCTION Make(dog AS BOOLEAN) AS Animal\n    IF dog THEN\n        RETURN NEW Dog()\n    END IF\n    RETURN NEW Cat()\nEND FUNCTION\n\nFUNCTION Start() AS VOID\n    LET a AS Animal = Make(TRUE)\n    PRINT a.Sound()\nEND FUNCTION\n";

const SPEAKERS: &str = "INTERFACE Speaker\n    FUNCTION Sound() AS STRING\nEND INTERFACE\n\nCLASS Dog IMPLEMENTS Speaker\n    PUBLIC FUNCTION CONSTRUCTOR()\n    END FUNCTION\n    PUBLIC FUNCTION Sound() AS STRING\n        RETURN \"woof\"\n    END FUNCTION\nEND CLASS\n\nCLASS Cat IMPLEMENTS Speaker\n    PUBLIC FUNCTION CONSTRUCTOR()\n    END FUNCTION\n    PUBLIC FUNCTION Sound() AS STRING\n        RETURN \"meow\"\n    END FUNCTION\nEND CLASS\n\nFUNCTION Make(dog AS BOOLEAN) AS Speaker\n    IF dog THEN\n        RETURN NEW Dog()\n    END IF\n    RETURN NEW Cat()\nEND FUNCTION\n\nFUNCTION Start() AS VOID\n    LET s AS Speaker = Make(TRUE)\n    PRINT s.Sound()\nEND FUNCTION\n";

const PAIR: &str = "STRUCT Pair\n    Left AS INTEGER = 0\n    Right AS INTEGER = 0\nEND STRUCT\n\nFUNCTION Start() AS VOID\n    LET pair AS Pair\n    pair.Left = 17\n    pair.Right = 23\n    PRINT pair.Left, pair.Right\nEND FUNCTION\n";

const PICK: &str = "FUNCTION Pick(flag AS BOOLEAN) AS INTEGER OR STRING\n    IF flag THEN\n        RETURN 7\n    END IF\n    RETURN \"seven\"\nEND FUNCTION\n\nFUNCTION Start() AS VOID\n    LET v AS INTEGER OR STRING = Pick(TRUE)\n    IF v IS INTEGER THEN\n        PRINT \"int\"\n    END IF\nEND FUNCTION\n";

/// The body of the function whose `define` line starts with `header`.
fn function_body<'a>(ir: &'a str, header: &str) -> &'a str {
    let start = ir.find(header).expect("the function is defined");
    let rest = &ir[start..];
    let end = rest.find("\n}\n").expect("the function ends");
    &rest[..end]
}

/// The fields of a `STRUCT` sit after the 16-byte object header, in
/// declaration order, four bytes apart for `INTEGER`; the struct has a
/// destructor the scope calls.
#[test]
fn struct_fields_are_stored_at_their_layout_offsets() {
    let ir = verified_ir(PAIR);
    let ir = function_body(&ir, "define i32 @bn_Start(");
    assert_eq!(
        lines_with(ir, &["getelementptr i8, ptr %fieldobj", ", i32 16"]).len(),
        1,
        "Left is stored at offset 16"
    );
    assert_eq!(
        lines_with(ir, &["getelementptr i8, ptr %fieldobj", ", i32 20"]).len(),
        1,
        "Right is stored at offset 20"
    );
    assert_eq!(
        lines_with(ir, &["%mbrptr", "= getelementptr i8, ptr", ", i32 16"]).len(),
        1,
        "Left is read from offset 16"
    );
    assert_eq!(
        lines_with(ir, &["%mbrptr", "= getelementptr i8, ptr", ", i32 20"]).len(),
        1,
        "Right is read from offset 20"
    );
    assert!(
        !lines_with(ir, &["call void @__bn_destroy_storage_Pair"]).is_empty(),
        "the scope destroys the struct"
    );
}

/// A call through a base class reads the override from the receiver's class
/// table, one indexed load whatever the number of classes (BDFL decision, 2026-12-05): the table
/// sits before the class name, slot 0 the destruction, then the overridden
/// methods, so `bn_arc_destroy` selects the destruction the same way.
#[test]
fn virtual_dispatch_is_one_table_load() {
    let ir = verified_ir(ANIMALS);
    assert!(
        lines_with(&ir, &["icmp eq ptr %vcls"]).is_empty(),
        "no compare chain"
    );
    assert_eq!(
        lines_with(&ir, &["= getelementptr i8, ptr %vcls", ", i64 -16"]).len(),
        1,
        "the Sound slot is the second before the name"
    );
    assert_eq!(
        lines_with(&ir, &["= call ptr %vfn", "(ptr %v8)"]).len(),
        1,
        "the override is called through the loaded pointer"
    );
    for class in ["Animal", "Cat", "Dog"] {
        assert_eq!(
            lines_with(
                &ir,
                &[
                    &format!("@.bn_vt_{class} = private"),
                    &format!("@bn_{class}_2eSound")
                ]
            )
            .len(),
            1,
            "{class}'s table holds its own Sound"
        );
        assert_eq!(
            lines_with(&ir, &[&format!("@.bn_cls_{class} = private alias")]).len(),
            1,
            "{class}'s name is an alias into its table"
        );
    }
    let destroy = function_body(&ir, "define private i64 @bn_arc_destroy");
    assert!(
        lines_with(destroy, &["icmp eq ptr %class, @"]).is_empty(),
        "{destroy}"
    );
    assert_eq!(
        lines_with(destroy, &["= getelementptr i8, ptr %class", ", i64 -8"]).len(),
        1,
        "{destroy}"
    );
}

/// A call through an interface compares the class with each implementer;
/// the last implementer is the fallback, with no base method to name.
#[test]
fn an_interface_call_selects_each_implementer_by_class() {
    let ir = verified_ir(SPEAKERS);
    assert_eq!(
        lines_with(&ir, &["icmp eq ptr %vcls", "@.bn_cls_Cat"]).len(),
        1,
        "Cat is tested by its class descriptor"
    );
    assert_eq!(
        lines_with(&ir, &["call ptr @bn_Cat_2eSound(ptr %v8)"]).len(),
        1
    );
    assert_eq!(
        lines_with(&ir, &["%vfb6 = call ptr @bn_Dog_2eSound(ptr %v8)"]).len(),
        1,
        "the other implementer is the fallback"
    );
    assert!(
        lines_with(&ir, &["@bn_Animal_2e"]).is_empty(),
        "there is no base class here"
    );
}

/// An `INTEGER OR STRING` is `{ tag, pointer, wide integer }`: the tag
/// names the member (`4` the integer, `12` the string), the integer sits in
/// the third field and the string pointer in the second.
#[test]
fn an_alternative_is_a_tagged_triple_whose_tag_names_the_member() {
    let ir = verified_ir(PICK);
    assert_eq!(
        lines_with(&ir, &["define { i32, ptr, i64 } @bn_Pick(i1 %p0)"]).len(),
        1
    );
    assert_eq!(
        lines_with(&ir, &["insertvalue { i32, ptr, i64 } undef, i32 4, 0"]).len(),
        1,
        "the integer member has tag 4"
    );
    assert_eq!(
        lines_with(&ir, &["insertvalue { i32, ptr, i64 } undef, i32 12, 0"]).len(),
        1,
        "the string member has tag 12"
    );
    assert_eq!(
        lines_with(
            &ir,
            &["_ptr = insertvalue { i32, ptr, i64 }", "ptr null, 1"]
        )
        .len(),
        1,
        "an integer carries no pointer"
    );
}

#[test]
fn core_vector_1_string_elements_of_a_struct_are_counted_by_the_ir_alone() {
    let ir = verified_ir(
        r"
STRUCT Labels
    names AS STRING[2]
END STRUCT

FUNCTION Start() AS VOID
    LET labels AS Labels
    PRINT labels.names[0]
END FUNCTION
",
    );
    // The IR counts the elements where the value starts and ends; the
    // functions that copy and end the storage count nothing.
    for storage in ["copy", "destroy"] {
        let body = function_body(
            &ir,
            &format!("define private void @__bn_{storage}_storage_L"),
        );
        assert!(!body.contains("@bn_rt_str_"), "{body}");
    }
    let start = function_body(&ir, "define i32 @bn_Start(");
    assert!(start.contains("call i32 @bn_rt_str_release"), "{start}");
}

#[test]
fn core_static_1_struct_store_copies_its_owned_storage() {
    let ir = verified_ir(
        r"
STRUCT Sample
    values AS INTEGER[2] = [1, 2]
END STRUCT

CLASS Settings
    PUBLIC STATIC current AS Sample
END CLASS

FUNCTION Save(value AS Sample) AS VOID
    Settings.current = value
END FUNCTION

FUNCTION Start() AS VOID
    LET sample AS Sample
    Save(sample)
END FUNCTION
",
    );
    let save = function_body(&ir, "define void @bn_Save(");
    assert!(save.contains("call void @__bn_copy_storage_"), "{save}");
}

#[test]
fn a_struct_field_with_a_matrix_of_structs_is_supported_on_native() {
    let source = r"
STRUCT Pair
    left AS INTEGER
END STRUCT

STRUCT Grid
    cells AS Pair[2][2]
END STRUCT

FUNCTION Start() AS VOID
    LET g AS Grid
END FUNCTION
";
    let entry = PathBuf::from("/virtual/main.bn");
    let overlays = BTreeMap::from([(entry.clone(), source.to_string())]);
    let mut session = FrontendSession::default();
    let graph = load_with_overlays(&entry, &mut session, &overlays).expect("load the program");
    let models = analyze_modules(&graph).expect("analyze the program");
    let validated = lower_graph_validated(&graph, &models).expect("lower the program");
    let ir = crate::lower_validated_module_for_target(&validated)
        .expect("a matrix of STRUCT in a STRUCT is supported on native");
    let copy = function_body(&ir, "define private void @__bn_copy_matrix_storage_Grid_0");
    assert!(
        copy.contains("call void @__bn_elements_copy_Pair"),
        "{copy}"
    );
}

#[test]
fn witness_glue_handles_oversized_vector_dimensions_without_panic() {
    let source = r"
STRUCT Labels
    names AS STRING[2]
END STRUCT

FUNCTION Start() AS VOID
    LET labels AS Labels
    PRINT labels.names[0]
END FUNCTION
";
    let entry = PathBuf::from("/virtual/main.bn");
    let overlays = BTreeMap::from([(entry.clone(), source.to_string())]);
    let mut session = FrontendSession::default();
    let graph = load_with_overlays(&entry, &mut session, &overlays).expect("load the program");
    let models = analyze_modules(&graph).expect("analyze the program");
    let validated = lower_graph_validated(&graph, &models).expect("lower the program");
    let mut module = validated.into_module();
    let layout = module
        .field_layouts
        .get_mut("Labels")
        .expect("Labels layout");
    if let bn_types::Type::Vector { dimensions, .. } = &mut layout.fields[0].ty {
        *dimensions = vec![bn_types::Dimension::Fixed(u64::MAX)];
    } else {
        panic!("expected vector field in Labels");
    }

    let mut text = crate::ir::LlvmModule::new();
    super::arc_runtime::emit_witness_glue(&mut text, &module);
    let rendered = text.render();
    assert!(
        rendered.contains("call ptr @bn_rt_alloc_checked(i64 18446744073709551615)"),
        "expected overflow fallback u64::MAX in copy witness:\n{rendered}"
    );
}

/// A program that prints an element of a literal of `count` integers.
fn literal_of(count: usize) -> String {
    let elements: Vec<String> = (0..count).map(|value| value.to_string()).collect();
    format!(
        "FUNCTION Start() AS VOID\n    LET v AS INTEGER[{count}] = [{}]\n    PRINT v[1]\nEND FUNCTION\n",
        elements.join(", ")
    )
}

/// An instruction for each element makes clang take minutes over a long
/// literal: the elements are one constant, whatever their number.
#[test]
fn constant_literal_has_the_same_instructions_for_any_length() {
    let instructions = |count: usize| {
        let ir = verified_ir(&literal_of(count));
        assert!(ir.contains("private unnamed_addr constant"), "{ir}");
        ir.lines().filter(|line| line.starts_with("  ")).count()
    };
    assert_eq!(instructions(4), instructions(4000));
}

#[test]
fn constant_literal_holds_each_scalar_as_its_element_type() {
    let ir = verified_ir(
        "FUNCTION Start() AS VOID
    LET a AS INT16[2] = [11, -22]
    LET b AS BYTE[2] = [255, 1]
    LET c AS BOOLEAN[2] = [TRUE, FALSE]
    LET d AS FLOAT32[2] = [1.5, -0.0]
    LET e AS INTEGER[2][2] = [[1, 2], [3, 4]]
    PRINT a, b, c, d, e
END FUNCTION
",
    );
    for constant in [
        "constant [2 x i16] [i16 11, i16 -22]",
        "constant [2 x i8] [i8 -1, i8 1]",
        "constant [2 x i1] [i1 true, i1 false]",
        "constant [2 x i32] [i32 1, i32 2]",
        "constant [2 x i32] [i32 3, i32 4]",
    ] {
        assert!(ir.contains(constant), "{constant}:\n{ir}");
    }
    assert!(
        ir.contains("constant [2 x float] [float 1.5, float -0.0]"),
        "{ir}"
    );
}

/// An element that runs code keeps its place among the others.
#[test]
fn constant_literal_leaves_a_computed_element_to_its_instructions() {
    let ir = verified_ir(
        "FUNCTION Two() AS INTEGER
    RETURN 2
END FUNCTION

FUNCTION Start() AS VOID
    LET v AS INTEGER[3] = [1, Two(), 3]
    PRINT v
END FUNCTION
",
    );
    assert!(!ir.contains("@.bn_literal_"), "{ir}");
}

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
    let Some(opt) = find_opt() else {
        // The Windows LLVM distribution ships no `opt`: the shape checks
        // still run there; everywhere else a missing `opt` is a failure.
        #[cfg(not(windows))]
        panic!("`opt` is on neither PATH nor beside clang (install the LLVM tools)");
        #[cfg(windows)]
        return ir;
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
    let ir = function_body(&ir, "define i32 @main");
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
        !lines_with(ir, &["call void @__bn_destroy_Pair"]).is_empty(),
        "the scope destroys the struct"
    );
}

/// A call through a base class compares the object's class with each
/// override and calls that override; the base method answers the rest.
#[test]
fn a_virtual_call_selects_each_override_by_class_and_falls_back_to_the_base() {
    let ir = verified_ir(ANIMALS);
    for class in ["Cat", "Dog"] {
        assert_eq!(
            lines_with(&ir, &["icmp eq ptr %vcls", &format!("@.bn_cls_{class}")]).len(),
            1,
            "{class} is tested by its class descriptor"
        );
        assert_eq!(
            lines_with(&ir, &["call ptr", &format!("@bn_{class}_2eSound(ptr %v8)")]).len(),
            1,
            "{class}.Sound is called once, in its own branch"
        );
    }
    assert_eq!(
        lines_with(&ir, &["%vfb6 = call ptr @bn_Animal_2eSound(ptr %v8)"]).len(),
        1,
        "the base method is the fallback"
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

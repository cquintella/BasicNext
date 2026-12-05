use super::{BN_RT_DECLARATIONS, PRINTF, memmove, overflow};
use crate::ir::{Declaration, LlvmType};

/// A `declare` comes from this table only, and
/// no backend source writes LLVM text (a definition, a global, a debug
/// attachment); `LlvmModule` takes typed pieces only.
#[test]
fn no_backend_source_writes_llvm_text() {
    let text_forms = [
        "declare ",
        "define ",
        "!dbg",
        "unnamed_addr",
        "thread_local",
        "external global",
        "private ",
        "internal ",
        "= global",
        "constant [",
    ];
    // The emitter is `lib.rs`, any other file at the top of `src/` and
    // `src/llvm/`; only `src/ir/` renders text.
    let source_root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut sources = Vec::new();
    for directory in [source_root.clone(), source_root.join("llvm")] {
        for entry in std::fs::read_dir(directory).expect("read the backend sources") {
            let path = entry.expect("source entry").path();
            // A `*_tests.rs` file is a `#[cfg(test)]` module kept beside its
            // source: test code, as the part after `#[cfg(test)]` is.
            let test_module = path
                .file_stem()
                .is_some_and(|stem| stem.to_string_lossy().ends_with("_tests"));
            if path.extension().is_some_and(|extension| extension == "rs") && !test_module {
                sources.push(path);
            }
        }
    }
    assert!(
        sources.iter().any(|path| path.ends_with("lib.rs")),
        "the gate reads the backend sources"
    );
    for path in sources {
        let source = std::fs::read_to_string(&path).expect("read a backend source");
        let code = source.split("#[cfg(test)]").next().unwrap_or_default();
        // Only string literals can carry LLVM text; the odd pieces of a line
        // split at its quotes are the literal contents.
        let written = code
            .lines()
            .filter(|line| !line.trim_start().starts_with("//"))
            .find(|line| {
                let literals = line.split('"').skip(1).step_by(2);
                literals
                    .into_iter()
                    .any(|literal| text_forms.iter().any(|form| literal.contains(form)))
            });
        assert!(
            written.is_none(),
            "{} writes LLVM text: {written:?}",
            path.display()
        );
    }
}

#[test]
fn signatures_render_their_declarations() {
    assert_eq!(
        BN_RT_DECLARATIONS[0].declaration(),
        "declare i32 @bn_rt_policy_init(i32, i64)"
    );
    assert_eq!(PRINTF.declaration(), "declare i32 @printf(ptr, ...)");
    let checked = overflow("llvm.sadd.with.overflow.i8", LlvmType::I8);
    assert_eq!(
        checked.declaration(),
        "declare { i8, i1 } @llvm.sadd.with.overflow.i8(i8, i8)"
    );
    assert!(memmove() < checked, "intrinsics order by their declaration");
}

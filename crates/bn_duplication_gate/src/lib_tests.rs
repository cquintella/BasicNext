use super::{OWNERS, Source, check_allow_list, findings, normalized_lines, unguarded_extern_c};

/// A function body long enough to count, its names and literals given.
fn body(name: &str, local: &str, text: &str) -> String {
    format!(
        "pub fn {name}(input: &[u8], limit: usize) -> Option<usize> {{\n\
         \x20   let {local} = input.len();\n\
         \x20   if {local} > limit {{\n\
         \x20       return None;\n\
         \x20   }}\n\
         \x20   let mut total = 0_usize;\n\
         \x20   for byte in input.iter().take(limit) {{\n\
         \x20       total = total.checked_add(usize::from(*byte))?;\n\
         \x20   }}\n\
         \x20   let shifted = total.checked_shl(2)?;\n\
         \x20   let folded = shifted ^ {local};\n\
         \x20   log(\"{text}\");\n\
         \x20   Some(folded.min(limit))\n\
         }}\n"
    )
}

fn source(krate: &str, file: &str, text: &str) -> Source {
    Source::new(krate, &format!("crates/{krate}/src/{file}"), text)
}

fn kinds(sources: &[Source]) -> Vec<(&'static str, String)> {
    findings(sources)
        .into_iter()
        .map(|finding| (finding.kind, finding.key))
        .collect()
}

#[test]
fn a_renamed_copy_in_another_crate_is_found() {
    let sources = [
        source("bn_left", "a.rs", &body("checksum", "length", "x")),
        source("bn_right", "b.rs", &body("digest", "size", "y")),
    ];
    let found = kinds(&sources);
    assert!(
        found.iter().any(|(kind, key)| *kind == "window"
            && key.starts_with("crates/bn_left/src/a.rs|crates/bn_right/src/b.rs")),
        "{found:?}"
    );
}

#[test]
fn a_copy_inside_one_crate_is_not_a_finding() {
    let sources = [
        source("bn_left", "a.rs", &body("checksum", "length", "x")),
        source("bn_left", "b.rs", &body("digest", "size", "y")),
    ];
    assert_eq!(kinds(&sources), Vec::new());
}

#[test]
fn comments_and_test_code_are_not_compared() {
    let comment = "// a shared explanation of some length, the same on every line\n".repeat(12);
    let test_tail = format!(
        "\n#[cfg(test)]\nmod tests {{\n{}}}\n",
        body("same", "n", "z")
    );
    let sources = [
        source(
            "bn_left",
            "a.rs",
            &format!("{comment}fn one() {{}}{test_tail}"),
        ),
        source(
            "bn_right",
            "b.rs",
            &format!("{comment}fn two() {{}}{test_tail}"),
        ),
    ];
    assert_eq!(kinds(&sources), Vec::new());
}

#[test]
fn a_parallel_function_of_the_same_name_is_found() {
    let left = body("read_entry", "length", "x");
    let right = body("read_entry", "count", "y").replace("checked_shl(2)", "checked_shl(3)");
    let sources = [
        source("bn_left", "a.rs", &left),
        source("bn_right", "b.rs", &right),
    ];
    assert!(
        kinds(&sources).contains(&(
            "function",
            "read_entry: crates/bn_left/src/a.rs|crates/bn_right/src/b.rs".into()
        )),
        "{:?}",
        kinds(&sources)
    );
}

#[test]
fn one_extern_c_entry_in_two_crates_is_found() {
    let sources = [
        source(
            "bn_rt",
            "host.rs",
            "extern \"C\" fn program_file_read() -> i32 { 0 }\n",
        ),
        source(
            "bn_interp",
            "call.rs",
            "extern \"C\" fn file_read() -> i32 { 1 }\n",
        ),
    ];
    assert_eq!(
        kinds(&sources),
        [("extern-c", "file_read: bn_interp|bn_rt".to_owned())]
    );
}

#[test]
fn one_repr_c_type_in_two_crates_is_found() {
    let layout = "#[repr(C)]\n#[derive(Clone, Copy)]\npub struct bn_ctx {\n    pub size: u32,\n}\n";
    let sources = [
        source("bn_left", "lib.rs", layout),
        source("bn_right", "abi_types.rs", layout),
    ];
    assert_eq!(
        kinds(&sources),
        [("repr-c", "bn_ctx: bn_left|bn_right".to_owned())]
    );
}

#[test]
fn an_owned_mark_outside_its_owner_is_found() {
    let civil = "fn days(z: i64) -> i64 { z + 719_468 }\n";
    let sources = [
        source("bn_core_text", "civil.rs", civil),
        source(
            "bn_core_log",
            "time.rs",
            "fn other(z: i64) -> i64 { z - 719468 }\n",
        ),
    ];
    assert_eq!(
        kinds(&sources),
        [(
            "owner",
            "civil calendar: crates/bn_core_log/src/time.rs".to_owned()
        )]
    );
}

#[test]
fn an_owner_that_lost_its_marks_is_reported() {
    let sources = [source("bn_core_text", "civil.rs", "fn days() {}\n")];
    assert_eq!(
        kinds(&sources),
        [("owner-missing", "civil calendar: bn_core_text".to_owned())]
    );
}

#[test]
fn a_second_count_of_object_references_is_found() {
    let core = source("bn_rt", "arc.rs", "pub struct ArcCore { strong: u64 }\n");
    for (krate, file, copy) in [
        (
            "bn_interp",
            "heap.rs",
            "struct Slot { strong_count: usize }\n",
        ),
        (
            "bn_llvm",
            "arc.rs",
            "const WEAK: &str = \"@bn_arc_weak_objects\";\n",
        ),
        (
            "bn_data",
            "frame.rs",
            "fn bump(slot: &mut Slot) { slot.strong += 1; }\n",
        ),
        ("bn_rt", "heap.rs", "struct Slot { strong_count: usize }\n"),
        ("bn_rt", "other_arc.rs", "struct ArcCore;\n"),
    ] {
        assert_eq!(
            kinds(&[core.clone(), source(krate, file, copy)]),
            [(
                "owner",
                format!("object reference counts: crates/{krate}/src/{file}")
            )]
        );
    }
    for evasion in [
        "fn bump(s: &mut Slot) { s.strong_count = s.strong_count + 1; }\n",
        "struct Slot { strong_count : usize }\n",
    ] {
        let sources = [core.clone(), source("bn_interp", "slot.rs", evasion)];
        assert_eq!(kinds(&sources).len(), 1, "{evasion}");
    }
    let rust_arc = "fn held(a: &Arc<u8>) -> bool { Arc::strong_count(a) > 1 }\n";
    assert!(kinds(&[core, source("bn_data", "frame.rs", rust_arc)]).is_empty());
}

#[test]
fn a_second_reader_of_the_host_environment_is_found() {
    let core = source(
        "bn_host_env",
        "lib.rs",
        "fn get(name: &str) { std::env::var_os(name); }\n",
    );
    for (krate, file, copy) in [
        (
            "bn_rt",
            "env.rs",
            "// HOST.Env.Get\nfn get(name: &str) { std::env::var_os(name); }\n",
        ),
        (
            "bn_web",
            "env.rs",
            "const OPERATION: &str = \"HOST.Env.Has\";\nfn has(n: &str) -> bool { std::env::var(n).is_ok() }\n",
        ),
        (
            "bn_host_env",
            "second.rs",
            "// HOST.Env.Get\nfn all() { std::env::vars_os(); }\n",
        ),
    ] {
        assert_eq!(
            kinds(&[core.clone(), source(krate, file, copy)]),
            [(
                "owner",
                format!("HOST.Env reader: crates/{krate}/src/{file}")
            )]
        );
    }
    for evasion in [
        "use std::env::var_os;\n// HOST.Env.Get\nfn get(name: &str) { var_os(name); }\n",
        "use std::env::{var};\n// HOST.Env.Get\nfn get(name: &str) { var(name); }\n",
        "use std::env::*;\n// HOST.Env.Get\nfn get(name: &str) { var(name); }\n",
    ] {
        let sources = [core.clone(), source("bn_rt", "other.rs", evasion)];
        assert_eq!(kinds(&sources).len(), 1, "{evasion}");
    }
    let own_setting = "fn home() { std::env::var_os(\"HOME\"); }\n";
    assert!(kinds(&[core, source("bn_web", "roots.rs", own_setting)]).is_empty());
}

#[test]
fn every_owner_names_marks() {
    for owner in OWNERS {
        assert!(
            !owner.owners.is_empty() && !owner.marks.is_empty(),
            "{}",
            owner.concern
        );
    }
}

#[test]
fn a_long_literal_in_two_crates_is_found() {
    let text = "the descriptor is not a regular file";
    let sources = [
        source("bn_left", "a.rs", &format!("const A: &str = \"{text}\";\n")),
        source(
            "bn_right",
            "b.rs",
            &format!("const B: &str = \"{text}\";\n"),
        ),
    ];
    assert_eq!(kinds(&sources), [("literal", text.to_owned())]);
}

#[test]
fn a_string_holding_two_slashes_is_not_a_comment() {
    let lines = normalized_lines("let url = \"http://x\"; let y = 2;\n");
    assert_eq!(lines, [(1, "leti=S;leti=0;".to_owned())]);
}

#[test]
fn the_allow_list_accepts_exactly_its_findings() {
    let sources = [
        source(
            "bn_rt",
            "host.rs",
            "extern \"C\" fn program_file_read() -> i32 { 0 }\n",
        ),
        source(
            "bn_interp",
            "call.rs",
            "extern \"C\" fn file_read() -> i32 { 1 }\n",
        ),
    ];
    let found = findings(&sources);
    let allowed = "# accepted\nextern-c\tfile_read: bn_interp|bn_rt\tone host table is planned\n";
    assert_eq!(check_allow_list(&found, allowed), Ok(()));

    let new = check_allow_list(&found, "# nothing accepted\n").unwrap_err();
    assert!(
        new.contains("extern-c\tfile_read: bn_interp|bn_rt\t<reason>"),
        "{new}"
    );

    let stale = check_allow_list(&[], allowed).unwrap_err();
    assert!(stale.contains("no longer occur"), "{stale}");

    let unexplained =
        check_allow_list(&found, "extern-c\tfile_read: bn_interp|bn_rt\n").unwrap_err();
    assert!(unexplained.contains("without a reason"), "{unexplained}");

    let twice = check_allow_list(&found, &format!("{allowed}{allowed}")).unwrap_err();
    assert!(twice.contains("duplicate allow entry"), "{twice}");
}

#[test]
fn a_table_of_one_shape_is_not_a_finding() {
    let table = |prefix: &str| -> String {
        (1..=12)
            .map(|code| format!("pub const {prefix}_CODE_NUMBER_{code}: i32 = {code};\n"))
            .collect::<Vec<_>>()
            .concat()
    };
    let sources = [
        source("bn_left", "a.rs", &table("LEFT")),
        source("bn_right", "b.rs", &table("RIGHT")),
    ];
    assert_eq!(kinds(&sources), Vec::new());
}

#[test]
fn an_extern_c_entry_outside_the_boundary_is_found() {
    let text = concat!(
        "type Callback = extern \"C\" fn(i32) -> i32;\n",
        "unsafe extern \"C\" {\n    fn imported(value: i32) -> i32;\n}\n",
        "extern \"C\" fn open(value: i32) -> i32 {\n    value\n}\n",
        "extern \"C\" fn close(value: i32) -> i32 {\n    guarded(0, || value)\n}\n",
        "extern \"C\" fn named(value: i32) -> i32 {\n    let guarded = value;\n    guarded\n}\n",
    );
    assert_eq!(
        unguarded_extern_c(&source("bn_rt", "host.rs", text), "guarded"),
        [
            "crates/bn_rt/src/host.rs: open",
            "crates/bn_rt/src/host.rs: named"
        ]
    );
}

#[test]
fn an_entry_after_a_test_item_is_read_and_the_test_item_is_not() {
    let text = r#"
pub extern "C" fn first() {}

#[cfg(test)]
#[allow(unsafe_code, reason = "a \"}\" in a text")]
extern "C" fn in_a_test() { if true { body(); } }

#[cfg(test)]
use std::cell::Cell;

pub extern "C" fn second() { let brace = '}'; }

#[cfg(test)]
pub(crate) struct Guard {
    field: [u8; 2],
}

pub extern "C" fn third() {}

#[cfg(test)]
#[path = "x_tests.rs"]
mod tests;
"#;
    let source = Source::new("bn_rt", "x.rs", text);
    assert_eq!(
        unguarded_extern_c(&source, "guarded"),
        ["x.rs: first", "x.rs: second", "x.rs: third"]
    );
    assert_eq!(source.text.lines().count(), text.lines().count());
}

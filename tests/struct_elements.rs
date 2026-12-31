// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! A vector whose elements are `STRUCT`s, of one or more dimensions: each
//! element is a value of its own, made by its own default, copied with the
//! vector and ended with it, on both backends.

#![allow(
    unreachable_pub,
    unused_macros,
    clippy::expect_used,
    clippy::panic,
    clippy::string_slice,
    clippy::let_underscore_must_use,
    clippy::allow_attributes_without_reason,
    reason = "integration test"
)]

#[path = "support/mod.rs"]
mod support;

const TYPES: &str = r#"CLASS Tag
    PUBLIC name AS STRING
    PUBLIC FUNCTION CONSTRUCTOR(name AS STRING)
        SELF.name = name
    END FUNCTION
    PUBLIC FUNCTION DESTRUCTOR()
        PRINT "end " + SELF.name
    END FUNCTION
END CLASS
STRUCT Pair
    a AS INTEGER = 1
    b AS INTEGER = 3
END STRUCT
STRUCT Pack
    nums AS INTEGER[2] = [11, 22]
    word AS STRING = "w"
END STRUCT
STRUCT Tags
    cells AS Tag[2] = [NEW Tag("a"), NEW Tag("b")]
END STRUCT
STRUCT One
    tag AS Tag = NEW Tag("one")
END STRUCT
FUNCTION Reads(pair AS Pair, pack AS Pack, tags AS Tags, one AS One) AS STRING
    PRINT pair.a + pair.b + pack.nums[0] + LEN(tags.cells)
    RETURN pack.word + one.tag.name
END FUNCTION
"#;

/// Runs `body` as `Start`, after `declarations`, and expects these lines and
/// then `last`, followed by the ends of the locals in `ends`.
fn prints(declarations: &str, body: &str, lines: &[&str], ends: &[&str]) {
    let body = body.trim_matches('\n');
    let source = format!(
        "{TYPES}{declarations}\nFUNCTION Start() AS VOID\n{body}\n    PRINT \"last\"\nEND FUNCTION\n"
    );
    let mut expected = String::new();
    for line in lines.iter().chain(&["last"]).chain(ends) {
        expected.push_str(line);
        expected.push('\n');
    }
    support::dual_parity(&source, Some(&expected));
}

/// A function `Many` that makes a vector of type `ty` and returns it.
fn many(ty: &str) -> String {
    format!("FUNCTION Many() AS {ty}\n    LET v AS {ty}\n    RETURN v\nEND FUNCTION")
}

#[test]
fn a_default_makes_every_element() {
    prints(
        "",
        r"
    LET v AS Pack[2]
    PRINT v[1].nums[1]
    PRINT v[0].word",
        &["22", "w"],
        &[],
    );
    prints(
        "",
        r"
    LET v AS Pack[2][2]
    PRINT v[1][0].nums[1]
    PRINT v[1][1].word",
        &["22", "w"],
        &[],
    );
    prints(
        "",
        r"
    LET v AS Pair[2][2]
    PRINT v[1][0].a
    PRINT v[1][1].b",
        &["1", "3"],
        &[],
    );
}

#[test]
fn a_default_gives_each_element_objects_of_its_own() {
    prints(
        "",
        r"
    LET v AS One[2]
    PRINT LEN(v)",
        &["2"],
        &["end one", "end one"],
    );
    prints(
        "",
        r"
    LET v AS Tags[2]
    PRINT LEN(v)",
        &["2"],
        &["end a", "end b", "end a", "end b"],
    );
    prints(
        "",
        r"
    LET v AS One[2][2]
    PRINT v[1][0].tag.name",
        &["one"],
        &["end one", "end one", "end one", "end one"],
    );
}

#[test]
fn a_default_in_a_loop_ends_with_each_turn() {
    prints(
        "",
        r"
    FOR i AS INTEGER = 1 TO 2
        LET v AS One[2]
        PRINT v[1].tag.name
    END FOR",
        &["one", "end one", "end one", "one", "end one", "end one"],
        &[],
    );
}

#[test]
fn a_stored_element_is_a_copy() {
    prints(
        "",
        r"
    LET v AS Pair[2][2]
    LET x AS Pair
    x.b = 9
    v[1][0] = x
    x.b = 5
    PRINT v[1][0].b
    PRINT v[0][1].b",
        &["9", "3"],
        &[],
    );
    prints(
        "",
        r"
    LET v AS Pack[2]
    LET x AS Pack
    x.nums[0] = 9
    v[1] = x
    x.nums[0] = 5
    PRINT v[1].nums[0]
    PRINT v[0].nums[0]",
        &["9", "11"],
        &[],
    );
}

#[test]
fn a_store_ends_the_objects_it_replaces() {
    prints(
        "",
        r#"
    LET v AS One[2]
    LET x AS One
    v[1] = x
    PRINT "set""#,
        &["end one", "set"],
        &["end one", "end one"],
    );
    prints(
        "",
        r#"
    LET v AS Tags[1]
    LET x AS Tags
    v[0] = x
    PRINT "set""#,
        &["end a", "end b", "set"],
        &["end a", "end b"],
    );
    prints(
        "",
        r#"
    LET v AS One[2]
    LET w AS One[2]
    v = w
    PRINT "set""#,
        &["end one", "end one", "set"],
        &["end one", "end one"],
    );
}

#[test]
fn a_copied_vector_shares_no_element() {
    prints(
        "",
        r"
    LET v AS Pair[2][2]
    LET x AS Pair
    LET w AS Pair[2][2] = v
    x.b = 9
    w[1][0] = x
    PRINT w[1][0].b
    PRINT v[1][0].b",
        &["9", "3"],
        &[],
    );
    prints(
        "",
        r"
    LET v AS One[2]
    LET w AS One[2] = v
    PRINT w[1].tag.name",
        &["one"],
        &["end one", "end one"],
    );
}

#[test]
fn a_row_of_structs_is_a_value() {
    prints(
        "",
        r"
    LET v AS Pair[2][2]
    LET r AS Pair[2] = v[1]
    PRINT r[0].b",
        &["3"],
        &[],
    );
    prints(
        "",
        r"
    LET v AS Pair[2][2]
    LET r AS Pair[2]
    LET x AS Pair
    x.b = 9
    r[1] = x
    v[0] = r
    PRINT v[0][1].b
    PRINT v[1][1].b",
        &["9", "3"],
        &[],
    );
    prints(
        "",
        r#"
    LET v AS One[2][1]
    LET r AS One[1]
    v[0] = r
    PRINT "set""#,
        &["end one", "set"],
        &["end one", "end one"],
    );
}

#[test]
fn a_row_of_objects_ends_when_it_is_replaced() {
    prints(
        "",
        r#"
    LET v AS Tag[2][1] = [[NEW Tag("a")], [NEW Tag("b")]]
    LET r AS Tag[1] = [NEW Tag("c")]
    v[0] = r
    PRINT "set""#,
        &["end a", "set"],
        &["end c", "end b"],
    );
}

#[test]
fn a_literal_copies_its_elements() {
    prints(
        "",
        r"
    LET t AS Tags
    LET v AS Tags[1] = [t]
    PRINT LEN(v)",
        &["1"],
        &["end a", "end b"],
    );
    prints(
        "",
        r"
    LET x AS Pair
    LET v AS Pair[1][2] = [[x, x]]
    x.b = 9
    PRINT v[0][1].b",
        &["3"],
        &[],
    );
}

#[test]
fn a_parameter_is_a_copy() {
    let sum =
        "FUNCTION Sum(m AS Pair[2][2]) AS INTEGER\n    RETURN m[0][0].b + m[1][1].b\nEND FUNCTION";
    prints(
        sum,
        r"
    LET v AS Pair[2][2]
    PRINT Sum(v)",
        &["6"],
        &[],
    );
    let name = "FUNCTION Name(m AS One[2]) AS STRING\n    RETURN m[1].tag.name\nEND FUNCTION";
    prints(
        name,
        r"
    LET v AS One[2]
    PRINT Name(v)
    PRINT Name(v)",
        &["one", "one"],
        &["end one", "end one"],
    );
}

#[test]
fn a_function_returns_a_vector_of_structs() {
    prints(
        &many("Pack[2]"),
        r"
    LET v AS Pack[2] = Many()
    PRINT v[1].nums[0]
    PRINT v[0].word",
        &["11", "w"],
        &[],
    );
    prints(
        &many("Pair[2][2]"),
        r"
    LET v AS Pair[2][2] = Many()
    PRINT v[1][0].b",
        &["3"],
        &[],
    );
    prints(
        &many("One[1]"),
        r"
    LET v AS One[1] = Many()
    PRINT LEN(v)",
        &["1"],
        &["end one"],
    );
    prints(
        &many("Tags[1]"),
        r"
    LET v AS Tags[1] = Many()
    PRINT LEN(v)",
        &["1"],
        &["end a", "end b"],
    );
}

#[test]
fn a_returned_vector_in_a_loop_ends_with_each_turn() {
    prints(
        &many("Tags[1]"),
        r"
    FOR i AS INTEGER = 1 TO 2
        LET v AS Tags[1] = Many()
        PRINT v[0].cells[0].name
    END FOR",
        &["a", "end a", "end b", "a", "end a", "end b"],
        &[],
    );
}

#[test]
fn a_field_holds_a_vector_of_structs() {
    prints(
        "STRUCT Row\n    cells AS Pair[2]\nEND STRUCT",
        r"
    LET g AS Row
    LET h AS Row = g
    PRINT h.cells[1].b
    PRINT h.cells[0].a",
        &["3", "1"],
        &[],
    );
    prints(
        "STRUCT Grid\n    cells AS Pair[2][2]\nEND STRUCT",
        r"
    LET g AS Grid
    LET x AS Pair
    x.b = 8
    g.cells[1][0] = x
    LET h AS Grid = g
    PRINT h.cells[1][0].b
    PRINT h.cells[0][0].b",
        &["8", "3"],
        &[],
    );
    prints(
        "STRUCT Shelf\n    cells AS One[2]\nEND STRUCT",
        r"
    LET g AS Shelf
    LET h AS Shelf = g
    PRINT h.cells[1].tag.name",
        &["one"],
        &["end one", "end one"],
    );
}

#[test]
fn an_object_holds_a_vector_of_structs() {
    let shelf = "CLASS Shelf\n    PUBLIC cells AS Tags[2]\n    PUBLIC FUNCTION CONSTRUCTOR()\n    END FUNCTION\nEND CLASS";
    prints(
        shelf,
        r"
    LET s AS Shelf = NEW Shelf()
    PRINT s.cells[1].cells[0].name",
        &["a"],
        &["end a", "end b", "end a", "end b"],
    );
}

#[test]
fn a_static_holds_a_vector_of_structs() {
    let keep = "CLASS Keep\n    PUBLIC STATIC cells AS Pair[2][2]\n    PUBLIC STATIC row AS Pack[2]\nEND CLASS";
    prints(
        keep,
        r"
    LET x AS Pair
    x.b = 7
    Keep.cells[1][1] = x
    PRINT Keep.cells[1][1].b
    PRINT Keep.cells[0][1].b
    PRINT Keep.row[1].nums[1]",
        &["7", "3", "22"],
        &[],
    );
}
#[test]
fn a_store_of_a_row_ends_each_object_once_wherever_the_row_is() {
    let owners = "CLASS Keep\n    PUBLIC STATIC rows AS One[2][1]\nEND CLASS\nSTRUCT Shelf\n    cells AS One[2][1]\nEND STRUCT\nCLASS Box\n    PUBLIC shelf AS Shelf\n    PUBLIC FUNCTION CONSTRUCTOR()\n    END FUNCTION\nEND CLASS";
    prints(
        owners,
        r"
    LET r AS One[1]
    PRINT 1
    Keep.rows[1] = r
    PRINT 2
    LET b AS Box = NEW Box()
    b.shelf.cells[0] = r
    PRINT 3
    LET s AS Shelf = b.shelf
    s.cells[1] = r
    PRINT 4
    RELEASE b",
        &["1", "end one", "2", "end one", "3", "4", "end one"],
        &[],
    );
}

#[test]
fn an_overridden_method_returns_a_vector_of_structs() {
    let classes = "CLASS Base\n    PUBLIC FUNCTION CONSTRUCTOR()\n    END FUNCTION\n    PUBLIC FUNCTION Get() AS Pack[2]\n        LET v AS Pack[2]\n        RETURN v\n    END FUNCTION\nEND CLASS\nCLASS Child EXTENDS Base\n    PUBLIC FUNCTION CONSTRUCTOR()\n    END FUNCTION\n    PUBLIC OVERRIDE FUNCTION Get() AS Pack[2]\n        LET v AS Pack[2]\n        LET x AS Pack\n        x.nums[1] = 77\n        v[1] = x\n        RETURN v\n    END FUNCTION\nEND CLASS";
    prints(
        classes,
        r"
    LET b AS Base = NEW Child()
    LET m AS Pack[2][2]
    m[1] = b.Get()
    PRINT m[1][1].nums[1]
    PRINT m[1][0].nums[1]
    PRINT m[0][1].nums[1]",
        &["77", "22", "22"],
        &[],
    );
}

#[test]
fn a_vector_of_no_structs_is_empty() {
    prints(
        "",
        r"
    LET none AS Pack[0]
    LET rows AS Pack[2][0]
    PRINT LEN(none)
    PRINT LEN(rows)",
        &["0", "0"],
        &[],
    );
}

/// The object a store below an element replaces ends with the store, wherever
/// the element is and however deep the field.
#[test]
fn a_store_into_a_field_of_an_element_ends_what_it_replaces() {
    let slot = "STRUCT Slot\n    tag AS Tag OR NULL = NULL\n    \
                pair AS Tag[2] = [NEW Tag(\"p\"), NEW Tag(\"q\")]\nEND STRUCT\n\
                FUNCTION Read(slot AS Slot) AS BOOLEAN\n    PRINT slot.pair[0].name\n    \
                RETURN slot.tag IS NULL\nEND FUNCTION";
    let owners = "STRUCT Outer\n    slot AS Slot\nEND STRUCT\nCLASS Holder\n    \
                  PUBLIC slots AS Slot[1]\n    PUBLIC FUNCTION CONSTRUCTOR()\n    \
                  END FUNCTION\nEND CLASS";
    prints(
        slot,
        r#"
    LET v AS Slot[2]
    v[0].tag = NEW Tag("a")
    v[0].tag = NULL
    PRINT "null"
    FOR i AS INTEGER = 1 TO 2
        v[1].tag = NEW Tag("turn")
        PRINT i
    END FOR
    v[1].pair[0] = NEW Tag("r")
    PRINT Read(v[1])"#,
        &["end a", "null", "1", "end turn", "2", "end p", "r", "FALSE"],
        &["end p", "end q", "end r", "end q", "end turn"],
    );
    prints(
        &format!("{slot}\n{owners}"),
        r#"
    LET o AS Outer[1][1]
    o[0][0].slot.tag = NEW Tag("a")
    o[0][0].slot.tag = NEW Tag("b")
    PRINT "nested"
    LET h AS Holder = NEW Holder()
    h.slots[0].tag = NEW Tag("c")
    h.slots[0].tag = NULL
    PRINT Read(h.slots[0]), Read(o[0][0].slot)"#,
        &["end a", "nested", "end c", "p", "p", "TRUE FALSE"],
        &["end p", "end q", "end p", "end q", "end b"],
    );
}

const DYNAMIC_STRUCT_VECTOR_PROGRAM: &str = r#"CLASS Tag
    PUBLIC name AS STRING
    PUBLIC FUNCTION CONSTRUCTOR(name AS STRING)
        SELF.name = name
    END FUNCTION
    PUBLIC FUNCTION DESTRUCTOR()
        PRINT "end " + SELF.name
    END FUNCTION
END CLASS

STRUCT Pair
    a AS INTEGER = 1
    b AS INTEGER = 3
END STRUCT

STRUCT Pack
    nums AS INTEGER[2] = [11, 22]
    word AS STRING = "w"
END STRUCT

STRUCT One
    tag AS Tag = NEW Tag("one")
END STRUCT

STRUCT Tags
    cells AS Tag[2] = [NEW Tag("a"), NEW Tag("b")]
END STRUCT

FUNCTION MakePack(label AS STRING, x AS INTEGER, y AS INTEGER) AS Pack
    LET p AS Pack
    p.word = label + "!"
    p.nums = [x, y]
    RETURN p
END FUNCTION

FUNCTION Start() AS VOID
    LET zero AS INTEGER = 0
    LET empty AS Pair[zero]
    LET emptyPacks AS Pack[zero]
    PRINT LEN(empty), LEN(emptyPacks)

    LET n AS INTEGER = 3
    LET pairs AS Pair[n]
    pairs[1].a = 10
    LET other AS Pair
    other.a = 7
    other.b = 8
    pairs[2] = other
    other.a = 99
    PRINT LEN(pairs), pairs[0].a, pairs[0].b, pairs[1].a, pairs[2].a, pairs[2].b

    LET packs AS Pack[n]
    packs[0].word = "p" + "0"
    packs[0].nums[0] = 44
    packs[1] = MakePack("p1", 55, 66)
    PRINT packs[0].word, packs[0].nums[0], packs[0].nums[1]
    PRINT packs[1].word, packs[1].nums[0], packs[1].nums[1]
    PRINT packs[2].word, packs[2].nums[0], packs[2].nums[1]

    FOR k AS INTEGER = 1 TO 2
        LET loopPacks AS Pack[k]
        loopPacks[0].word = "loop" + STR(k)
        loopPacks[0].nums[1] = k * 10
        LET loopOnes AS One[k]
        PRINT loopPacks[0].word, loopPacks[0].nums[1], LEN(loopOnes)
    END FOR

    LET m AS INTEGER = 2
    LET tags AS Tags[m]
    tags[0].cells[0] = NEW Tag("first")
    PRINT tags[0].cells[0].name, tags[1].cells[1].name
    PRINT "last"
END FUNCTION
"#;

#[test]
fn dynamic_struct_vector_defaults_updates_and_destruction() {
    let label = "dynamic-struct-vector";
    let expected = "\
0 0
3 1 3 10 7 8
p0 44 22
p1! 55 66
w 11 22
loop1 10 1
end one
loop2 20 2
end one
end one
end a
first b
last
end first
end b
end a
end b
";
    support::assert_all_print(label, DYNAMIC_STRUCT_VECTOR_PROGRAM, expected);
    #[cfg(unix)]
    {
        use support::matrix::{Cell, leak_failures};
        let failures = leak_failures(
            &[Cell {
                name: label.to_owned(),
                source: DYNAMIC_STRUCT_VECTOR_PROGRAM.to_owned(),
                expected: expected.to_owned(),
            }],
            label,
        );
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }
}

#[test]
fn dynamic_struct_vector_negative_bounds_and_overflow() {
    let cases = [
        (
            "dyn-struct-neg-len",
            "STRUCT Pair\n    a AS INTEGER = 1\nEND STRUCT\nFUNCTION Start() AS VOID\n    LET n AS INTEGER = -1\n    LET v AS Pair[n]\n    PRINT LEN(v)\nEND FUNCTION\n",
            "INVALID_VECTOR_DIMENSION",
        ),
        (
            "dyn-struct-zero-oob",
            "STRUCT Pair\n    a AS INTEGER = 1\nEND STRUCT\nFUNCTION Start() AS VOID\n    LET n AS INTEGER = 0\n    LET v AS Pair[n]\n    PRINT v[0].a\nEND FUNCTION\n",
            "INDEX_OUT_OF_BOUNDS",
        ),
        (
            "dyn-struct-overflow-len",
            "STRUCT Pair\n    a AS INTEGER = 1\nEND STRUCT\nFUNCTION Start() AS VOID\n    LET n AS UINT64 = 9223372036854775808\n    LET v AS Pair[n]\n    PRINT LEN(v)\nEND FUNCTION\n",
            "NUMERIC_OVERFLOW",
        ),
    ];
    let timeout = std::time::Duration::from_secs(60);
    for (name, source, expected_code) in cases {
        let dir = support::TestDir::new(name).expect("create test dir");
        let path = dir.join("main.bn");
        std::fs::write(&path, source).expect("write source");
        let mut interpreted =
            support::run(support::bni().arg("run").arg(&path), None, timeout).expect("run bni");
        interpreted.accept_expected_status();
        assert_eq!(interpreted.status.code(), Some(1), "bni {name} status");
        let bni_err = String::from_utf8_lossy(&interpreted.stderr);
        assert!(
            bni_err.contains(expected_code),
            "bni {name} stderr: {bni_err}"
        );
        for options in [&[][..], &["--dynamic-libraries"]] {
            let exe = dir.join(format!("main{}", std::env::consts::EXE_SUFFIX));
            let build = support::run(
                support::bnc().args(options).arg(&path).arg("-o").arg(&exe),
                None,
                timeout,
            )
            .expect("run bnc");
            assert!(
                build.status.success(),
                "bnc {options:?} {name}: {}",
                String::from_utf8_lossy(&build.stderr)
            );
            let mut ran = support::run(&mut std::process::Command::new(&exe), None, timeout)
                .expect("run native");
            ran.accept_expected_status();
            assert_eq!(
                ran.status.code(),
                Some(1),
                "native {options:?} {name} status"
            );
            let nat_err = String::from_utf8_lossy(&ran.stderr);
            assert!(
                nat_err.contains(expected_code),
                "native {options:?} {name} stderr: {nat_err}"
            );
        }
    }
}

const DYNAMIC_MULTIDIMENSIONAL_STRUCT_VECTOR_PROGRAM: &str = r"STRUCT Pair
    a AS INTEGER = 1
    b AS INTEGER = 2
END STRUCT

FUNCTION Start() AS VOID
    LET n AS INTEGER = 2
    LET grid AS Pair[n][2]
    PRINT LEN(grid), grid[0][0].a, grid[1][1].b
    PRINT grid

    grid[1][0].a = 9
    PRINT grid[1][0].a, grid[0][0].a

    LET row AS Pair[2] = grid[1]
    row[0].a = 7
    grid[1] = row
    PRINT grid[1][0].a, row[0].a

    LET m AS INTEGER = 3
    LET wide AS Pair[m][2]
    PRINT LEN(wide), wide[2][1].b, wide[0][1].a
    wide[2][1].b = 8
    PRINT wide[2][1].b, wide[1][0].a
END FUNCTION
";

#[test]
fn dynamic_multidimensional_struct_vector_matches_all_backends() {
    let label = "dynamic-multidimensional-struct-vector";
    let expected = "\
4 1 2
[[Pair, Pair], [Pair, Pair]]
9 1
7 7
6 2 1
8 1
";
    support::assert_all_print(
        label,
        DYNAMIC_MULTIDIMENSIONAL_STRUCT_VECTOR_PROGRAM,
        expected,
    );
    #[cfg(unix)]
    {
        use support::matrix::{Cell, leak_failures};
        let failures = leak_failures(
            &[Cell {
                name: label.to_owned(),
                source: DYNAMIC_MULTIDIMENSIONAL_STRUCT_VECTOR_PROGRAM.to_owned(),
                expected: expected.to_owned(),
            }],
            label,
        );
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }
}

#[test]
fn dynamic_multidimensional_struct_vector_above_integer_stops_before_allocating() {
    // The row length times the element size wraps to a small allocation for
    // the first one; the product of the dimensions is above INTEGER in all.
    for (label, rows, row) in [
        ("wrapped-size", "644245286", "2147483009"),
        ("product", "715827883", "3"),
        ("row-product", "1", "70000][70000"),
    ] {
        let source = format!(
            "STRUCT Pair\n    a AS INTEGER = 1\n    b AS INTEGER = 2\nEND STRUCT\n\n\
             FUNCTION Rows(n AS INTEGER) AS INTEGER\n    LET g AS Pair[n][{row}]\n    \
             PRINT \"allocated\"\n    RETURN LEN(g)\nEND FUNCTION\n\n\
             FUNCTION Start() AS VOID\n    PRINT \"start\"\n    PRINT Rows({rows})\nEND FUNCTION\n"
        );
        let label = format!("dynamic-multidimensional-{label}");
        support::assert_all_stop(&label, &source, "start\n", "NUMERIC_OVERFLOW");
    }
}

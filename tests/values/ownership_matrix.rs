// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Ownership conformance matrix: every way of holding an object (local,
//! parameter, return, field from
//! outside and from a method, `STRUCT` field, vector element, `STATIC`,
//! `WEAK`, alternatives) crossed with every way of letting it go (end of
//! scope, reassignment, `RELEASE`, end of the owner). Each cell is one
//! program whose `DESTRUCTOR` prints a line, so the output shows when each
//! object is freed; the expected output follows the ARC rules of 0.7.md
//! ("Memory model (ARC)", "`RELEASE`"), never one backend's output. Each
//! cell runs in its own function, so the release at its end is observed
//! before `after`, and no cell depends on the order of releases inside one
//! block (0.7.md leaves it unspecified).

use super::support;

use std::time::Duration;

#[cfg(unix)]
use support::matrix::{leak_failures, sanitizer_failures};
use support::{
    TestDir, bnc, bni,
    matrix::{Cell, KnownFailures, run_matrix, selected},
    run,
};

const HEADER: &str = "CLASS Box
    PUBLIC name AS STRING = \"\"
    PUBLIC FUNCTION CONSTRUCTOR(label AS STRING)
        SELF.name = label
    END FUNCTION
    PUBLIC FUNCTION DESTRUCTOR()
        PRINT \"free\", SELF.name
    END FUNCTION
END CLASS

CLASS Holder
    PUBLIC slot AS Box OR NULL = NULL
    PUBLIC general AS Box OR STRING = \"\"
    PUBLIC STATIC shared AS Box OR NULL = NULL
    PUBLIC FUNCTION CONSTRUCTOR()
    END FUNCTION
    PUBLIC FUNCTION Put(item AS Box OR NULL) AS VOID
        SELF.slot = item
    END FUNCTION
END CLASS

STRUCT Pair
    item AS Box OR NULL = NULL
END STRUCT

FUNCTION Use(x AS Box) AS VOID
    PRINT \"in\"
END FUNCTION

FUNCTION Make(label AS STRING) AS Box
    RETURN NEW Box(label)
END FUNCTION

FUNCTION Report(x AS Box OR NULL) AS VOID
    PRINT x IS NULL
END FUNCTION

FUNCTION ReleaseParameter(x AS Box) AS VOID
    RELEASE x
    PRINT \"in\"
END FUNCTION

";

/// One cell: its name (`holding / letting go`), the body of `Case`, and the
/// exact output the rules give.
const CELLS: &[(&str, &str, &str)] = &[
    (
        "local / end of scope",
        "LET b AS Box = NEW Box(\"b\")",
        "free b\nafter\n",
    ),
    (
        "local / reassignment",
        "LET b AS Box = NEW Box(\"b1\")\n    b = NEW Box(\"b2\")\n    PRINT \"mid\"",
        "free b1\nmid\nfree b2\nafter\n",
    ),
    (
        "local / RELEASE",
        "LET b AS Box = NEW Box(\"b\")\n    RELEASE b\n    PRINT \"mid\"",
        "free b\nmid\nafter\n",
    ),
    (
        "alias / RELEASE of one alias",
        "LET a AS Box = NEW Box(\"a\")\n    LET c AS Box = a\n    RELEASE a\n    PRINT \"mid\"",
        "mid\nfree a\nafter\n",
    ),
    (
        "parameter / borrowed by the callee",
        "LET b AS Box = NEW Box(\"b\")\n    Use(b)\n    PRINT \"mid\"",
        "in\nmid\nfree b\nafter\n",
    ),
    (
        "parameter / temporary argument",
        "Use(NEW Box(\"t\"))\n    PRINT \"mid\"",
        "in\nfree t\nmid\nafter\n",
    ),
    (
        "return / kept by the caller",
        "LET b AS Box = Make(\"r\")\n    PRINT \"mid\"",
        "mid\nfree r\nafter\n",
    ),
    (
        "return / discarded",
        "Make(\"d\")\n    PRINT \"mid\"",
        "free d\nmid\nafter\n",
    ),
    (
        "field from outside / reassignment",
        "LET h AS Holder = NEW Holder()\n    h.slot = NEW Box(\"f1\")\n    h.slot = NEW Box(\"f2\")\n    PRINT \"mid\"",
        "free f1\nmid\nfree f2\nafter\n",
    ),
    (
        "field from outside / set to NULL",
        "LET h AS Holder = NEW Holder()\n    h.slot = NEW Box(\"f\")\n    h.slot = NULL\n    PRINT \"mid\"",
        "free f\nmid\nafter\n",
    ),
    (
        "field from outside / RELEASE of the owner",
        "LET h AS Holder = NEW Holder()\n    h.slot = NEW Box(\"f\")\n    RELEASE h\n    PRINT \"mid\"",
        "free f\nmid\nafter\n",
    ),
    (
        "field from outside / alias outlives the owner",
        "LET k AS Box = NEW Box(\"k\")\n    LET h AS Holder = NEW Holder()\n    h.slot = k\n    RELEASE h\n    PRINT \"mid\"",
        "mid\nfree k\nafter\n",
    ),
    (
        "field from a method / reassignment",
        "LET h AS Holder = NEW Holder()\n    h.Put(NEW Box(\"m1\"))\n    h.Put(NEW Box(\"m2\"))\n    PRINT \"mid\"",
        "free m1\nmid\nfree m2\nafter\n",
    ),
    (
        "field from a method / set to NULL",
        "LET h AS Holder = NEW Holder()\n    h.Put(NEW Box(\"m\"))\n    h.Put(NULL)\n    PRINT \"mid\"",
        "free m\nmid\nafter\n",
    ),
    (
        "STATIC / reassignment",
        "Holder.shared = NEW Box(\"s1\")\n    Holder.shared = NEW Box(\"s2\")\n    PRINT \"mid\"\n    Holder.shared = NULL",
        "free s1\nmid\nfree s2\nafter\n",
    ),
    (
        "STATIC / alias outlives the static",
        "LET k AS Box = NEW Box(\"k\")\n    Holder.shared = k\n    Holder.shared = NULL\n    PRINT \"mid\"",
        "mid\nfree k\nafter\n",
    ),
    (
        "STRUCT field / reassignment",
        "LET p AS Pair\n    p.item = NEW Box(\"p1\")\n    p.item = NEW Box(\"p2\")\n    PRINT \"mid\"",
        "free p1\nmid\nfree p2\nafter\n",
    ),
    (
        "STRUCT field / RELEASE of the struct",
        "LET p AS Pair\n    p.item = NEW Box(\"p\")\n    RELEASE p\n    PRINT \"mid\"",
        "free p\nmid\nafter\n",
    ),
    (
        "STRUCT field / copy of the struct",
        "LET p AS Pair\n    p.item = NEW Box(\"c\")\n    LET q AS Pair = p\n    RELEASE p\n    PRINT \"mid\"",
        "mid\nfree c\nafter\n",
    ),
    (
        "vector element / reassignment",
        "LET v AS Box[1] = [NEW Box(\"v0\")]\n    v[0] = NEW Box(\"v1\")\n    PRINT \"mid\"",
        "free v0\nmid\nfree v1\nafter\n",
    ),
    (
        "vector element / RELEASE of the vector",
        "LET v AS Box[1] = [NEW Box(\"v\")]\n    RELEASE v\n    PRINT \"mid\"",
        "free v\nmid\nafter\n",
    ),
    (
        "WEAK / reads NULL after the last strong",
        "LET s AS Box = NEW Box(\"w\")\n    LET w AS WEAK Box OR NULL = s\n    RELEASE s\n    PRINT w IS NULL",
        "free w\nTRUE\nafter\n",
    ),
    (
        "Class OR NULL / set to NULL",
        "LET o AS Box OR NULL = NEW Box(\"o\")\n    o = NULL\n    PRINT \"mid\"",
        "free o\nmid\nafter\n",
    ),
    (
        "Class OR Error / reassignment",
        "LET e AS Box OR Error = NEW Box(\"e1\")\n    e = NEW Box(\"e2\")\n    PRINT \"mid\"",
        "free e1\nmid\nfree e2\nafter\n",
    ),
    (
        "general alternative / reassignment",
        "LET g AS Box OR STRING = NEW Box(\"g\")\n    g = \"text\"\n    PRINT \"mid\"",
        "free g\nmid\nafter\n",
    ),
    (
        "general alternative / RELEASE",
        "LET g AS Box OR STRING = NEW Box(\"g\")\n    RELEASE g\n    PRINT \"mid\"",
        "free g\nmid\nafter\n",
    ),
    (
        "general alternative field / reassignment",
        "LET h AS Holder = NEW Holder()\n    h.general = NEW Box(\"g\")\n    h.general = \"text\"\n    PRINT \"mid\"",
        "free g\nmid\nafter\n",
    ),
    (
        "alias / end of scope of both",
        "LET a AS Box = NEW Box(\"a\")\n    LET c AS Box = a\n    PRINT \"mid\"",
        "mid\nfree a\nafter\n",
    ),
    (
        "alias / reassignment of one alias",
        "LET a AS Box = NEW Box(\"a\")\n    LET c AS Box = a\n    a = NEW Box(\"n\")\n    PRINT \"mid\"\n    RELEASE c\n    PRINT \"c gone\"\n    RELEASE a",
        "mid\nfree a\nc gone\nfree n\nafter\n",
    ),
    (
        "parameter / RELEASE in the callee",
        "LET b AS Box = NEW Box(\"b\")\n    ReleaseParameter(b)\n    PRINT \"mid\"",
        "in\nmid\nfree b\nafter\n",
    ),
    (
        "return / RELEASE of the received value",
        "LET b AS Box = Make(\"r\")\n    RELEASE b\n    PRINT \"mid\"",
        "free r\nmid\nafter\n",
    ),
    (
        "field from outside / end of scope of the owner",
        "LET h AS Holder = NEW Holder()\n    h.slot = NEW Box(\"f\")\n    PRINT \"mid\"",
        "mid\nfree f\nafter\n",
    ),
    (
        "field from a method / end of scope of the owner",
        "LET h AS Holder = NEW Holder()\n    h.Put(NEW Box(\"m\"))\n    PRINT \"mid\"",
        "mid\nfree m\nafter\n",
    ),
    (
        "field from a method / RELEASE of the owner",
        "LET h AS Holder = NEW Holder()\n    h.Put(NEW Box(\"m\"))\n    RELEASE h\n    PRINT \"mid\"",
        "free m\nmid\nafter\n",
    ),
    (
        "STRUCT field / end of scope",
        "LET p AS Pair\n    p.item = NEW Box(\"p\")\n    PRINT \"mid\"",
        "mid\nfree p\nafter\n",
    ),
    (
        "vector element / end of scope",
        "LET v AS Box[1] = [NEW Box(\"v\")]\n    PRINT \"mid\"",
        "mid\nfree v\nafter\n",
    ),
    (
        "WEAK / an object held only by a weak binding",
        "LET w AS WEAK Box OR NULL = NULL\n    w = Make(\"w\")\n    Report(w)",
        "free w\nTRUE\nafter\n",
    ),
    (
        "WEAK / last strong reassigned",
        "LET s AS Box = NEW Box(\"w\")\n    LET w AS WEAK Box OR NULL = s\n    s = NEW Box(\"n\")\n    PRINT w IS NULL",
        "free w\nTRUE\nfree n\nafter\n",
    ),
    (
        "Class OR NULL / end of scope",
        "LET o AS Box OR NULL = NEW Box(\"o\")\n    PRINT \"mid\"",
        "mid\nfree o\nafter\n",
    ),
    (
        "Class OR NULL / RELEASE",
        "LET o AS Box OR NULL = NEW Box(\"o\")\n    RELEASE o\n    PRINT \"mid\"",
        "free o\nmid\nafter\n",
    ),
    (
        "Class OR Error / end of scope",
        "LET e AS Box OR Error = NEW Box(\"e\")\n    PRINT \"mid\"",
        "mid\nfree e\nafter\n",
    ),
    (
        "general alternative / end of scope",
        "LET g AS Box OR STRING = NEW Box(\"g\")\n    PRINT \"mid\"",
        "mid\nfree g\nafter\n",
    ),
    (
        "general alternative field / end of scope of the owner",
        "LET h AS Holder = NEW Holder()\n    h.general = NEW Box(\"g\")\n    PRINT \"mid\"",
        "mid\nfree g\nafter\n",
    ),
    (
        "loop body local / end of each iteration",
        "FOR i AS INTEGER = 1 TO 2\n        LET l AS Box = NEW Box(\"l\" + (i AS STRING))\n    END FOR\n    PRINT \"mid\"",
        "free l1\nfree l2\nmid\nafter\n",
    ),
    (
        "block local alternative / end of the IF block",
        "IF TRUE THEN\n        LET o AS Box OR NULL = NEW Box(\"o\")\n    END IF\n    PRINT \"mid\"",
        "free o\nmid\nafter\n",
    ),
    (
        "two locals of one block / reverse declaration order",
        "IF TRUE THEN\n        LET first AS Box = NEW Box(\"first\")\n        LET second AS Box = NEW Box(\"second\")\n    END IF\n    PRINT \"mid\"",
        "free second\nfree first\nmid\nafter\n",
    ),
];

/// Cells a backend does not run as the rules define, each with what it does
/// instead (a diagnostic code, or `WRONG`). A ratchet: remove a cell when
/// it passes; never add one to make the test green.
const KNOWN_BNI_FAILURES: KnownFailures = &[];
const KNOWN_BNC_FAILURES: KnownFailures = &[];

fn source(body: &str) -> String {
    format!(
        "{HEADER}FUNCTION Case() AS VOID\n    {body}\nEND FUNCTION\n\nFUNCTION Start() AS VOID\n    Case()\n    PRINT \"after\"\nEND FUNCTION\n"
    )
}

/// Every cell, with its full source.
fn cells() -> Vec<Cell> {
    CELLS
        .iter()
        .map(|(name, body, expected)| Cell {
            name: (*name).to_owned(),
            source: source(body),
            expected: (*expected).to_owned(),
        })
        .collect()
}

/// The `arc …` lines `BN_ARC_TRACE=1` writes to standard error.
fn trace(output: &support::ProcessOutput) -> Vec<String> {
    String::from_utf8_lossy(&output.stderr)
        .lines()
        .filter(|line| line.starts_with("arc "))
        .map(str::to_owned)
        .collect()
}

/// `BN_ARC_TRACE=1` (proposal `arc-shared-core-0.6.5`, "Inspection"): the
/// one core writes the same trace for every cell both backends run.
#[test]
fn the_arc_trace_is_the_same_on_both_backends() {
    let directory = TestDir::new("ownership-trace").expect("create test directory");
    let timeout = Duration::from_secs(60);
    let mut differences = Vec::new();
    let mut traced = 0;
    for (index, (cell, body, _)) in CELLS.iter().enumerate() {
        if KNOWN_BNC_FAILURES.iter().any(|(known, _)| known == cell) {
            continue;
        }
        let path = directory.join(format!("cell{index}.bn"));
        std::fs::write(&path, source(body)).expect("write cell");
        let mut interpreted = run(
            bni().env("BN_ARC_TRACE", "1").arg("run").arg(&path),
            None,
            timeout,
        )
        .expect("run bni");
        interpreted.accept_expected_status();
        let artifact = directory.join(format!("cell{index}{}", std::env::consts::EXE_SUFFIX));
        let mut built =
            run(bnc().arg(&path).arg("-o").arg(&artifact), None, timeout).expect("run bnc");
        built.accept_expected_status();
        assert!(built.status.success(), "{cell}: bnc failed");
        let mut compiled = run(
            std::process::Command::new(&artifact).env("BN_ARC_TRACE", "1"),
            None,
            timeout,
        )
        .expect("run compiled cell");
        compiled.accept_expected_status();
        let (interpreted, compiled) = (trace(&interpreted), trace(&compiled));
        if interpreted.is_empty() {
            differences.push(format!("{cell}: no trace"));
        } else if interpreted != compiled {
            differences.push(format!(
                "{cell}:\n  bni {interpreted:?}\n  bnc {compiled:?}"
            ));
        }
        traced += 1;
    }
    assert!(traced > 30, "only {traced} cells traced");
    assert!(differences.is_empty(), "{}", differences.join("\n"));
}

#[test]
fn objects_are_released_once_where_the_rules_say_on_both_backends() {
    let directory = TestDir::new("ownership-matrix").expect("create test directory");
    let cells = cells();
    // `BN_OWNERSHIP_CELL=<text>` runs only the cells whose name contains it.
    let cells = selected(cells, "BN_OWNERSHIP_CELL");
    run_matrix(&cells, &directory, KNOWN_BNI_FAILURES, KNOWN_BNC_FAILURES);
}

/// Every cell lowered with explicit ownership passes the validator's balance
/// rule (proposal `arc-shared-core-0.6.5`): each owned reference is consumed
/// exactly once on every path.
#[test]
fn ownership_lowering_balances_every_cell() {
    let directory = TestDir::new("ownership-lowering").expect("create test directory");
    let mut failures = Vec::new();
    for (index, (cell, body, _)) in CELLS.iter().enumerate() {
        let path = directory.join(format!("cell{index}.bn"));
        std::fs::write(&path, source(body)).expect("write cell");
        let graph = bn_frontend::module_graph::load(&path).expect("load cell");
        let models = bn_frontend::semantic::analyze_modules(&graph).expect("analyze cell");
        let lowered = bn_frontend::lowering::lower_graph_validated(&graph, &models);
        match lowered {
            Err(error) => failures.push(format!("{cell}: {}", error.message)),
            Ok(validated) => {
                let module = validated.as_module();
                // The lowering emits ownership operations (every cell moves
                // an object).
                let operations = module
                    .functions
                    .iter()
                    .flat_map(|function| &function.blocks)
                    .flat_map(|block| &block.instructions)
                    .filter(|instruction| {
                        matches!(
                            instruction,
                            bn_ir::Instruction::Take { .. } | bn_ir::Instruction::Retain { .. }
                        ) || matches!(
                            instruction,
                            bn_ir::Instruction::Release {
                                destructor: None,
                                ..
                            }
                        )
                    })
                    .count();
                if operations == 0 {
                    failures.push(format!("{cell}: no ownership operation was lowered"));
                }
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// Every program the repository ships (valid fixtures and examples) that
/// semantic analysis accepts lowers to IR that passes the validator,
/// including its ownership balance rule.
#[test]
fn ownership_lowering_balances_every_shipped_program() {
    let mut paths = Vec::new();
    for directory in ["tests/grammar/valid", "examples"] {
        for entry in std::fs::read_dir(directory).expect("read program directory") {
            let path = entry.expect("directory entry").path();
            if path.extension().is_some_and(|extension| extension == "bn") {
                paths.push(path);
            }
        }
    }
    paths.sort();
    let mut failures = Vec::new();
    let mut checked = 0;
    for path in &paths {
        let Ok(graph) = bn_frontend::module_graph::load(path) else {
            continue;
        };
        let Ok(models) = bn_frontend::semantic::analyze_modules(&graph) else {
            continue;
        };
        checked += 1;
        let lowered = bn_frontend::lowering::lower_graph_validated(&graph, &models);
        if let Err(error) = lowered {
            failures.push(format!(
                "{}:{}: {}",
                path.display(),
                error.span.start().line,
                error.message
            ));
        }
    }
    assert!(checked > 100, "only {checked} programs were checked");
    assert!(
        failures.is_empty(),
        "{} of {checked}:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

/// `BNDispatch` tasks share the one ARC core: four tasks that create and
/// release 2,000 objects each, at once, destroy every object exactly once on
/// both backends (counted from the `BN_ARC_TRACE` lines; their order across
/// tasks is not fixed).
#[test]
fn concurrent_tasks_destroy_every_object_once_on_both_backends() {
    let directory = TestDir::new("ownership-concurrency").expect("create test directory");
    let timeout = Duration::from_secs(120);
    let path = "tests/grammar/valid/dispatch-objects-concurrently.bn";
    let artifact = directory.join(format!("concurrent{}", std::env::consts::EXE_SUFFIX));
    let mut built = run(bnc().arg(path).arg("-o").arg(&artifact), None, timeout).expect("run bnc");
    built.accept_expected_status();
    assert!(
        built.status.success(),
        "{}",
        String::from_utf8_lossy(&built.stderr)
    );
    let mut interpreted = run(
        bni().env("BN_ARC_TRACE", "1").arg("run").arg(path),
        None,
        timeout,
    )
    .expect("run bni");
    interpreted.accept_expected_status();
    let mut compiled = run(
        std::process::Command::new(&artifact).env("BN_ARC_TRACE", "1"),
        None,
        timeout,
    )
    .expect("run the compiled program");
    compiled.accept_expected_status();
    for (backend, output) in [("bni", &interpreted), ("bnc", &compiled)] {
        assert_eq!(
            String::from_utf8_lossy(&output.stdout),
            "done\n",
            "{backend}"
        );
        let lines = trace(output);
        let count = |event: &str| {
            lines
                .iter()
                .filter(|line| line.starts_with(&format!("arc {event} Cell#")))
                .count()
        };
        assert_eq!(count("new"), 8000, "{backend}");
        assert_eq!(count("destroy"), 8000, "{backend}");
    }
}

/// Native memory safety of the ARC operations: every
/// cell both backends run, and the concurrent tasks, built with
/// `AddressSanitizer` through the `[toolchain]` clang of `bnc`'s `bnconfig.toml`,
/// print the expected output with no sanitizer report (no double release, no
/// use after release). Leak detection stays off: an object a `STATIC` holds
/// lives until the process ends, by the language rules; leaks the toolchain
/// would cause are the ARC verifier's job.
#[cfg(unix)]
#[test]
fn native_ownership_runs_clean_under_address_sanitizer() {
    let mut cells = cells()
        .into_iter()
        .filter(|cell| {
            !KNOWN_BNC_FAILURES
                .iter()
                .any(|(known, _)| *known == cell.name)
        })
        .collect::<Vec<_>>();
    cells.push(kept_copies());
    let concurrent =
        std::fs::read_to_string("tests/grammar/valid/dispatch-objects-concurrently.bn")
            .expect("concurrency program");
    cells.push(Cell {
        name: "concurrent tasks".to_owned(),
        source: concurrent,
        expected: "done\n".to_owned(),
    });
    assert!(cells.len() > 30, "only {} programs", cells.len());
    let failures = sanitizer_failures(&cells, "ownership-asan");
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// The copies that `FOR EACH` keeps of vectors its body changes.
#[cfg(unix)]
fn kept_copies() -> Cell {
    Cell {
        name: "kept copies of vectors".to_owned(),
        source: std::fs::read_to_string("tests/grammar/valid/for-each-kept-copies.bn")
            .expect("copies program"),
        expected: "10614 21116\n".to_owned(),
    }
}

/// Every way a program makes a STRING buffer of its own (a concatenation,
/// `AS STRING` of a number, a function returning one), held every way
/// (`LET`, assignment, a temporary nobody stores, `RETURN`), next to the
/// shapes that share a buffer (`AS STRING` of a STRING, a parameter, a
/// literal), and STRING vectors whose length is known only at run time. R1
/// (2026-10-29): a stored concatenation kept one reference too
/// many and never freed its buffer.
const STRING_CELLS: &[(&str, &str, &str)] = &[
    (
        "concatenation held by LET",
        "LET s AS STRING = \"hello\"\n    LET a AS STRING = s + \"!\"\n    PRINT a",
        "hello!\n",
    ),
    (
        "concatenation nobody stores",
        "LET s AS STRING = \"hello\"\n    PRINT LEN(s + \"!\")",
        "6\n",
    ),
    (
        "concatenation assigned over a buffer",
        "LET s AS STRING = \"a\" + \"b\"\n    s = s + \"c\"\n    s = s + s\n    PRINT s",
        "abcabc\n",
    ),
    (
        "nested concatenation",
        "LET s AS STRING = \"x\"\n    LET a AS STRING = s + \"-\" + s + \"-\" + s\n    PRINT a",
        "x-x-x\n",
    ),
    (
        "number AS STRING",
        "LET n AS INTEGER = 42\n    LET a AS STRING = n AS STRING\n    LET f AS STRING = 2.5 AS STRING\n    PRINT a + f + (TRUE AS STRING)",
        "422.5TRUE\n",
    ),
    (
        "STRING AS STRING shares the buffer",
        "LET s AS STRING = \"a\" + \"b\"\n    LET a AS STRING = s AS STRING\n    PRINT a, s",
        "ab ab\n",
    ),
    (
        "returned local, parameter and literal",
        "PRINT Local(), Same(Local()), Either(TRUE), Either(FALSE)",
        "ab ab xy lit\n",
    ),
    (
        "run-time length STRING vector",
        "LET n AS INTEGER = 3\n    LET v AS STRING[n]\n    v[1] = \"a\" + \"b\"\n    v[2] = v[1] + \"c\"\n    v[1] = \"x\" + \"y\"\n    PRINT LEN(v), v[0] = \"\", v[1], v[2]",
        "3 TRUE xy abc\n",
    ),
    (
        "run-time length STRING vector made again in a loop and passed on",
        "FOR i AS INTEGER = 0 TO 2\n        LET v AS STRING[i]\n        FOR j AS INTEGER = 0 TO i - 1\n            v[j] = \"n\" + (j AS STRING)\n        END FOR\n        PRINT LEN(v), Joined(v)\n    END FOR",
        "0 \n1 n0\n2 n0n1\n",
    ),
];

const STRING_FUNCTIONS: &str = "FUNCTION Local() AS STRING
    LET s AS STRING = \"a\" + \"b\"
    RETURN s
END FUNCTION

FUNCTION Same(p AS STRING) AS STRING
    RETURN p
END FUNCTION

FUNCTION Either(fresh AS BOOLEAN) AS STRING
    IF fresh THEN
        RETURN \"x\" + \"y\"
    END IF
    RETURN \"lit\"
END FUNCTION

FUNCTION Joined(values AS STRING[]) AS STRING
    LET text AS STRING = \"\"
    FOR k AS INTEGER = 0 TO LEN(values) - 1
        text = text + values[k]
    END FOR
    RETURN text
END FUNCTION

";

fn string_cells() -> Vec<Cell> {
    STRING_CELLS
        .iter()
        .map(|(name, body, expected)| Cell {
            name: (*name).to_owned(),
            source: format!(
                "{STRING_FUNCTIONS}FUNCTION Start() AS VOID\n    {body}\nEND FUNCTION\n"
            ),
            expected: (*expected).to_owned(),
        })
        .collect()
}

#[test]
fn string_buffers_print_the_same_on_both_backends() {
    let directory = TestDir::new("string-ownership-matrix").expect("create directory");
    run_matrix(&string_cells(), &directory, &[], &[]);
}

/// A native program frees every STRING buffer it made: nothing is left
/// unreachable at exit.
#[cfg(unix)]
#[test]
fn native_strings_leave_no_buffer_behind() {
    let mut cells = string_cells();
    cells.push(kept_copies());
    let failures = leak_failures(&cells, "string-leaks");
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

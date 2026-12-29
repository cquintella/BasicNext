// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! The first use of a class runs its `STATIC` initializers (0.7.md, "Static
//! field initialization and cycle detection"): a `STOP` in one ends the
//! program, and a class that uses itself meanwhile is a cycle. `bni` and `bnc`
//! end the same way.

#![allow(
    unreachable_pub,
    clippy::expect_used,
    clippy::panic,
    clippy::string_slice,
    clippy::let_underscore_must_use,
    clippy::allow_attributes_without_reason,
    reason = "integration test"
)]

#[path = "support/mod.rs"]
mod support;

use std::process::{Command, Output};

use support::{TestDir, bnc, bni};

const CYCLE: &str = "STATIC_INITIALIZATION_CYCLE";

/// Runs `source` on both backends: what each printed, its exit status and the
/// text of its errors.
fn run(source: &str) -> [(String, Option<i32>, String); 2] {
    let folder = TestDir::new("static-initialization").expect("a folder");
    let program = folder.join("program.bn");
    std::fs::write(&program, source).expect("write the program");
    let artifact = folder.join(format!("program{}", std::env::consts::EXE_SUFFIX));
    let built = bnc()
        .arg(&program)
        .arg("-o")
        .arg(&artifact)
        .output()
        .expect("run bnc");
    assert!(built.status.success(), "bnc: {built:?}");
    let read = |output: Output| {
        (
            String::from_utf8_lossy(&output.stdout).replace("\r\n", "\n"),
            output.status.code(),
            String::from_utf8_lossy(&output.stderr).replace("\r\n", "\n"),
        )
    };
    [
        read(bni().arg("run").arg(&program).output().expect("run bni")),
        read(Command::new(&artifact).output().expect("run the program")),
    ]
}

/// A class whose `DESTRUCTOR` shows that the locals are released on the way out.
const HELPERS: &str = "FUNCTION Quit() AS INTEGER
    STOP 4
END FUNCTION
CLASS Loud
    PUBLIC FUNCTION CONSTRUCTOR()
    END FUNCTION
    PUBLIC FUNCTION DESTRUCTOR()
        PRINT \"released\"
    END FUNCTION
END CLASS
";

fn stops(program: &str, printed: &str) {
    for (backend, result) in ["bni", "bnc"]
        .iter()
        .zip(run(&format!("{HELPERS}{program}")))
    {
        assert_eq!(
            (result.0.as_str(), result.1),
            (printed, Some(4)),
            "{backend}: {}",
            result.2
        );
    }
}

#[test]
fn a_stop_in_a_static_initializer_ends_the_program() {
    let class = "CLASS A
    PUBLIC STATIC x AS INTEGER = Quit()
    PUBLIC STATIC FUNCTION Hi() AS VOID
        PRINT \"hi\"
    END FUNCTION
END CLASS
";
    for (used, printed) in [
        ("PRINT A.x", "begin\nreleased\n"),
        ("A.x = 1", "begin\nreleased\n"),
        ("A.x += 1", "begin\nreleased\n"),
        ("A.Hi()", "begin\nreleased\n"),
        ("LET copy AS INTEGER = 1 + A.x", "begin\nreleased\n"),
        (
            "IF TRUE AND A.x > 0 THEN PRINT \"yes\"",
            "begin\nreleased\n",
        ),
    ] {
        stops(
            &format!(
                "{class}FUNCTION Start() AS VOID\n    LET loud AS Loud = NEW Loud()\n    PRINT \"begin\"\n    {used}\n    PRINT \"never\"\nEND FUNCTION\n"
            ),
            printed,
        );
    }
}

#[test]
fn a_stop_reaches_the_program_through_another_class() {
    stops(
        "CLASS B
    PUBLIC STATIC y AS INTEGER = Quit()
END CLASS
CLASS A
    PUBLIC STATIC x AS INTEGER = B.y + 1
END CLASS
FUNCTION Read() AS INTEGER
    LET loud AS Loud = NEW Loud()
    RETURN A.x
END FUNCTION
FUNCTION Start() AS VOID
    PRINT Read()
    PRINT \"never\"
END FUNCTION
",
        "released\n",
    );
}

/// A text the program stores in a class that stops is released: the run with
/// the count verifier on finds nothing left.
#[test]
fn a_value_on_its_way_to_a_class_that_stops_is_released() {
    stops(
        "CLASS A
    PUBLIC STATIC code AS INTEGER = Quit()
    PUBLIC STATIC loud AS Loud OR NULL = NULL
END CLASS
FUNCTION Start() AS VOID
    A.loud = NEW Loud()
    PRINT \"never\"
END FUNCTION
",
        "released\n",
    );
}

fn cycles(program: &str, printed: &str) {
    let [interpreted, compiled] = run(program);
    for (backend, result) in [("bni", &interpreted), ("bnc", &compiled)] {
        assert_eq!(
            (result.0.as_str(), result.1),
            (printed, Some(1)),
            "{backend}: {}",
            result.2
        );
        assert!(result.2.contains(CYCLE), "{backend}: {}", result.2);
    }
    let text = |errors: &str| {
        errors
            .lines()
            .find(|line| line.contains(CYCLE))
            .map(str::to_owned)
    };
    assert_eq!(
        text(&interpreted.2),
        text(&compiled.2),
        "both backends name the class alike"
    );
}

#[test]
fn two_classes_that_wait_for_each_other_are_a_cycle() {
    cycles(
        "CLASS A
    PUBLIC STATIC x AS INTEGER = B.y + 1
END CLASS
CLASS B
    PUBLIC STATIC y AS INTEGER = A.x + 1
END CLASS
FUNCTION Start() AS VOID
    PRINT \"begin\"
    PRINT A.x
END FUNCTION
",
        "begin\n",
    );
}

#[test]
fn a_class_that_calls_itself_while_it_is_initialized_is_a_cycle() {
    cycles(
        "CLASS A
    PUBLIC STATIC x AS INTEGER = A.Get()
    PUBLIC STATIC FUNCTION Get() AS INTEGER
        RETURN 1
    END FUNCTION
END CLASS
FUNCTION Start() AS VOID
    PRINT A.x
END FUNCTION
",
        "",
    );
}

#[test]
fn a_class_is_initialized_once_and_in_order() {
    let program = "FUNCTION Say(text AS STRING) AS INTEGER
    PRINT text
    RETURN 1
END FUNCTION
CLASS B
    PUBLIC STATIC y AS INTEGER = Say(\"b\")
END CLASS
CLASS A
    PUBLIC STATIC x AS INTEGER = Say(\"a1\") + B.y
    PUBLIC STATIC z AS INTEGER = Say(\"a2\")
END CLASS
CLASS Never
    PUBLIC STATIC n AS INTEGER = Say(\"never\")
END CLASS
FUNCTION Start() AS VOID
    PRINT \"begin\"
    PRINT A.x + A.z + B.y
    PRINT A.x
END FUNCTION
";
    for result in run(program) {
        assert_eq!(
            (result.0.as_str(), result.1),
            ("begin\na1\nb\na2\n4\n2\n", Some(0)),
            "{}",
            result.2
        );
    }
}

/// Each task starts from classes that no one used yet.
#[test]
fn a_task_initializes_its_own_classes() {
    let program = "CLASS A
    PUBLIC STATIC x AS INTEGER = Say()
END CLASS
FUNCTION Say() AS INTEGER
    PRINT \"init\"
    RETURN 3
END FUNCTION
ASYNC FUNCTION Work() AS INTEGER OR Error
    RETURN A.x
END FUNCTION
FUNCTION Start() AS VOID
    PRINT A.x
    FOR i = 1 TO 2
        LET task AS Task OR Error = ASYNC Work()
        IF task IS Task THEN
            LET result AS INTEGER OR Error = AWAIT(task, 5000)
            PRINT result
        END IF
    END FOR
END FUNCTION
";
    for result in run(program) {
        assert_eq!(
            (result.0.as_str(), result.1),
            ("init\n3\ninit\n3\ninit\n3\n", Some(0)),
            "{}",
            result.2
        );
    }
}

const STATIC_BASE_LIB: &str = r#"
EXPORT CLASS Base
    PUBLIC STATIC n AS INTEGER = 10
    PUBLIC STATIC items AS INTEGER[2] = [3, 4]
    PROTECTED STATIC prot AS INTEGER = 5
    PRIVATE STATIC secret AS INTEGER = 77
    PUBLIC tag AS STRING = "base"

    PUBLIC FUNCTION CONSTRUCTOR()
    END FUNCTION

    PUBLIC STATIC FUNCTION Add(delta AS INTEGER) AS INTEGER
        Base.n += delta
        RETURN Base.n
    END FUNCTION
END CLASS

CLASS HiddenMid EXTENDS Base
    PUBLIC STATIC mid AS INTEGER = 20
END CLASS

EXPORT CLASS Sub EXTENDS Base
    PUBLIC FUNCTION CONSTRUCTOR()
        SUPER()
    END FUNCTION
END CLASS

EXPORT CLASS Deep EXTENDS Sub
END CLASS

EXPORT CLASS Leaf EXTENDS HiddenMid
END CLASS
"#;

const STATIC_EXTRA_LIB: &str = r"
IMPORT StaticBase AS B

EXPORT CLASS RemoteSub EXTENDS B.Sub
END CLASS
";

const STATIC_MAIN_OK: &str = r"
IMPORT StaticBase AS L
IMPORT StaticBase.Sub AS SubAlias
IMPORT StaticExtra AS Extra

CLASS LocalSub EXTENDS Extra.RemoteSub
    PUBLIC STATIC FUNCTION BumpProtected() AS INTEGER
        LocalSub.prot += 2
        RETURN L.Sub.prot
    END FUNCTION
END CLASS

FUNCTION Start() AS VOID
    PRINT L.Sub.n, L.Base.n
    L.Sub.n = 15
    PRINT L.Base.n, L.Deep.n, L.Leaf.n, Extra.RemoteSub.n, SubAlias.n, LocalSub.n
    L.Deep.n += 5
    Extra.RemoteSub.n++
    PRINT L.Base.n, L.Sub.Add(4), L.Leaf.Add(1), Extra.RemoteSub.Add(2), SubAlias.Add(3), LocalSub.Add(5)
    L.Sub.items[0] = 30
    Extra.RemoteSub.items[1] = 40
    PRINT L.Base.items[0], L.Leaf.items[1]
    L.Leaf.mid += 7
    PRINT L.Leaf.mid
    PRINT LocalSub.BumpProtected()
END FUNCTION
";

const STATIC_REJECT_CASES: &[(&str, &str, &str, &str)] = &[
    (
        "private-static",
        r"
IMPORT StaticBase AS L
FUNCTION Start() AS VOID
    PRINT L.Sub.secret
END FUNCTION
",
        "NAME_NOT_FOUND",
        "secret",
    ),
    (
        "missing-static",
        r"
IMPORT StaticBase AS L
FUNCTION Start() AS VOID
    PRINT L.Sub.missing
END FUNCTION
",
        "NAME_NOT_FOUND",
        "missing",
    ),
    (
        "protected-outside-hierarchy",
        r"
IMPORT StaticBase AS L
FUNCTION Start() AS VOID
    PRINT L.Sub.prot
END FUNCTION
",
        "PROTECTED_ACCESS",
        "prot",
    ),
    (
        "static-method-write",
        r"
IMPORT StaticBase AS L
FUNCTION Other(x AS INTEGER) AS INTEGER
    RETURN x
END FUNCTION
FUNCTION Start() AS VOID
    L.Sub.Add = Other
END FUNCTION
",
        "TYPE_MISMATCH",
        "Add",
    ),
    (
        "instance-access-to-static",
        r"
IMPORT StaticBase AS L
FUNCTION Start() AS VOID
    LET s AS L.Sub = NEW L.Sub()
    PRINT s.n
END FUNCTION
",
        "TYPE_MISMATCH",
        "instance member",
    ),
    (
        "type-access-to-instance",
        r"
IMPORT StaticBase AS L
FUNCTION Start() AS VOID
    PRINT L.Sub.tag
END FUNCTION
",
        "TYPE_MISMATCH",
        "STATIC member",
    ),
];

fn write_imported_static_case(label: &str, main_source: &str) -> (TestDir, std::path::PathBuf) {
    let dir = TestDir::new(label).expect("test directory");
    std::fs::write(dir.join("StaticBase.bn"), STATIC_BASE_LIB).expect("write StaticBase.bn");
    std::fs::write(dir.join("StaticExtra.bn"), STATIC_EXTRA_LIB).expect("write StaticExtra.bn");
    let main = dir.join("main.bn");
    std::fs::write(&main, main_source).expect("write main.bn");
    (dir, main)
}

#[test]
fn imported_inherited_static_runs_identically_on_bni_and_bnc() {
    let (dir, main) = write_imported_static_case("imported-static-ok", STATIC_MAIN_OK);
    let interpreted = bni().arg("run").arg(&main).output().expect("run bni");
    assert!(
        interpreted.status.success(),
        "bni run failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&interpreted.stdout),
        String::from_utf8_lossy(&interpreted.stderr),
    );
    let interpreted_stdout = String::from_utf8_lossy(&interpreted.stdout).replace("\r\n", "\n");
    let expected = "\
10 10
15 15 15 15 15 15
21 25 26 28 31 36
30 40
27
7
";
    assert_eq!(interpreted_stdout, expected);

    let artifact = dir.join(format!("imported_static{}", std::env::consts::EXE_SUFFIX));
    let built = bnc()
        .arg(&main)
        .arg("-o")
        .arg(&artifact)
        .output()
        .expect("run bnc");
    assert!(
        built.status.success(),
        "bnc failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&built.stdout),
        String::from_utf8_lossy(&built.stderr),
    );
    let compiled = Command::new(&artifact).output().expect("run compiled");
    assert!(
        compiled.status.success(),
        "compiled binary failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&compiled.stdout),
        String::from_utf8_lossy(&compiled.stderr),
    );
    let compiled_stdout = String::from_utf8_lossy(&compiled.stdout).replace("\r\n", "\n");
    assert_eq!(compiled_stdout, expected, "bni and bnc output must match");
}

#[test]
fn imported_inherited_static_rejects_private_protected_and_wrong_access() {
    for (label, source, expected_code, expected_blamed) in STATIC_REJECT_CASES {
        let (dir, main) =
            write_imported_static_case(&format!("imported-static-reject-{label}"), source);

        let check = bni().arg("check").arg(&main).output().expect("bni check");
        assert!(
            !check.status.success(),
            "case {label}: bni check unexpectedly accepted invalid program"
        );
        let check_err = format!(
            "{}{}",
            String::from_utf8_lossy(&check.stdout),
            String::from_utf8_lossy(&check.stderr)
        )
        .replace("\r\n", "\n");
        assert!(
            check_err.contains(expected_code) && check_err.contains(expected_blamed),
            "case {label}: bni check expected {expected_code} blaming {expected_blamed}, got:\n{check_err}"
        );

        let artifact = dir.join(format!("reject_{label}{}", std::env::consts::EXE_SUFFIX));
        let compile = bnc()
            .arg(&main)
            .arg("-o")
            .arg(&artifact)
            .output()
            .expect("bnc");
        assert!(
            !compile.status.success(),
            "case {label}: bnc unexpectedly accepted invalid program"
        );
        let compile_err = format!(
            "{}{}",
            String::from_utf8_lossy(&compile.stdout),
            String::from_utf8_lossy(&compile.stderr)
        )
        .replace("\r\n", "\n");
        assert!(
            compile_err.contains(expected_code) && compile_err.contains(expected_blamed),
            "case {label}: bnc expected {expected_code} blaming {expected_blamed}, got:\n{compile_err}"
        );
        assert_eq!(
            compile_err, check_err,
            "case {label}: bnc and bni check diagnostics must match"
        );
    }
}

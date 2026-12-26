// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! `IS` tells apart types of the same name declared in two modules, whatever
//! alias an `IMPORT` gives the other module (0.7.md, "`IS` narrowing" and
//! "Modules"). `bnc` refuses some of these alternatives; the ones it compiles
//! answer as `bni` does.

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

use std::process::Command;

use support::{TestDir, bnc, bni, workspace_root};

/// Each type here has a type of the same name in every program below.
const LIB: &str = r#"EXPORT INTERFACE Named
    FUNCTION Name() AS STRING
END INTERFACE

EXPORT STRUCT Point
    x AS INTEGER = 0
END STRUCT

EXPORT CLASS Node IMPLEMENTS Named
    PUBLIC count AS INTEGER = 7
    PUBLIC FUNCTION CONSTRUCTOR()
    END FUNCTION
    PUBLIC FUNCTION Name() AS STRING
        RETURN "lib"
    END FUNCTION
END CLASS

CLASS Sub EXTENDS Node
    PUBLIC FUNCTION CONSTRUCTOR()
        SUPER()
    END FUNCTION
END CLASS

EXPORT FUNCTION MakeSub() AS Node
    RETURN NEW Sub()
END FUNCTION

EXPORT FUNCTION Inside(v AS Node OR Point OR Named) AS VOID
    PRINT "inside", v IS Node, v IS Point, v IS Named
END FUNCTION
"#;

const TYPES: &str = r#"IMPORT Lib AS Lib
IMPORT Lib AS Other

INTERFACE Named
    FUNCTION Name() AS STRING
END INTERFACE

STRUCT Point
    x AS INTEGER = 0
END STRUCT

CLASS Node IMPLEMENTS Named
    PUBLIC FUNCTION CONSTRUCTOR()
    END FUNCTION
    PUBLIC FUNCTION Name() AS STRING
        RETURN "main"
    END FUNCTION
END CLASS

FUNCTION Classes(what AS STRING, v AS Node OR Lib.Node) AS VOID
    PRINT what, v IS Node, v IS Lib.Node, v IS Other.Node
END FUNCTION

FUNCTION Structs(what AS STRING, v AS Point OR Lib.Point) AS VOID
    PRINT what, v IS Point, v IS Lib.Point, v IS Other.Point
END FUNCTION

FUNCTION Interfaces(what AS STRING, v AS Named OR Lib.Named) AS VOID
    PRINT what, v IS Named, v IS Lib.Named, v IS Other.Named
END FUNCTION

FUNCTION Start() AS VOID
    LET mine AS Point
    LET theirs AS Lib.Point
    PRINT mine.x + theirs.x
    Classes("own", NEW Node())
    Classes("lib", NEW Lib.Node())
    Classes("sub", Lib.MakeSub())
    Structs("own", mine)
    Structs("lib", theirs)
    Interfaces("own", NEW Node())
    Interfaces("lib", NEW Lib.Node())
    Lib.Inside(NEW Lib.Node())
    Lib.Inside(theirs)
END FUNCTION
"#;

const TYPES_TEXT: &str = "\
0
own TRUE FALSE FALSE
lib FALSE TRUE TRUE
sub FALSE TRUE TRUE
own TRUE FALSE FALSE
lib FALSE TRUE TRUE
own TRUE FALSE FALSE
lib FALSE TRUE TRUE
inside TRUE FALSE TRUE
inside FALSE TRUE FALSE
";

/// The subclass has the name of its base in the other module.
const SUBCLASS: &str = r#"IMPORT Lib AS Lib

CLASS Node EXTENDS Lib.Node
    PUBLIC FUNCTION CONSTRUCTOR()
        SUPER()
    END FUNCTION
END CLASS

FUNCTION Show(what AS STRING, v AS Node OR Lib.Node) AS VOID
    PRINT what, v IS Node, v IS Lib.Node
END FUNCTION

FUNCTION Start() AS VOID
    LET up AS Lib.Node = NEW Node()
    Show("own", NEW Node())
    Show("up", up)
    Show("lib", NEW Lib.Node())
END FUNCTION
"#;

const SUBCLASS_TEXT: &str = "own TRUE TRUE\nup TRUE TRUE\nlib FALSE TRUE\n";

/// `S.Counter` is a handle of a native library.
const HANDLE: &str = r#"IMPORT BNAbiShapes AS S

CLASS Counter
    PUBLIC FUNCTION CONSTRUCTOR()
    END FUNCTION
END CLASS

FUNCTION Show(what AS STRING, v AS Counter OR S.Counter) AS VOID
    PRINT what, v IS Counter, v IS S.Counter
END FUNCTION

FUNCTION Start() AS VOID
    Show("own", NEW Counter())
    Show("lib", NEW S.Counter(1))
END FUNCTION
"#;

const HANDLE_TEXT: &str = "own TRUE FALSE\nlib FALSE TRUE\n";

/// Fields of the types of the other module, read and stored.
const FIELDS: &str = r#"IMPORT Lib AS Lib

STRUCT Point
    x AS INTEGER = 5
END STRUCT

CLASS Node
    PUBLIC count AS STRING = "mine"
    PUBLIC FUNCTION CONSTRUCTOR()
    END FUNCTION
END CLASS

FUNCTION Start() AS VOID
    LET point AS Lib.Point
    LET mine AS Point
    point.x = point.x + 2
    LET node AS Lib.Node = NEW Lib.Node()
    LET own AS Node = NEW Node()
    node.count = node.count + 1
    PRINT point.x, mine.x, node.count, own.count
END FUNCTION
"#;

const FIELDS_TEXT: &str = "2 5 8 mine\n";

fn folder_with(source: &str) -> TestDir {
    let folder = TestDir::new("is-module-identity").expect("a folder");
    let library = folder.join("modules/bn");
    std::fs::create_dir_all(&library).expect("create the library folder");
    let fixtures = workspace_root().join("libraries/bn_distribution/fixtures");
    for (from, to) in [
        ("BNAbiShapes.bn", "BNAbiShapes.bn"),
        ("abi_shapes.binding", "BNAbiShapes.binding"),
    ] {
        std::fs::copy(fixtures.join(from), library.join(to)).expect("copy the shapes library");
    }
    std::fs::write(folder.join("Lib.bn"), LIB).expect("write the module");
    std::fs::write(folder.join("main.bn"), source).expect("write the program");
    folder
}

/// Whether `bnc` compiled `source`; what ran printed `expected`.
fn answers(source: &str, expected: &str) -> bool {
    let folder = folder_with(source);
    let run = bni()
        .current_dir(folder.path())
        .args(["run", "main.bn"])
        .output()
        .expect("run bni");
    let printed = String::from_utf8_lossy(&run.stdout).replace("\r\n", "\n");
    assert_eq!(printed, expected, "bni: {run:?}");
    assert!(run.status.success(), "bni: {run:?}");

    let artifact = folder.join(format!("main{}", std::env::consts::EXE_SUFFIX));
    let built = bnc()
        .current_dir(folder.path())
        .arg("main.bn")
        .arg("-o")
        .arg(&artifact)
        .output()
        .expect("run bnc");
    if built.status.success() {
        let run = Command::new(&artifact).output().expect("run the program");
        let printed = String::from_utf8_lossy(&run.stdout).replace("\r\n", "\n");
        assert_eq!(printed, expected, "bnc: {run:?}");
        true
    } else {
        let refusal = String::from_utf8_lossy(&built.stderr);
        assert!(refusal.contains("TARGET_UNSUPPORTED_OP"), "bnc: {refusal}");
        false
    }
}

#[test]
fn a_type_of_another_module_is_not_the_one_of_its_name_here() {
    let _ = answers(TYPES, TYPES_TEXT);
}

#[test]
fn a_subclass_with_the_name_of_its_base_is_both_and_the_base_is_not_the_subclass() {
    let _ = answers(SUBCLASS, SUBCLASS_TEXT);
}

#[test]
fn a_library_handle_is_not_the_class_of_its_name_in_the_program() {
    let _ = answers(HANDLE, HANDLE_TEXT);
}

#[test]
fn a_field_belongs_to_the_type_of_its_module() {
    assert!(answers(FIELDS, FIELDS_TEXT), "bnc compiles the program");
}

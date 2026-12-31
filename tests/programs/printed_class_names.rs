// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! `PRINT` of an object writes the short name of its class, or `***` for a
//! secret class, by the class it has when the program runs.

use crate::support;
use std::{env::consts::EXE_SUFFIX, fs, process::Command, time::Duration};

const TIME_LIMIT: Duration = Duration::from_secs(60);

const SHAPES: &str = r"EXPORT STRUCT Point
    x AS INTEGER = 1
END STRUCT

EXPORT CLASS Thing
    PUBLIC FUNCTION CONSTRUCTOR()
    END FUNCTION
END CLASS

EXPORT CLASS Part EXTENDS Thing
    PUBLIC FUNCTION CONSTRUCTOR()
    END FUNCTION
END CLASS

EXPORT CLASS PrivateKey EXTENDS Thing
    PUBLIC FUNCTION CONSTRUCTOR()
    END FUNCTION
END CLASS

EXPORT CLASS Address
    PUBLIC FUNCTION CONSTRUCTOR()
    END FUNCTION
END CLASS
";

const PROGRAM: &str = r"IMPORT Shapes AS Shapes

CLASS Base
    PUBLIC FUNCTION CONSTRUCTOR()
    END FUNCTION
END CLASS

CLASS SecretKey EXTENDS Base
    PUBLIC FUNCTION CONSTRUCTOR()
    END FUNCTION
END CLASS

CLASS NamedKey EXTENDS SecretKey
    PUBLIC FUNCTION CONSTRUCTOR()
    END FUNCTION
END CLASS

FUNCTION Start() AS VOID
    LET thing AS Shapes.Thing = NEW Shapes.Thing()
    PRINT thing
    LET part AS Shapes.Thing = NEW Shapes.Part()
    PRINT part
    LET maybe AS Shapes.Thing OR NULL = part
    PRINT maybe
    LET things AS Shapes.Thing[2] = [NEW Shapes.Part(), NEW Shapes.PrivateKey()]
    PRINT things
    LET key AS Shapes.Thing = NEW Shapes.PrivateKey()
    PRINT key
    LET base AS Base = NEW SecretKey()
    PRINT base
    LET secret AS SecretKey = NEW SecretKey()
    PRINT secret
    LET named AS SecretKey = NEW NamedKey()
    PRINT named
    LET maybeSecret AS SecretKey OR NULL = secret
    PRINT maybeSecret
    LET point AS Shapes.Point
    PRINT point
    LET points AS Shapes.Point[2]
    PRINT points
END FUNCTION
";

const OUTPUT: &str = "\
Thing
Part
Part
[Part, ***]
***
***
***
NamedKey
***
Point
[Point, Point]
";

#[test]
fn printed_class_names_are_the_same_in_every_mode() {
    assert_prints("printed-class-names", PROGRAM, OUTPUT);
}

fn assert_prints(label: &str, program: &str, expected: &str) {
    let directory = support::TestDir::new(label).expect("create directory");
    fs::write(directory.join("Shapes.bn"), SHAPES).expect("write the module");
    let source = directory.join("main.bn");
    fs::write(&source, program).expect("write the program");
    let artifact = directory.join(format!("main{EXE_SUFFIX}"));
    let prints = |mode: &str, command: &mut Command| {
        let output = support::run(command, None, TIME_LIMIT).expect("run");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{mode}: {stderr}");
        let stdout = String::from_utf8_lossy(&output.stdout).replace("\r\n", "\n");
        assert_eq!(stdout, expected, "{mode}");
    };
    prints("bni", support::bni().arg("run").arg(&source));
    for options in [&[][..], &["--dynamic-libraries"]] {
        let mut build = support::bnc();
        build.args(options).arg(&source).arg("-o").arg(&artifact);
        let output = support::run(&mut build, None, TIME_LIMIT).expect("bnc");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "bnc {options:?}: {stderr}");
        prints(&format!("bnc {options:?}"), &mut Command::new(&artifact));
    }
}

/// Values that native code holds as a pointer without a class header, and an
/// imported class with the name of a `HOST.Net` type, which has one.
const HEADERLESS: &str = r#"IMPORT HOST.Exec AS Exec
IMPORT Shapes AS Shapes

INTERFACE Named
    FUNCTION Name() AS STRING
END INTERFACE

CLASS Dog IMPLEMENTS Named
    PUBLIC FUNCTION CONSTRUCTOR()
    END FUNCTION
    PUBLIC FUNCTION Name() AS STRING
        RETURN "dog"
    END FUNCTION
END CLASS

FUNCTION Maybe(result AS Exec.Result) AS Exec.Result OR NULL
    RETURN result
END FUNCTION

FUNCTION Start() AS VOID
    LET zone AS TIMEZONE
    LET maybeZone AS TIMEZONE OR NULL = zone
    PRINT zone, maybeZone
    maybeZone = NULL
    PRINT maybeZone
    LET result AS Exec.Result OR Error = Exec.Run("{program}", ["--version"])
    PRINT result
    IF result IS Exec.Result THEN
        PRINT result, Maybe(result)
    END IF
    LET animal AS Named = NEW Dog()
    LET maybeAnimal AS Named OR NULL = animal
    PRINT animal, maybeAnimal
    LET address AS Shapes.Address = NEW Shapes.Address()
    LET maybeAddress AS Shapes.Address OR NULL = address
    PRINT address, maybeAddress
END FUNCTION
"#;

const HEADERLESS_OUTPUT: &str = "\
UTC UTC
NULL
HOST.Exec.Result
HOST.Exec.Result HOST.Exec.Result
Dog Dog
Address Address
";

#[test]
fn printed_values_without_a_class_header_are_not_read_as_objects() {
    let program = support::executable_path("bni");
    let program = program.to_string_lossy().replace('\\', "\\\\");
    assert_prints(
        "printed-headerless",
        &HEADERLESS.replace("{program}", &program),
        HEADERLESS_OUTPUT,
    );
}

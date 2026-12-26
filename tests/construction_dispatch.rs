// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! While a constructor or destructor of class `C` runs on an object, a method
//! call on that object uses the implementation in `C`, not an override of a
//! subclass, whatever the call goes through (0.7.md, "Construction and
//! destruction"). `bni` and `bnc` print the same.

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

/// Three classes; each constructor and destructor calls `Area` on the object
/// through `SELF`, a parameter of the base type and an `INTERFACE`.
const THREE_LEVELS: &str = r#"INTERFACE Shaped
    FUNCTION Area() AS INTEGER
END INTERFACE

FUNCTION ByBase(b AS Base) AS INTEGER
    RETURN b.Area()
END FUNCTION

FUNCTION ByInterface(s AS Shaped) AS INTEGER
    RETURN s.Area()
END FUNCTION

CLASS Base IMPLEMENTS Shaped
    PUBLIC FUNCTION CONSTRUCTOR()
        PRINT "base", SELF.Area(), ByBase(SELF), ByInterface(SELF)
    END FUNCTION
    PUBLIC FUNCTION DESTRUCTOR()
        PRINT "~base", SELF.Area(), ByBase(SELF), ByInterface(SELF)
    END FUNCTION
    PUBLIC FUNCTION Area() AS INTEGER
        RETURN 1
    END FUNCTION
END CLASS

CLASS Middle EXTENDS Base
    PUBLIC width AS INTEGER = 2
    PUBLIC FUNCTION CONSTRUCTOR()
        SUPER()
        PRINT "middle", SELF.Area(), ByBase(SELF), ByInterface(SELF)
    END FUNCTION
    PUBLIC FUNCTION DESTRUCTOR()
        PRINT "~middle", SELF.Area(), ByBase(SELF), ByInterface(SELF)
    END FUNCTION
    PUBLIC OVERRIDE FUNCTION Area() AS INTEGER
        RETURN SELF.width
    END FUNCTION
END CLASS

CLASS Leaf EXTENDS Middle
    PUBLIC height AS INTEGER = 3
    PUBLIC FUNCTION CONSTRUCTOR()
        SUPER()
        PRINT "leaf", SELF.Area(), ByBase(SELF), ByInterface(SELF)
    END FUNCTION
    PUBLIC FUNCTION DESTRUCTOR()
        PRINT "~leaf", SELF.Area(), ByBase(SELF), ByInterface(SELF)
    END FUNCTION
    PUBLIC OVERRIDE FUNCTION Area() AS INTEGER
        RETURN SELF.height
    END FUNCTION
END CLASS

FUNCTION Start() AS VOID
    LET leaf AS Base = NEW Leaf()
    PRINT "after", leaf.Area(), ByBase(leaf), ByInterface(leaf)
END FUNCTION
"#;

const THREE_LEVELS_TEXT: &str = "\
base 1 1 1
middle 2 2 2
leaf 3 3 3
after 3 3 3
~leaf 3 3 3
~middle 2 2 2
~base 1 1 1
";

/// The override reads a field of a class type, which the base constructor
/// runs too early to find; a middle class declares neither a constructor nor
/// the method, and an object built by another constructor keeps its class.
const OBJECT_FIELD: &str = r#"CLASS Name
    PUBLIC text AS STRING = "named"
    PUBLIC FUNCTION CONSTRUCTOR()
    END FUNCTION
END CLASS

CLASS Base
    PUBLIC STATIC depth AS INTEGER = 1
    PUBLIC FUNCTION CONSTRUCTOR()
        IF Base.depth > 0 THEN
            Base.depth = Base.depth - 1
            LET inner AS Base = NEW Leaf()
            PRINT "inner", inner.Text()
        END IF
        PRINT "base", SELF.Text()
    END FUNCTION
    PUBLIC FUNCTION Text() AS STRING
        RETURN "base text"
    END FUNCTION
END CLASS

CLASS Middle EXTENDS Base
    PUBLIC extra AS INTEGER = 1
END CLASS

CLASS Leaf EXTENDS Middle
    PUBLIC name AS Name = NEW Name()
    PUBLIC FUNCTION CONSTRUCTOR()
        SUPER()
        PRINT "leaf", SELF.Text()
    END FUNCTION
    PUBLIC OVERRIDE FUNCTION Text() AS STRING
        RETURN SELF.name.text
    END FUNCTION
END CLASS

FUNCTION Start() AS VOID
    LET leaf AS Base = NEW Leaf()
    PRINT "after", leaf.Text()
END FUNCTION
"#;

const OBJECT_FIELD_TEXT: &str = "\
base base text
leaf named
inner named
base base text
leaf named
after named
";

fn prints(source: &str, expected: &str) {
    let folder = TestDir::new("construction-dispatch").expect("a folder");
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
    let ran: [(&str, Output); 2] = [
        (
            "bni",
            bni().arg("run").arg(&program).output().expect("run bni"),
        ),
        (
            "bnc",
            Command::new(&artifact).output().expect("run the program"),
        ),
    ];
    for (backend, output) in ran {
        assert_eq!(
            String::from_utf8_lossy(&output.stdout).replace("\r\n", "\n"),
            expected,
            "{backend}: {output:?}"
        );
        assert!(output.status.success(), "{backend}: {output:?}");
        assert!(output.stderr.is_empty(), "{backend}: {output:?}");
    }
}

#[test]
fn a_method_called_while_a_class_is_built_or_destroyed_is_the_one_of_that_class() {
    prints(THREE_LEVELS, THREE_LEVELS_TEXT);
}

#[test]
fn an_override_that_reads_an_object_field_waits_for_its_constructor() {
    prints(OBJECT_FIELD, OBJECT_FIELD_TEXT);
}

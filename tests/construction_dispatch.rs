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

const DESTRUCTOR_EARLY_RETURN: &str = r#"CLASS Guard
    PUBLIC label AS STRING
    PUBLIC FUNCTION CONSTRUCTOR(l AS STRING)
        SELF.label = l
    END FUNCTION
    PUBLIC FUNCTION DESTRUCTOR()
        PRINT "guard:" + SELF.label
    END FUNCTION
END CLASS

CLASS Base
    PUBLIC tag AS STRING
    PUBLIC FUNCTION CONSTRUCTOR(t AS STRING)
        SELF.tag = t
    END FUNCTION
    PUBLIC FUNCTION Kind() AS STRING
        RETURN "Base"
    END FUNCTION
    PUBLIC FUNCTION DESTRUCTOR()
        PRINT "~Base:" + SELF.tag + ":" + SELF.Kind()
    END FUNCTION
END CLASS

CLASS Middle EXTENDS Base
    PUBLIC loopEarly AS BOOLEAN
    PUBLIC FUNCTION CONSTRUCTOR(t AS STRING, le AS BOOLEAN)
        SUPER(t)
        SELF.loopEarly = le
    END FUNCTION
    PUBLIC OVERRIDE FUNCTION Kind() AS STRING
        RETURN "Middle"
    END FUNCTION
    PUBLIC FUNCTION DESTRUCTOR()
        LET gm AS Guard = NEW Guard("mid-" + SELF.tag)
        PRINT "~Middle:" + SELF.tag + ":" + SELF.Kind() + ":" + gm.label
        FOR i = 1 TO 3
            LET gl AS Guard = NEW Guard("loop-" + SELF.tag)
            IF SELF.loopEarly AND gl.label <> "" THEN
                RETURN
            END IF
        END FOR
        PRINT "~Middle-tail:" + SELF.tag
    END FUNCTION
END CLASS

CLASS Leaf EXTENDS Middle
    PUBLIC early AS BOOLEAN
    PUBLIC FUNCTION CONSTRUCTOR(t AS STRING, e AS BOOLEAN, le AS BOOLEAN)
        SUPER(t, le)
        SELF.early = e
    END FUNCTION
    PUBLIC OVERRIDE FUNCTION Kind() AS STRING
        RETURN "Leaf"
    END FUNCTION
    PUBLIC FUNCTION DESTRUCTOR()
        LET g AS Guard = NEW Guard("leaf-" + SELF.tag)
        PRINT "~Leaf:" + SELF.tag + ":" + SELF.Kind() + ":" + g.label
        IF SELF.early THEN
            RETURN
        END IF
        PRINT "~Leaf-tail:" + SELF.tag
    END FUNCTION
END CLASS

CLASS AlwaysReturn EXTENDS Base
    PUBLIC FUNCTION CONSTRUCTOR(t AS STRING)
        SUPER(t)
    END FUNCTION
    PUBLIC FUNCTION DESTRUCTOR()
        PRINT "~Always:" + SELF.tag
        RETURN
    END FUNCTION
END CLASS

FUNCTION RunOne(t AS STRING, e AS BOOLEAN, le AS BOOLEAN) AS VOID
    LET x AS Base = NEW Leaf(t, e, le)
    PRINT "live:" + x.Kind()
END FUNCTION

FUNCTION RunAlways(t AS STRING) AS VOID
    LET a AS Base = NEW AlwaysReturn(t)
    PRINT "live-always:" + a.tag
END FUNCTION

FUNCTION Start() AS VOID
    RunOne("a", TRUE, TRUE)
    RunOne("b", FALSE, TRUE)
    RunAlways("c")
END FUNCTION
"#;

const DESTRUCTOR_EARLY_RETURN_TEXT: &str = "\
live:Leaf
~Leaf:a:Leaf:leaf-a
guard:leaf-a
~Middle:a:Middle:mid-a
guard:loop-a
guard:mid-a
~Base:a:Base
live:Leaf
~Leaf:b:Leaf:leaf-b
~Leaf-tail:b
guard:leaf-b
~Middle:b:Middle:mid-b
guard:loop-b
guard:mid-b
~Base:b:Base
live-always:c
~Always:c
~Base:c:Base
";

const DESTRUCTOR_BASE_LIB: &str = r#"EXPORT CLASS RemoteBase
    PUBLIC tag AS STRING
    PUBLIC FUNCTION CONSTRUCTOR(t AS STRING)
        SELF.tag = t
    END FUNCTION
    PUBLIC FUNCTION DESTRUCTOR()
        PRINT "~RemoteBase:" + SELF.tag
    END FUNCTION
END CLASS
"#;

const DESTRUCTOR_REMOTE_MAIN: &str = r#"IMPORT DtorBase AS Lib

CLASS LocalChild EXTENDS Lib.RemoteBase
    PUBLIC FUNCTION CONSTRUCTOR(t AS STRING)
        SUPER(t)
    END FUNCTION
    PUBLIC FUNCTION DESTRUCTOR()
        PRINT "~LocalChild:" + SELF.tag
        IF TRUE THEN
            RETURN
        END IF
        PRINT "unreachable"
    END FUNCTION
END CLASS

FUNCTION Start() AS VOID
    LET c AS Lib.RemoteBase = NEW LocalChild("r1")
    PRINT "ok:" + c.tag
END FUNCTION
"#;

#[test]
fn destructor_early_return_runs_base_chain_on_both_backends() {
    prints(DESTRUCTOR_EARLY_RETURN, DESTRUCTOR_EARLY_RETURN_TEXT);

    let folder = TestDir::new("destructor-early-return-module").expect("a folder");
    std::fs::write(folder.join("DtorBase.bn"), DESTRUCTOR_BASE_LIB).expect("write DtorBase.bn");
    let main = folder.join("main.bn");
    std::fs::write(&main, DESTRUCTOR_REMOTE_MAIN).expect("write main.bn");
    let artifact = folder.join(format!("program{}", std::env::consts::EXE_SUFFIX));
    let built = bnc()
        .arg(&main)
        .arg("-o")
        .arg(&artifact)
        .output()
        .expect("run bnc");
    assert!(built.status.success(), "bnc: {built:?}");
    let expected = "ok:r1\n~LocalChild:r1\n~RemoteBase:r1\n";
    for (backend, output) in [
        (
            "bni",
            bni().arg("run").arg(&main).output().expect("run bni"),
        ),
        (
            "bnc",
            Command::new(&artifact).output().expect("run compiled"),
        ),
    ] {
        assert!(output.status.success(), "{backend}: {output:?}");
        assert_eq!(
            String::from_utf8_lossy(&output.stdout).replace("\r\n", "\n"),
            expected,
            "{backend}: {output:?}"
        );
    }
}

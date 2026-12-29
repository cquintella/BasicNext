// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Cross-module class hierarchy assignability: an exported subclass is
//! assignable to its exported base class and inherited interfaces across
//! modules on both `bni` and `bnc`, including multi-level hierarchies,
//! non-exported intermediate bases, local subclasses of imported subclasses,
//! and rejection of unrelated classes and downcasts (0.7.md, Class inheritance).

use std::fs;
use std::process::Command;
use std::time::Duration;

use super::support::{TestDir, bnc, bni, run};

const BASE_LIB: &str = r#"
EXPORT INTERFACE Named
    FUNCTION Label() AS STRING
END INTERFACE

EXPORT CLASS Node IMPLEMENTS Named
    PUBLIC tag AS STRING

    PUBLIC FUNCTION CONSTRUCTOR(t AS STRING)
        SELF.tag = t
    END FUNCTION

    PUBLIC FUNCTION Label() AS STRING
        RETURN "node:" + SELF.tag
    END FUNCTION

    PUBLIC FUNCTION Speak() AS STRING
        RETURN "Node(" + SELF.tag + ")"
    END FUNCTION

    PUBLIC FUNCTION DESTRUCTOR()
        PRINT "dtor:Node:" + SELF.tag
    END FUNCTION
END CLASS

CLASS HiddenMid EXTENDS Node
    PUBLIC FUNCTION CONSTRUCTOR(t AS STRING)
        SUPER(t)
    END FUNCTION

    PUBLIC OVERRIDE FUNCTION Speak() AS STRING
        RETURN "HiddenMid(" + SELF.tag + ")"
    END FUNCTION
END CLASS

EXPORT CLASS Sub EXTENDS Node
    PUBLIC FUNCTION CONSTRUCTOR(t AS STRING)
        SUPER(t)
    END FUNCTION

    PUBLIC OVERRIDE FUNCTION Label() AS STRING
        RETURN "sub:" + SELF.tag
    END FUNCTION

    PUBLIC OVERRIDE FUNCTION Speak() AS STRING
        RETURN "Sub(" + SELF.tag + ")"
    END FUNCTION

    PUBLIC FUNCTION DESTRUCTOR()
        PRINT "dtor:Sub:" + SELF.tag
    END FUNCTION
END CLASS

EXPORT CLASS Deep EXTENDS Sub
    PUBLIC FUNCTION CONSTRUCTOR(t AS STRING)
        SUPER(t)
    END FUNCTION

    PUBLIC OVERRIDE FUNCTION Speak() AS STRING
        RETURN "Deep(" + SELF.tag + ")"
    END FUNCTION
END CLASS

EXPORT CLASS Leaf EXTENDS HiddenMid
    PUBLIC FUNCTION CONSTRUCTOR(t AS STRING)
        SUPER(t)
    END FUNCTION

    PUBLIC OVERRIDE FUNCTION Speak() AS STRING
        RETURN "Leaf(" + SELF.tag + ")"
    END FUNCTION
END CLASS

EXPORT CLASS QuietMid EXTENDS Node
    PUBLIC FUNCTION CONSTRUCTOR(t AS STRING)
        SUPER(t)
    END FUNCTION
END CLASS

EXPORT CLASS QuietSub EXTENDS Node
    PUBLIC FUNCTION CONSTRUCTOR(t AS STRING)
        SUPER(t)
    END FUNCTION
END CLASS

EXPORT CLASS QuietDeep EXTENDS QuietSub
    PUBLIC FUNCTION CONSTRUCTOR(t AS STRING)
        SUPER(t)
    END FUNCTION

    PUBLIC OVERRIDE FUNCTION Speak() AS STRING
        RETURN "QuietDeep(" + SELF.tag + ")"
    END FUNCTION
END CLASS

EXPORT CLASS Unrelated
    PUBLIC FUNCTION CONSTRUCTOR()
    END FUNCTION
END CLASS
"#;

const EXTRA_LIB: &str = r#"
IMPORT BaseLib AS B

EXPORT CLASS RemoteSub EXTENDS B.Sub
    PUBLIC FUNCTION CONSTRUCTOR(t AS STRING)
        SUPER(t)
    END FUNCTION

    PUBLIC OVERRIDE FUNCTION Speak() AS STRING
        RETURN "RemoteSub(" + SELF.tag + ")"
    END FUNCTION

    PUBLIC FUNCTION DescribeWithSuper() AS STRING
        RETURN SUPER.Speak() + "+" + SELF.Label()
    END FUNCTION
END CLASS

EXPORT CLASS TransitiveRemoteSub EXTENDS B.QuietMid
    PUBLIC FUNCTION CONSTRUCTOR(t AS STRING)
        SUPER(t)
    END FUNCTION

    PUBLIC OVERRIDE FUNCTION Speak() AS STRING
        RETURN "Transitive(" + SUPER.Speak() + "+" + SELF.Label() + ")"
    END FUNCTION
END CLASS
"#;

fn write_module_case(label: &str, main_source: &str) -> (TestDir, std::path::PathBuf) {
    let dir = TestDir::new(label).expect("test directory");
    fs::write(dir.join("BaseLib.bn"), BASE_LIB).expect("write BaseLib.bn");
    fs::write(dir.join("ExtraLib.bn"), EXTRA_LIB).expect("write ExtraLib.bn");
    let main = dir.join("main.bn");
    fs::write(&main, main_source).expect("write main.bn");
    (dir, main)
}

const MAIN_ASSIGN_SOURCE: &str = r#"
IMPORT BaseLib AS Lib
IMPORT BaseLib.Node AS NodeAlias
IMPORT BaseLib.Sub AS SubAlias
IMPORT ExtraLib AS Extra

CLASS LocalChild EXTENDS Extra.RemoteSub
    PUBLIC FUNCTION CONSTRUCTOR(t AS STRING)
        SUPER(t)
    END FUNCTION

    PUBLIC OVERRIDE FUNCTION Speak() AS STRING
        RETURN "LocalChild(" + SUPER.Speak() + ")"
    END FUNCTION
END CLASS

FUNCTION Describe(n AS Lib.Node) AS STRING
    RETURN n.Speak() + "|" + n.Label()
END FUNCTION

FUNCTION LabelOf(n AS Lib.Named) AS STRING
    RETURN n.Label()
END FUNCTION

FUNCTION MakeSub(t AS STRING) AS Lib.Node
    RETURN NEW Lib.Sub(t)
END FUNCTION

FUNCTION MakeRemote(t AS STRING) AS Lib.Node
    RETURN NEW Extra.RemoteSub(t)
END FUNCTION

FUNCTION RunAssign() AS VOID
    LET up AS Lib.Node = NEW Lib.Sub("s1")
    PRINT up.Speak(), up.Label(), up.tag
    up = NEW Lib.Deep("s2")
    PRINT up.Speak(), up.Label(), up.tag
END FUNCTION

STRUCT Holder
    item AS Lib.Node = NEW Lib.Sub("st0")
END STRUCT

CLASS Box
    PUBLIC item AS Lib.Node

    PUBLIC FUNCTION CONSTRUCTOR(n AS Lib.Node)
        SELF.item = n
    END FUNCTION
END CLASS

FUNCTION Start() AS VOID
    RunAssign()

    LET deepAsBase AS Lib.Node = NEW Lib.Deep("d1")
    LET deepAsSub AS Lib.Sub = NEW Lib.Deep("d2")
    LET leafAsBase AS Lib.Node = NEW Lib.Leaf("l1")
    LET remoteAsBase AS Lib.Node = NEW Extra.RemoteSub("r1")
    LET remoteAsSub AS Lib.Sub = NEW Extra.RemoteSub("r2")
    LET localAsBase AS Lib.Node = NEW LocalChild("lc1")
    LET aliasUp AS NodeAlias = NEW SubAlias("a1")

    PRINT deepAsBase.Speak()
    PRINT deepAsSub.Speak()
    PRINT leafAsBase.Speak()
    PRINT remoteAsBase.Speak()
    PRINT remoteAsSub.Speak()
    PRINT localAsBase.Speak()
    PRINT aliasUp.Speak()

    PRINT Describe(NEW Lib.Sub("p1"))
    PRINT Describe(NEW Lib.Deep("p2"))
    PRINT Describe(NEW Extra.RemoteSub("p3"))
    PRINT Describe(NEW LocalChild("p4"))

    PRINT MakeSub("m1").Speak()
    PRINT MakeRemote("m2").Speak()

    LET named1 AS Lib.Named = NEW Lib.Sub("n1")
    LET named2 AS Lib.Named = NEW Extra.RemoteSub("n2")
    LET named3 AS Lib.Named = NEW LocalChild("n3")
    PRINT LabelOf(named1), LabelOf(named2), LabelOf(named3)

    LET nodes AS Lib.Node[3] = [NEW Lib.Node("v0"), NEW Lib.Sub("v1"), NEW Extra.RemoteSub("v2")]
    PRINT nodes[0].Speak(), nodes[1].Speak(), nodes[2].Speak()

    LET maybe AS Lib.Node OR NULL = NEW Lib.Sub("opt")
    IF maybe IS Lib.Node THEN
        PRINT maybe.Speak()
    END IF

    LET h AS Holder
    h.item = NEW Lib.Sub("st1")
    LET bx AS Box = NEW Box(NEW Extra.RemoteSub("bx1"))
    PRINT h.item.Speak(), bx.item.Speak()

    LET qs AS Lib.QuietSub = NEW Lib.QuietSub("q1")
    LET qpoly AS Lib.QuietSub = NEW Lib.QuietDeep("qd1")
    LET rs AS Extra.RemoteSub = NEW Extra.RemoteSub("rs1")
    LET tr AS Extra.TransitiveRemoteSub = NEW Extra.TransitiveRemoteSub("tr1")
    PRINT qs.Speak(), qs.Label(), qpoly.Speak()
    PRINT rs.DescribeWithSuper()
    PRINT tr.Speak()
END FUNCTION
"#;

const REJECT_CASES: &[(&str, &str, &str, &str)] = &[
    (
        "unrelated-local",
        r"
IMPORT BaseLib AS Lib
FUNCTION Start() AS VOID
    LET x AS Lib.Node = NEW Lib.Unrelated()
    PRINT x.tag
END FUNCTION
",
        "TYPE_MISMATCH",
        "Unrelated",
    ),
    (
        "unrelated-arg",
        r"
IMPORT BaseLib AS Lib
FUNCTION Take(n AS Lib.Node) AS VOID
    PRINT n.tag
END FUNCTION
FUNCTION Start() AS VOID
    Take(NEW Lib.Unrelated())
END FUNCTION
",
        "TYPE_MISMATCH",
        "Unrelated",
    ),
    (
        "unrelated-return",
        r"
IMPORT BaseLib AS Lib
FUNCTION Give() AS Lib.Node
    RETURN NEW Lib.Unrelated()
END FUNCTION
FUNCTION Start() AS VOID
    PRINT Give().tag
END FUNCTION
",
        "TYPE_MISMATCH",
        "Unrelated",
    ),
    (
        "downcast-rejected",
        r#"
IMPORT BaseLib AS Lib
FUNCTION Start() AS VOID
    LET b AS Lib.Node = NEW Lib.Sub("x")
    LET s AS Lib.Sub = b
    PRINT s.Speak()
END FUNCTION
"#,
        "TYPE_MISMATCH",
        "Sub",
    ),
    (
        "unrelated-interface",
        r"
IMPORT BaseLib AS Lib
FUNCTION Start() AS VOID
    LET n AS Lib.Named = NEW Lib.Unrelated()
    PRINT n.Label()
END FUNCTION
",
        "TYPE_MISMATCH",
        "Named",
    ),
    (
        "non-exported-intermediate",
        r#"
IMPORT BaseLib AS Lib
FUNCTION Start() AS VOID
    LET m AS Lib.HiddenMid = NEW Lib.Leaf("x")
    PRINT m.Speak()
END FUNCTION
"#,
        "UNKNOWN_TYPE",
        "HiddenMid",
    ),
];

#[test]
fn imported_subclass_assignability_runs_identically_on_bni_and_bnc() {
    let (dir, main) = write_module_case("imported-sub-assign-ok", MAIN_ASSIGN_SOURCE);
    let limit = Duration::from_secs(60);

    let interpreted = run(bni().arg("run").arg(&main), None, limit).expect("run bni");
    assert!(
        interpreted.status.success(),
        "bni run failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&interpreted.stdout),
        String::from_utf8_lossy(&interpreted.stderr),
    );
    let interpreted_stdout = String::from_utf8_lossy(&interpreted.stdout).replace("\r\n", "\n");
    assert!(
        interpreted_stdout
            .contains("Sub(s1) sub:s1 s1\nDeep(s2) sub:s2 s2\ndtor:Sub:s1\ndtor:Node:s1\n")
            || interpreted_stdout
                .contains("Sub(s1) sub:s1 s1\ndtor:Sub:s1\ndtor:Node:s1\nDeep(s2) sub:s2 s2\n"),
        "expected Sub(s1)/Deep(s2) output and destructor chain, got:\n{interpreted_stdout}"
    );
    assert!(
        interpreted_stdout.contains("Deep(d1)\nDeep(d2)\nLeaf(l1)\nRemoteSub(r1)\nRemoteSub(r2)\nLocalChild(RemoteSub(lc1))\nSub(a1)\n"),
        "unexpected hierarchy outputs:\n{interpreted_stdout}"
    );
    assert!(
        interpreted_stdout.contains("Sub(p1)|sub:p1\n")
            && interpreted_stdout.contains("Deep(p2)|sub:p2\n")
            && interpreted_stdout.contains("RemoteSub(p3)|sub:p3\n")
            && interpreted_stdout.contains("LocalChild(RemoteSub(p4))|sub:p4\n"),
        "unexpected Describe outputs:\n{interpreted_stdout}"
    );
    assert!(
        interpreted_stdout.contains("Sub(m1)\n")
            && interpreted_stdout.contains("RemoteSub(m2)\n")
            && interpreted_stdout.contains("sub:n1 sub:n2 sub:n3\n")
            && interpreted_stdout.contains("Node(v0) Sub(v1) RemoteSub(v2)\n")
            && interpreted_stdout.contains("Sub(opt)\n")
            && interpreted_stdout.contains("Sub(st1) RemoteSub(bx1)\n")
            && interpreted_stdout.contains("Node(q1) node:q1 QuietDeep(qd1)\n")
            && interpreted_stdout.contains("Sub(rs1)+sub:rs1\n")
            && interpreted_stdout.contains("Transitive(Node(tr1)+node:tr1)\n"),
        "unexpected return/interface/vector/alternative/field outputs:\n{interpreted_stdout}"
    );

    let binary = dir.join("imported_sub_assign_bin");
    let compile = run(
        bnc().arg(&main).arg("-o").arg(&binary),
        None,
        Duration::from_secs(120),
    )
    .expect("run bnc");
    assert!(
        compile.status.success(),
        "bnc failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&compile.stdout),
        String::from_utf8_lossy(&compile.stderr),
    );
    let compiled = run(&mut Command::new(&binary), None, limit).expect("run compiled binary");
    assert!(
        compiled.status.success(),
        "compiled binary failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&compiled.stdout),
        String::from_utf8_lossy(&compiled.stderr),
    );
    let compiled_stdout = String::from_utf8_lossy(&compiled.stdout).replace("\r\n", "\n");
    assert_eq!(
        compiled_stdout, interpreted_stdout,
        "bni and bnc output must match"
    );
}

#[test]
fn imported_subclass_assignability_rejects_unrelated_and_downcast() {
    let limit = Duration::from_secs(60);
    for (label, source, expected_code, expected_blamed) in REJECT_CASES {
        let (dir, main) = write_module_case(&format!("imported-sub-reject-{label}"), source);

        let check = run(bni().arg("check").arg(&main), None, limit).expect("bni check");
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

        let binary = dir.join("should_not_build");
        let compile = run(bnc().arg(&main).arg("-o").arg(&binary), None, limit).expect("bnc");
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

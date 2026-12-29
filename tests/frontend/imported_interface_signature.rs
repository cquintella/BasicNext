// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Local `INTERFACE` declarations whose method parameters or return types name
//! imported types must resolve those types identically to implementing classes
//! across `bni` and `bnc` (0.7.md, interfaces).

use std::fs;
use std::process::Command;
use std::time::Duration;

use super::support::{TestDir, bnc, bni, run};

const LIB_MODULE: &str = r"
EXPORT INTERFACE Named
    FUNCTION Label() AS STRING
END INTERFACE

EXPORT STRUCT Pair
    First AS INTEGER
    Second AS INTEGER
END STRUCT

EXPORT CLASS Item
    PRIVATE value AS INTEGER = 0

    PUBLIC FUNCTION CONSTRUCTOR(v AS INTEGER)
        SELF.value = v
    END FUNCTION

    PUBLIC FUNCTION Get() AS INTEGER
        RETURN SELF.value
    END FUNCTION
END CLASS

EXPORT CLASS Other
    PUBLIC FUNCTION CONSTRUCTOR()
    END FUNCTION
END CLASS
";

fn write_module_case(label: &str, main_source: &str) -> (TestDir, std::path::PathBuf) {
    let dir = TestDir::new(label).expect("test directory");
    fs::write(dir.join("Lib.bn"), LIB_MODULE).expect("write Lib.bn");
    let main = dir.join("main.bn");
    fs::write(&main, main_source).expect("write main.bn");
    (dir, main)
}

#[test]
fn imported_interface_signature_runs_identically_on_bni_and_bnc() {
    let main_source = r"
IMPORT Lib AS L
IMPORT Lib.Item AS ItemAlias
IMPORT HOST.FileSystem AS FS

INTERFACE Store
    FUNCTION Read(item AS L.Item) AS INTEGER
    FUNCTION Make(n AS INTEGER) AS L.Item
    FUNCTION Maybe(flag AS BOOLEAN) AS L.Item OR NULL
    FUNCTION Swap(p AS L.Pair) AS L.Pair
    FUNCTION Wrap(item AS ItemAlias) AS L.Item
    FUNCTION HasFile(f AS FS.File OR NULL) AS BOOLEAN
END INTERFACE

CLASS MemStore IMPLEMENTS Store
    PUBLIC FUNCTION CONSTRUCTOR()
    END FUNCTION

    PUBLIC FUNCTION Read(item AS L.Item) AS INTEGER
        RETURN item.Get()
    END FUNCTION

    PUBLIC FUNCTION Make(n AS INTEGER) AS L.Item
        RETURN NEW L.Item(n)
    END FUNCTION

    PUBLIC FUNCTION Maybe(flag AS BOOLEAN) AS L.Item OR NULL
        IF flag THEN
            RETURN NEW L.Item(99)
        END IF
        RETURN NULL
    END FUNCTION

    PUBLIC FUNCTION Swap(p AS L.Pair) AS L.Pair
        LET out AS L.Pair = [p.Second, p.First]
        RETURN out
    END FUNCTION

    PUBLIC FUNCTION Wrap(item AS L.Item) AS ItemAlias
        RETURN NEW L.Item(item.Get() + 1)
    END FUNCTION

    PUBLIC FUNCTION HasFile(f AS FS.File OR NULL) AS BOOLEAN
        RETURN f IS FS.File
    END FUNCTION
END CLASS

FUNCTION Start() AS VOID
    LET s AS Store = NEW MemStore()
    LET a AS L.Item = s.Make(41)
    LET b AS L.Item = s.Wrap(a)
    PRINT s.Read(a), s.Read(b)

    LET m1 AS L.Item OR NULL = s.Maybe(TRUE)
    IF m1 IS L.Item THEN
        PRINT m1.Get()
    END IF
    LET m2 AS L.Item OR NULL = s.Maybe(FALSE)
    PRINT m2 IS NULL

    LET p AS L.Pair = [10, 20]
    LET q AS L.Pair = s.Swap(p)
    PRINT q.First, q.Second
    PRINT s.HasFile(NULL)
END FUNCTION
";
    let (dir, main) = write_module_case("imported-iface-sig-ok", main_source);
    let expected = "41 42\n99\nTRUE\n20 10\nFALSE\n";
    let limit = Duration::from_secs(60);

    let bni_out = run(bni().arg("run").arg(&main), None, limit).expect("run bni");
    assert!(
        bni_out.status.success(),
        "bni failed:\n{}",
        String::from_utf8_lossy(&bni_out.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&bni_out.stdout).replace("\r\n", "\n"),
        expected,
        "bni stdout"
    );

    let exe = dir.join(format!("prog{}", std::env::consts::EXE_SUFFIX));
    let built = run(bnc().arg(&main).arg("-o").arg(&exe), None, limit).expect("run bnc");
    assert!(
        built.status.success(),
        "bnc failed:\n{}",
        String::from_utf8_lossy(&built.stderr)
    );
    let compiled_out = run(&mut Command::new(&exe), None, limit).expect("run compiled");
    assert!(
        compiled_out.status.success(),
        "compiled failed:\n{}",
        String::from_utf8_lossy(&compiled_out.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&compiled_out.stdout).replace("\r\n", "\n"),
        expected,
        "bnc stdout"
    );
}

#[test]
fn imported_interface_signature_rejects_mismatched_imported_types() {
    let limit = Duration::from_secs(60);
    for (case, iface_sig, class_method, expected_method) in [
        (
            "param-mismatch",
            "FUNCTION Take(item AS L.Item) AS INTEGER",
            "PUBLIC FUNCTION Take(item AS L.Other) AS INTEGER\n        RETURN 0\n    END FUNCTION",
            "Take",
        ),
        (
            "return-mismatch",
            "FUNCTION Give() AS L.Item",
            "PUBLIC FUNCTION Give() AS L.Other\n        RETURN NEW L.Other()\n    END FUNCTION",
            "Give",
        ),
        (
            "alternative-mismatch",
            "FUNCTION Maybe() AS L.Item OR NULL",
            "PUBLIC FUNCTION Maybe() AS L.Item\n        RETURN NEW L.Item(1)\n    END FUNCTION",
            "Maybe",
        ),
        (
            "private-method",
            "FUNCTION Take(item AS L.Item) AS INTEGER",
            "PRIVATE FUNCTION Take(item AS L.Item) AS INTEGER\n        RETURN item.Get()\n    END FUNCTION",
            "Take",
        ),
        (
            "protected-method",
            "FUNCTION Take(item AS L.Item) AS INTEGER",
            "PROTECTED FUNCTION Take(item AS L.Item) AS INTEGER\n        RETURN item.Get()\n    END FUNCTION",
            "Take",
        ),
        (
            "static-method",
            "FUNCTION Take(item AS L.Item) AS INTEGER",
            "PUBLIC STATIC FUNCTION Take(item AS L.Item) AS INTEGER\n        RETURN item.Get()\n    END FUNCTION",
            "Take",
        ),
    ] {
        let source = format!(
            "IMPORT Lib AS L\n\nINTERFACE Store\n    {iface_sig}\nEND INTERFACE\n\nCLASS BadStore IMPLEMENTS Store\n    PUBLIC FUNCTION CONSTRUCTOR()\n    END FUNCTION\n\n    {class_method}\nEND CLASS\n\nFUNCTION Start() AS VOID\nEND FUNCTION\n"
        );
        let (dir, main) = write_module_case(&format!("imported-iface-{case}"), &source);
        let exe = dir.join(format!("prog{}", std::env::consts::EXE_SUFFIX));
        let mut checked = run(bni().arg("check").arg(&main), None, limit).expect("bni check");
        checked.accept_expected_status();
        let mut built = run(bnc().arg(&main).arg("-o").arg(&exe), None, limit).expect("bnc");
        built.accept_expected_status();
        assert!(!exe.exists(), "{case}: bnc must not emit binary");

        let mut summaries = Vec::new();
        for (tool, out) in [("bni check", &checked), ("bnc", &built)] {
            assert!(!out.status.success(), "{case} {tool} must reject");
            let stderr = String::from_utf8_lossy(&out.stderr);
            assert!(
                stderr.contains("error[TYPE_MISMATCH]:"),
                "{case} {tool} expected TYPE_MISMATCH:\n{stderr}"
            );
            assert!(
                stderr.contains(expected_method) && stderr.contains("Store"),
                "{case} {tool} expected method {expected_method:?} and interface \"Store\" in:\n{stderr}"
            );
            let summary: Vec<String> = stderr
                .lines()
                .map(str::trim)
                .filter(|line| {
                    line.starts_with("error[TYPE_MISMATCH]:")
                        || line.starts_with("= cause:")
                        || line.starts_with("= help:")
                })
                .map(str::to_owned)
                .collect();
            summaries.push(summary);
        }
        assert_eq!(
            summaries[0], summaries[1],
            "{case}: bni vs bnc diagnostic parity"
        );
    }
}

const QUALIFIED_ALIAS_OK: &str = r#"
IMPORT Lib AS L
IMPORT Lib.Named AS NamedAlias

CLASS Tagged IMPLEMENTS NamedAlias
    PUBLIC tag AS STRING

    PUBLIC FUNCTION CONSTRUCTOR(t AS STRING)
        SELF.tag = t
    END FUNCTION

    PUBLIC FUNCTION Label() AS STRING
        RETURN "tagged:" + SELF.tag
    END FUNCTION
END CLASS

FUNCTION Show(n AS L.Named) AS STRING
    RETURN n.Label()
END FUNCTION

FUNCTION Start() AS VOID
    LET a AS NamedAlias = NEW Tagged("one")
    LET b AS L.Named = NEW Tagged("two")
    PRINT a.Label(), Show(a), Show(b)
END FUNCTION
"#;

#[test]
fn imported_interface_signature_accepts_qualified_interface_alias() {
    let (dir, main) = write_module_case("imported-iface-alias-ok", QUALIFIED_ALIAS_OK);
    let expected = "tagged:one tagged:one tagged:two\n";
    let limit = Duration::from_secs(60);

    let interpreted = run(bni().arg("run").arg(&main), None, limit).expect("run bni");
    assert!(
        interpreted.status.success(),
        "bni failed:\n{}",
        String::from_utf8_lossy(&interpreted.stderr)
    );
    assert!(
        interpreted.stderr.is_empty(),
        "expected no UNUSED_IMPORT or other warnings, got:\n{}",
        String::from_utf8_lossy(&interpreted.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&interpreted.stdout).replace("\r\n", "\n"),
        expected
    );

    let exe = dir.join(format!("prog{}", std::env::consts::EXE_SUFFIX));
    let built = run(bnc().arg(&main).arg("-o").arg(&exe), None, limit).expect("run bnc");
    assert!(
        built.status.success(),
        "bnc failed:\n{}",
        String::from_utf8_lossy(&built.stderr)
    );
    let compiled = run(&mut Command::new(&exe), None, limit).expect("run compiled");
    assert!(compiled.status.success(), "compiled failed");
    assert_eq!(
        String::from_utf8_lossy(&compiled.stdout).replace("\r\n", "\n"),
        expected
    );

    for (case, source, expected_code, expected_blamed) in [
        (
            "alias-method-mismatch",
            r"IMPORT Lib.Named AS NamedAlias
CLASS Bad IMPLEMENTS NamedAlias
    PUBLIC FUNCTION CONSTRUCTOR()
    END FUNCTION
    PUBLIC FUNCTION Label() AS INTEGER
        RETURN 1
    END FUNCTION
END CLASS
FUNCTION Start() AS VOID
END FUNCTION
",
            "TYPE_MISMATCH",
            "NamedAlias",
        ),
        (
            "alias-not-interface",
            r"IMPORT Lib.Item AS ItemAlias
CLASS Bad IMPLEMENTS ItemAlias
    PUBLIC FUNCTION CONSTRUCTOR()
    END FUNCTION
END CLASS
FUNCTION Start() AS VOID
END FUNCTION
",
            "TYPE_MISMATCH",
            "ItemAlias",
        ),
    ] {
        let (rdir, rmain) = write_module_case(&format!("imported-iface-{case}"), source);
        let rexe = rdir.join(format!("prog{}", std::env::consts::EXE_SUFFIX));
        let mut checked = run(bni().arg("check").arg(&rmain), None, limit).expect("bni check");
        checked.accept_expected_status();
        let mut rbuilt = run(bnc().arg(&rmain).arg("-o").arg(&rexe), None, limit).expect("bnc");
        rbuilt.accept_expected_status();
        let check_err = String::from_utf8_lossy(&checked.stderr).replace("\r\n", "\n");
        let build_err = String::from_utf8_lossy(&rbuilt.stderr).replace("\r\n", "\n");
        assert!(
            !checked.status.success()
                && check_err.contains(expected_code)
                && check_err.contains(expected_blamed),
            "{case}: expected {expected_code} blaming {expected_blamed}, got:\n{check_err}"
        );
        assert_eq!(build_err, check_err, "{case}: bni vs bnc parity");
    }
}

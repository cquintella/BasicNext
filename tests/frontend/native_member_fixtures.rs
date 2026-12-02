// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Conformance fixtures for 0.7.0 bodyless native members, module-level native
//! functions, and `HOST.NativeHandle` (language/0.7/0.7.md, "Native members
//! and `HOST.NativeHandle` (0.7.0)").

use std::collections::BTreeMap;
use std::fs;

use bn_frontend::frontend_session::FrontendSession;
use bn_frontend::lexer::lex;
use bn_frontend::module_graph::{ModuleRoot, RootProvenance};
use bn_frontend::parser::parse;
use bn_frontend::prepare::analyze_entry;
use bn_frontend::semantic::analyze_with_warnings;
use bn_source::SourceFile;

use crate::support::TestDir;

const INVALID_NATIVE_DECLARATION: &str = "INVALID_NATIVE_DECLARATION";
const NAME_NOT_FOUND: &str = "NAME_NOT_FOUND";

fn analyze_single(text: &str) -> Result<Vec<String>, (String, String)> {
    let source = SourceFile::new("fixture.bn", text.to_owned());
    let tokens = lex(&source).map_err(|d| (d.code.to_string(), d.message.to_string()))?;
    let program = parse(&tokens).map_err(|d| (d.code.to_string(), d.message.to_string()))?;
    analyze_with_warnings(&program)
        .map(|analysis| {
            analysis
                .warnings
                .into_iter()
                .map(|w| w.code.to_string())
                .collect()
        })
        .map_err(|d| (d.code.to_string(), d.message.to_string()))
}

#[test]
fn native_handle_class_with_alias_and_bodyless_and_bn_members_analyzes() {
    let source = "\
IMPORT HOST.NativeHandle AS NativeHandle

EXPORT CLASS Counter EXTENDS NativeHandle
    CONST DEFAULT_STEP AS INTEGER = 1
    PUBLIC FUNCTION CONSTRUCTOR(start AS INT64)
    PUBLIC FUNCTION Value() AS INT64
    PUBLIC STATIC FUNCTION Live() AS INT64
    PUBLIC FUNCTION Doubled() AS INT64
        RETURN SELF.Value() * 2
    END FUNCTION
    PUBLIC FUNCTION NoOp() AS VOID
    END FUNCTION
END CLASS

FUNCTION Start() AS VOID
    LET c AS Counter = NEW Counter(10)
    PRINT c.Doubled(), Counter.Live()
END FUNCTION
";
    let warnings = analyze_single(source).expect("valid native handle class");
    assert!(
        !warnings.iter().any(|code| code == "UNUSED_IMPORT"),
        "NativeHandle import used in EXTENDS must not warn: {warnings:?}"
    );
}

#[test]
fn native_handle_class_with_qualified_host_extends_analyzes() {
    let source = "\
IMPORT HOST.NativeHandle AS NH

EXPORT CLASS Handle EXTENDS HOST.NativeHandle
    PUBLIC FUNCTION CONSTRUCTOR(id AS INT64)
    PUBLIC FUNCTION Value() AS INT64
END CLASS

FUNCTION Start() AS VOID
    LET h AS Handle = NEW Handle(7)
    PRINT h.Value()
END FUNCTION
";
    let warnings = analyze_single(source).expect("qualified EXTENDS HOST.NativeHandle");
    assert!(
        !warnings.iter().any(|code| code == "UNUSED_IMPORT"),
        "NativeHandle import used via HOST.NativeHandle must not warn: {warnings:?}"
    );
}

#[test]
fn bodyless_free_function_and_class_member_in_native_module_analyzes() {
    let dir = TestDir::new("native_member_fixtures_module").expect("create test dir");
    let modules = dir.path().join("modules");
    fs::create_dir_all(&modules).expect("create modules dir");
    fs::write(
        modules.join("NativeMod.bn"),
        "\
EXPORT FUNCTION FreeAdd(a AS INTEGER, b AS INTEGER) AS INTEGER

EXPORT CLASS Ops
    PUBLIC STATIC FUNCTION Touch() AS VOID
END CLASS
",
    )
    .expect("write NativeMod.bn");
    fs::write(
        modules.join("NativeMod.binding"),
        "\
binding\t1
abi\t0
archive\tbn_native_mod
native\tFreeAdd\tbn_native_mod_free_add\tstatic\ti32,i32\ti32
native\tOps.Touch\tbn_native_mod_ops_touch\tstatic\t-\tvoid
",
    )
    .expect("write NativeMod.binding");
    let entry = dir.path().join("main.bn");
    fs::write(
        &entry,
        "\
IMPORT NativeMod AS M

FUNCTION Start() AS VOID
    M.Ops.Touch()
    PRINT M.FreeAdd(2, 3)
END FUNCTION
",
    )
    .expect("write main.bn");
    let mut session = FrontendSession::default();
    let overlays = BTreeMap::new();
    let roots = [ModuleRoot {
        path: modules,
        provenance: RootProvenance::CliFlag,
    }];
    analyze_entry(&entry, &mut session, &overlays, &roots)
        .expect("native module with bodyless free function and static method analyzes");
}

#[test]
fn ordinary_empty_void_function_and_constructor_still_analyze() {
    let source = "\
CLASS Box
    PUBLIC Value AS INTEGER = 0
    PUBLIC FUNCTION CONSTRUCTOR()
    END FUNCTION
    PUBLIC FUNCTION NoOp() AS VOID
    END FUNCTION
END CLASS

FUNCTION Start() AS VOID
END FUNCTION
";
    analyze_single(source).expect("ordinary empty BN functions remain valid");
}

#[test]
fn bodyless_member_outside_native_type_or_module_is_rejected() {
    for (label, source) in [
        (
            "bodyless non-void method in ordinary class",
            "\
CLASS Plain
    PUBLIC FUNCTION Value() AS INT64
END CLASS
FUNCTION Start() AS VOID
END FUNCTION
",
        ),
        (
            "bodyless void method in ordinary class",
            "\
CLASS Plain
    PUBLIC FUNCTION Touch() AS VOID
END CLASS
FUNCTION Start() AS VOID
END FUNCTION
",
        ),
        (
            "bodyless constructor in ordinary class",
            "\
CLASS Plain
    PUBLIC FUNCTION CONSTRUCTOR()
END CLASS
FUNCTION Start() AS VOID
END FUNCTION
",
        ),
        (
            "bodyless free function outside native module",
            "\
EXPORT FUNCTION NativeAdd(a AS INTEGER, b AS INTEGER) AS INTEGER
FUNCTION Start() AS VOID
END FUNCTION
",
        ),
    ] {
        let (code, message) = analyze_single(source).expect_err(label);
        assert_eq!(
            code, INVALID_NATIVE_DECLARATION,
            "{label}: unexpected diagnostic {code}: {message}"
        );
    }
}

#[test]
fn native_handle_class_forbids_fields_static_vars_destructor_and_subclassing() {
    for (label, source) in [
        (
            "instance field in native handle class",
            "\
IMPORT HOST.NativeHandle AS NativeHandle
EXPORT CLASS Bad EXTENDS NativeHandle
    PUBLIC x AS INTEGER = 0
    PUBLIC FUNCTION Value() AS INT64
END CLASS
FUNCTION Start() AS VOID
END FUNCTION
",
        ),
        (
            "static variable in native handle class",
            "\
IMPORT HOST.NativeHandle AS NativeHandle
EXPORT CLASS Bad EXTENDS NativeHandle
    PUBLIC STATIC count AS INTEGER = 0
    PUBLIC FUNCTION Value() AS INT64
END CLASS
FUNCTION Start() AS VOID
END FUNCTION
",
        ),
        (
            "BN destructor in native handle class",
            "\
IMPORT HOST.NativeHandle AS NativeHandle
EXPORT CLASS Bad EXTENDS NativeHandle
    PUBLIC FUNCTION DESTRUCTOR()
        PRINT \"bye\"
    END FUNCTION
END CLASS
FUNCTION Start() AS VOID
END FUNCTION
",
        ),
        (
            "subclassing a native handle class",
            "\
IMPORT HOST.NativeHandle AS NativeHandle
EXPORT CLASS BaseHandle EXTENDS NativeHandle
    PUBLIC FUNCTION Value() AS INT64
END CLASS
CLASS Derived EXTENDS BaseHandle
END CLASS
FUNCTION Start() AS VOID
END FUNCTION
",
        ),
        (
            "bodyless async function",
            "\
EXPORT ASYNC FUNCTION Work() AS INTEGER OR Error
FUNCTION Start() AS VOID
END FUNCTION
",
        ),
    ] {
        let (code, message) = analyze_single(source).expect_err(label);
        assert_eq!(
            code, INVALID_NATIVE_DECLARATION,
            "{label}: unexpected diagnostic {code}: {message}"
        );
    }
}

#[test]
fn missing_import_host_native_handle_is_rejected() {
    let source = "\
EXPORT CLASS Counter EXTENDS HOST.NativeHandle
    PUBLIC FUNCTION Value() AS INT64
END CLASS
FUNCTION Start() AS VOID
END FUNCTION
";
    let (code, message) = analyze_single(source).expect_err("missing IMPORT HOST.NativeHandle");
    assert_eq!(code, NAME_NOT_FOUND, "unexpected code: {code}: {message}");
    assert!(
        message.contains("HOST.NativeHandle") && message.contains("IMPORT HOST.NativeHandle"),
        "expected missing import guidance, got: {message}"
    );
}

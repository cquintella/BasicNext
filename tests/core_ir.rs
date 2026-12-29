// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Verifies that core frontend lowering and IR validation handle arbitrary
//! library modules purely through generic `<Module>.binding` descriptors,
//! without any library-specific names compiled into the core toolchain, and that
//! malformed or mismatched descriptors fail with attributed `BINDING_INVALID`
//! diagnostics.

#![allow(
    clippy::panic,
    clippy::expect_used,
    unreachable_pub,
    reason = "integration test suite"
)]

#[path = "support/mod.rs"]
mod support;

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use bn_diag::{DiagId, DiagnosticValue};
use bn_frontend::{
    frontend_session::FrontendSession,
    module_graph::{ModuleRoot, RootProvenance},
    prepare::{PrepareError, prepare},
};
use bn_ir::binding::{
    AbiType, BINDING_FORMAT_VERSION, HandleBinding, MemberBinding, NativeBinding, Receiver,
    ResultConvention,
};
use bn_ir::callee::{Callee, CalleeTable};
use bn_ir::{Constant, Instruction, Module, ModuleId, validate_module};
use bn_source::Span;
use support::TestDir;

const GENERIC_MODULE_SOURCE: &str = "\
IMPORT HOST.NativeHandle AS NativeHandle

EXPORT CLASS Widget EXTENDS NativeHandle
    PUBLIC FUNCTION CONSTRUCTOR()
    END FUNCTION
    PUBLIC FUNCTION Score() AS INTEGER
    END FUNCTION
    PUBLIC FUNCTION Compute(delta AS INTEGER) AS INTEGER OR Error
    END FUNCTION
    PUBLIC STATIC FUNCTION Ping() AS INTEGER
    END FUNCTION
END CLASS
";

const GENERIC_BINDING_SOURCE: &str = "\
binding\t2
abi\t0
archive\tacme_widget_provider
destroy\tWidget\tacme_widget_drop
symbol\tWidget.CONSTRUCTOR\tacme_widget_create
symbol\tWidget.Score\tacme_widget_score
symbol\tWidget.Compute\tacme_widget_compute
symbol\tWidget.Ping\tacme_widget_ping
";

const ENTRY_PROGRAM: &str = "\
IMPORT AcmeWidget AS W

FUNCTION Start() AS VOID
    LET ping AS INTEGER = W.Widget.Ping()
    LET item AS W.Widget = NEW W.Widget()
    LET score AS INTEGER = item.Score()
    LET computed AS INTEGER OR Error = item.Compute(5)
    IF computed IS Error THEN
        PRINT ping, score, computed.Code
    ELSE
        PRINT ping, score, computed
    END IF
    RELEASE item
END FUNCTION
";

fn prepare_with_root(entry: &Path, root: &Path) -> Result<Module, PrepareError> {
    let mut session = FrontendSession::default();
    let extras = [ModuleRoot {
        path: root.to_path_buf(),
        provenance: RootProvenance::CliFlag,
    }];
    prepare(entry, &mut session, &BTreeMap::new(), &extras)
        .map(|prepared| prepared.validated.into_module())
}

fn find_library_callee(module: &Module, suffix: &str) -> Callee {
    let table = CalleeTable::new(module);
    module
        .functions
        .iter()
        .flat_map(|function| &function.blocks)
        .flat_map(|block| &block.instructions)
        .find_map(|instruction| match instruction {
            Instruction::Constant {
                value: Constant::Function(name),
                ..
            } if name.ends_with(suffix) => table.callee(name).cloned(),
            _ => None,
        })
        .unwrap_or_else(|| panic!("expected lowered call reference ending with `{suffix}`"))
}

struct ExpectedMember<'a> {
    name: &'a str,
    symbol: &'a str,
    parameters: &'a [AbiType],
    result: ResultConvention,
    receiver: Receiver,
    declared_result: &'a str,
}

fn assert_expected_member(module: &Module, library_id: ModuleId, expected: &ExpectedMember<'_>) {
    let suffix = format!(".{}", expected.name);
    let Callee::Library {
        module: callee_module,
        member,
        binding,
        ..
    } = find_library_callee(module, &suffix)
    else {
        panic!("{} did not lower as Callee::Library", expected.name);
    };
    assert_eq!(
        callee_module, library_id,
        "callee module id mismatch for {}",
        expected.name
    );
    assert_eq!(
        member, expected.name,
        "resolved callee member mismatch for {}",
        expected.name
    );
    assert_eq!(
        binding,
        Some(MemberBinding::Native(NativeBinding {
            symbol: expected.symbol.to_owned(),
            parameters: expected.parameters.to_vec(),
            result: expected.result,
            receiver: expected.receiver,
            stops: Vec::new(),
            declared_parameters: vec![String::new(); expected.parameters.len()],
            declared_result: expected.declared_result.to_owned(),
        })),
        "descriptor-derived binding mismatch for {}",
        expected.name
    );
}

#[test]
fn generic_binding_module_lowers_through_descriptors_without_library_names() {
    let dir = TestDir::new("core-ir-generic").expect("create test dir");
    let custom_root = dir.join("custom_providers");
    fs::create_dir_all(&custom_root).expect("create custom provider root");
    fs::write(custom_root.join("AcmeWidget.bn"), GENERIC_MODULE_SOURCE)
        .expect("write AcmeWidget.bn");
    fs::write(
        custom_root.join("AcmeWidget.binding"),
        GENERIC_BINDING_SOURCE,
    )
    .expect("write AcmeWidget.binding");
    let entry = dir.join("main.bn");
    fs::write(&entry, ENTRY_PROGRAM).expect("write main.bn");

    let lowered = prepare_with_root(&entry, &custom_root).unwrap_or_else(|error| {
        panic!("expected generic prepare to pass: {:?}", error.diagnostic())
    });
    let validated = validate_module(lowered).expect("lowered IR must validate cleanly");
    let module = validated.as_module();

    let (library_id, library_name) = module
        .library_modules
        .iter()
        .find(|(_, name)| name.as_str() == "AcmeWidget")
        .map(|(id, name)| (*id, name.clone()))
        .expect("AcmeWidget registered as a library module");
    assert_eq!(library_name, "AcmeWidget");

    let table = module
        .library_bindings
        .get(&library_id)
        .expect("AcmeWidget binding table present in IR");
    assert_eq!(table.version, BINDING_FORMAT_VERSION);
    assert_eq!(table.abi, Some(0));
    assert_eq!(table.archive, "acme_widget_provider");
    assert!(
        table.interface_hash.is_some(),
        "expected canonical interface hash"
    );
    assert_eq!(
        table.handle("Widget"),
        Some(&HandleBinding::Arc {
            destructor: "acme_widget_drop".to_owned(),
        })
    );

    let expected_members = [
        ExpectedMember {
            name: "Widget.CONSTRUCTOR",
            symbol: "acme_widget_create",
            parameters: &[],
            result: ResultConvention::Value(AbiType::Handle),
            receiver: Receiver::Static,
            declared_result: "",
        },
        ExpectedMember {
            name: "Widget.Ping",
            symbol: "acme_widget_ping",
            parameters: &[],
            result: ResultConvention::Value(AbiType::Int32),
            receiver: Receiver::Static,
            declared_result: "INTEGER",
        },
        ExpectedMember {
            name: "Widget.Score",
            symbol: "acme_widget_score",
            parameters: &[],
            result: ResultConvention::Value(AbiType::Int32),
            receiver: Receiver::Instance,
            declared_result: "INTEGER",
        },
        ExpectedMember {
            name: "Widget.Compute",
            symbol: "acme_widget_compute",
            parameters: &[AbiType::Int32],
            result: ResultConvention::ValueOrError(AbiType::Int64),
            receiver: Receiver::Instance,
            declared_result: "INTEGER",
        },
    ];

    for expected in &expected_members {
        assert_expected_member(module, library_id, expected);
    }

    assert!(
        module
            .functions
            .iter()
            .filter(|function| {
                function.name.starts_with(&format!(
                    "#{}.",
                    ModuleId::from(bn_types::ModuleId(library_id.0)).0
                ))
            })
            .all(|function| function.name.ends_with(".$fields")),
        "library bodies must not be lowered into IR functions"
    );
}

#[test]
fn error_constructor_ir_requires_every_field_and_its_declared_type() {
    let dir = TestDir::new("error-ir").expect("test directory");
    let entry = dir.path().join("main.bn");
    fs::write(&entry, "FUNCTION Start() AS VOID\n    PRINT NEW Error(\"D\", 7, \"O\", \"M\", \"C\")\nEND FUNCTION\n").expect("write error program");
    for wrong_type in [false, true] {
        let mut module = prepare_with_root(&entry, dir.path()).expect("valid constructor");
        let fields = module
            .functions
            .iter_mut()
            .flat_map(|f| &mut f.blocks)
            .flat_map(|b| &mut b.instructions)
            .find_map(|i| match i {
                Instruction::Allocate {
                    type_name,
                    arguments,
                    ..
                } if type_name == "Error" => Some(arguments),
                _ => None,
            })
            .expect("error allocation");
        if wrong_type {
            fields.swap(0, 1);
        } else {
            *fields = fields[..4].to_vec().into();
        }
        assert!(
            validate_module(module).is_err(),
            "malformed Error accepted, wrong_type={wrong_type}"
        );
    }
}

#[test]
fn invalid_binding_metadata_yields_attributed_diagnostic() {
    let cases: [(&str, &str, &str); 5] = [
        (
            "unknown-record",
            "binding\t2\nabi\t0\narchive\tacme_widget_provider\nbogus\tvalue\n",
            "bogus",
        ),
        (
            "unsupported-abi",
            "binding\t2\nabi\t99\narchive\tacme_widget_provider\n",
            "99",
        ),
        (
            "unsupported-format",
            "binding\t99\nabi\t0\narchive\tacme_widget_provider\n",
            "99",
        ),
        (
            "unknown-member-override",
            "binding\t2\nabi\t0\narchive\tacme_widget_provider\nsymbol\tWidget.Ghost\tacme_ghost\n",
            "Widget.Ghost",
        ),
        ("missing-archive", "binding\t2\nabi\t0\n", "archive"),
    ];

    for (label, bad_binding, expected_detail_fragment) in cases {
        let dir = TestDir::new(&format!("core-ir-invalid-{label}")).expect("create test dir");
        let custom_root = dir.join("custom_providers");
        fs::create_dir_all(&custom_root).expect("create custom provider root");
        fs::write(custom_root.join("AcmeWidget.bn"), GENERIC_MODULE_SOURCE)
            .expect("write AcmeWidget.bn");
        let binding_path = custom_root.join("AcmeWidget.binding");
        fs::write(&binding_path, bad_binding).expect("write invalid AcmeWidget.binding");
        let entry = dir.join("main.bn");
        fs::write(&entry, ENTRY_PROGRAM).expect("write main.bn");

        let error = prepare_with_root(&entry, &custom_root)
            .expect_err(&format!("expected binding failure for case {label}"));
        let PrepareError::Load(module_error) = error else {
            panic!(
                "case {label} stopped in wrong phase ({}) instead of Load: {:?}",
                error.phase(),
                error.diagnostic()
            );
        };
        let diagnostic = &module_error.diagnostic;
        assert_eq!(
            diagnostic.code,
            DiagId::BINDING_INVALID.code(),
            "case {label} produced wrong diagnostic code"
        );
        assert_ne!(
            diagnostic.span,
            Span::unknown(),
            "case {label} must attribute the import span"
        );
        assert!(
            module_error.source.name.ends_with("main.bn"),
            "case {label} should attribute source to importer main.bn, got {}",
            module_error.source.name
        );

        let structured = diagnostic
            .structured
            .as_ref()
            .expect("BINDING_INVALID diagnostic carries structured arguments");
        assert_eq!(structured.id, DiagId::BINDING_INVALID);
        let path_arg = structured
            .args
            .iter()
            .find(|(name, _)| name == "path")
            .and_then(|(_, val)| match val {
                DiagnosticValue::Text(text) => Some(text.as_str()),
                _ => None,
            })
            .expect("BINDING_INVALID structured arguments include path");
        assert!(
            path_arg.ends_with("AcmeWidget.binding"),
            "case {label} structured path should name AcmeWidget.binding, got {path_arg}"
        );

        let rendered = diagnostic.render(&module_error.source);
        assert!(
            rendered.contains("AcmeWidget.binding") && rendered.contains(expected_detail_fragment),
            "case {label} rendered diagnostic missing file or detail `{expected_detail_fragment}`:\n{rendered}"
        );
    }
}

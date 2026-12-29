// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

use bn_ir::binding::{AbiType, MemberBinding, ResultConvention};

use super::*;

#[test]
fn constructor_stop_uses_fallible_handle_result() {
    let module = ModuleSource::parse(
        "EXPORT CLASS Widget EXTENDS HOST.NativeHandle\n    PUBLIC FUNCTION CONSTRUCTOR()\n    END FUNCTION\nEND CLASS\n",
    )
    .expect("valid native module");
    let raw = BindingTable::parse(
        "binding\t2\nabi\t0\narchive\tbn_widget\nstop\tWidget.CONSTRUCTOR\tALLOCATION_TOO_LARGE\n",
    )
    .expect("raw descriptor");
    let table = resolve_table(&module, raw).expect("resolved descriptor");
    let Some(MemberBinding::Native(binding)) = table.member("Widget.CONSTRUCTOR") else {
        panic!("expected native Widget.CONSTRUCTOR");
    };
    assert_eq!(
        binding.result,
        ResultConvention::ValueOrStop(AbiType::Handle)
    );
    assert!(binding.declared_result.is_empty());
}

#[test]
fn thunk_build_and_frontend_produce_identical_table_and_hash_with_double_slash_strings() {
    let source = "\
IMPORT HOST.NativeHandle AS NativeHandle
EXPORT CONST ENDPOINT_URL AS STRING = \"http://example.com//v1\"
EXPORT CONST LIMIT AS INTEGER = 42
EXPORT CONST RATIO AS FLOAT = 1.5
EXPORT CONST ENABLED AS BOOLEAN = TRUE

EXPORT FUNCTION ABS(value AS INTEGER) AS INTEGER
END FUNCTION
EXPORT FUNCTION ABS_INT8(value AS INT8) AS INT8
END FUNCTION

EXPORT CLASS Frame EXTENDS NativeHandle
    PUBLIC FUNCTION CONSTRUCTOR(capacity AS INTEGER)
    END FUNCTION
    PUBLIC FUNCTION Fill(dest AS POINTER TO FLOAT[]) AS VOID OR Error
    END FUNCTION
    PUBLIC FUNCTION Sum(values AS FLOAT[]) AS FLOAT
    END FUNCTION
    PUBLIC FUNCTION Doubled() AS INTEGER
        LET note AS STRING = \"http://ignored//not-a-comment\"
        RETURN 2
    END FUNCTION
END CLASS
";
    let descriptor = "\
binding\t2
abi\t0
archive\tbn_test
stop\tFrame.Sum\tVECTOR_LENGTH_MISMATCH
";
    let dir = std::env::temp_dir().join(format!("bn-thunk-resolve-{}", std::process::id()));
    if dir.exists() {
        std::fs::remove_dir_all(&dir).expect("clean stale scratch dir");
    }
    std::fs::create_dir_all(&dir).expect("create scratch dir");
    let bn_path = dir.join("Test.bn");
    let binding_path = dir.join("Test.binding");
    std::fs::write(&bn_path, source).expect("write Test.bn");
    std::fs::write(&binding_path, descriptor).expect("write Test.binding");

    let from_thunk = crate::read_resolved_table(&binding_path, &bn_path).expect("thunk resolved");
    let raw = BindingTable::parse(descriptor).expect("parse descriptor");
    let from_frontend = bn_frontend::binding_resolve::resolve_binding_source(source, raw)
        .expect("frontend resolved");

    std::fs::remove_dir_all(&dir).expect("remove scratch dir");

    assert_eq!(from_thunk, from_frontend);
    assert!(from_thunk.interface_hash.is_some());
    let Some(MemberBinding::Native(fill)) = from_thunk.member("Frame.Fill") else {
        panic!("Frame.Fill native");
    };
    assert_eq!(fill.parameters, vec![AbiType::Region]);
    assert_eq!(fill.declared_parameters, vec!["FLOAT".to_owned()]);
}

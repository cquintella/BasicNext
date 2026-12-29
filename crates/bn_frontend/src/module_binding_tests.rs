// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! The descriptor loader against entries that are not plain files.

use super::{
    bounded_text, check_typed_members, not_a_file, read_descriptor, resolve_and_validate_binding,
};
use std::path::PathBuf;
use std::sync::mpsc;
use std::time::Duration;

/// How long a refusal may take; an open that waits for a FIFO writer never
/// answers.
const ANSWER_WITHIN: Duration = Duration::from_secs(10);

fn scratch(name: &str) -> PathBuf {
    let directory =
        std::env::temp_dir().join(format!("bn-module-binding-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&directory);
    std::fs::create_dir_all(&directory).expect("scratch directory");
    directory
}

/// A link to nothing is a descriptor that exists and cannot be read, not a
/// library without one.
#[test]
fn a_dangling_link_is_a_refused_descriptor() {
    let directory = scratch("dangling");
    let module = directory.join("Lib.bn");
    std::os::unix::fs::symlink(directory.join("missing"), directory.join("Lib.binding"))
        .expect("symlink");
    let result = read_descriptor(&module);
    assert!(result.is_err(), "{result:?}");
    let _ = std::fs::remove_dir_all(&directory);
}

/// The open itself never waits: a FIFO that replaced the file after the
/// path check is refused at once.
#[test]
fn reading_a_fifo_answers_at_once() {
    let directory = scratch("fifo");
    let fifo = directory.join("Lib.binding");
    let status = std::process::Command::new("mkfifo")
        .arg(&fifo)
        .status()
        .expect("run mkfifo");
    assert!(status.success(), "mkfifo failed");
    let (sender, receiver) = mpsc::channel();
    let path = fifo.clone();
    std::thread::spawn(move || {
        let _ = sender.send(bounded_text(&path));
    });
    let answer = receiver
        .recv_timeout(ANSWER_WITHIN)
        .expect("the read answered");
    assert_eq!(answer, Err(not_a_file()));
    let _ = std::fs::remove_dir_all(&directory);
}

fn typed_table() -> bn_ir::binding::BindingTable {
    bn_ir::binding::BindingTable::parse(
        "binding\t2\narchive\tbn_math\nnative\tABS_INT64\tbn_math_abs_int64\tstatic\ti64\ti64\n",
    )
    .expect("descriptor")
}

/// A typed member serves a public member the module declares.
#[test]
fn a_typed_member_with_its_public_form_is_accepted() {
    assert_eq!(
        check_typed_members(&typed_table(), |name| name == "ABS"),
        Ok(())
    );
}

/// A typed member whose public form the module does not declare is refused,
/// naming both.
#[test]
fn a_typed_member_without_its_public_form_is_refused() {
    let detail = check_typed_members(&typed_table(), |_| false).expect_err("refused");
    assert!(
        detail.contains("ABS_INT64") && detail.contains("`ABS`"),
        "{detail}"
    );
}

#[test]
fn resolve_populates_declared_result_for_handles_temporals_scalars_and_typed_overloads() {
    let source = "\
IMPORT OtherLib AS Other
IMPORT ExternalLib.Token AS ExtToken

EXPORT CLASS Child EXTENDS HOST.NativeHandle
    PUBLIC FUNCTION CONSTRUCTOR()
    END FUNCTION
END CLASS

EXPORT CLASS Parent EXTENDS HOST.NativeHandle
    PUBLIC FUNCTION CONSTRUCTOR()
    END FUNCTION
    PUBLIC FUNCTION MakeChild() AS Child
    END FUNCTION
    PUBLIC FUNCTION MakeForeign() AS Other.Box
    END FUNCTION
    PUBLIC FUNCTION MakeImported() AS ExtToken
    END FUNCTION
    PUBLIC FUNCTION GetText() AS STRING
    END FUNCTION
END CLASS

EXPORT FUNCTION MakeDate() AS DATE
END FUNCTION
EXPORT FUNCTION MakeTime() AS TIME
END FUNCTION
EXPORT FUNCTION MakeInt32Stop() AS INTEGER
END FUNCTION
EXPORT FUNCTION MakeByte() AS BYTE
END FUNCTION
EXPORT FUNCTION MakeUInt64() AS UINT64
END FUNCTION
EXPORT FUNCTION MakeFloat32() AS FLOAT32
END FUNCTION
EXPORT FUNCTION ABS(value AS FLOAT) AS FLOAT
END FUNCTION
EXPORT FUNCTION Dot(left AS FLOAT[], right AS FLOAT[]) AS FLOAT
END FUNCTION
";
    let descriptor = "\
binding\t2
abi\t0
archive\tbn_demo
stop\tMakeInt32Stop\tNUMERIC_OVERFLOW
native\tABS_BYTE\tbn_demo_abs_byte\tstatic\ti64\ti64
native\tABS_INT8\tbn_demo_abs_int8\tstatic\ti64\ti64
native\tABS_FLOAT32\tbn_demo_abs_float32\tstatic\tf64\tf64
native\tDot_BYTE\tbn_demo_dot_byte\tstatic\tvector,vector\tf64
";
    let file = bn_source::SourceFile::new("BNDemo.bn", source);
    let tokens = crate::lexer::lex(&file).expect("lex BNDemo");
    let program = crate::parser::parse(&tokens).expect("parse BNDemo");
    let raw = bn_ir::binding::BindingTable::parse(descriptor).expect("parse descriptor");
    let resolved = resolve_and_validate_binding(&program, &raw).expect("resolve BNDemo");

    let declared_of = |member: &str| -> &str {
        match resolved.members.get(member) {
            Some(bn_ir::binding::MemberBinding::Native(native)) => &native.declared_result,
            other => panic!("expected native binding for {member}, got {other:?}"),
        }
    };

    assert_eq!(declared_of("Parent.CONSTRUCTOR"), "", "constructor");
    assert_eq!(
        declared_of("Parent.MakeChild"),
        "Child",
        "cross-class handle"
    );
    assert_eq!(
        declared_of("Parent.MakeForeign"),
        "OtherLib.Box",
        "cross-library aliased handle"
    );
    assert_eq!(
        declared_of("Parent.MakeImported"),
        "ExternalLib.Token",
        "direct imported class handle"
    );
    assert_eq!(declared_of("Parent.GetText"), "", "string non-narrowed");
    assert_eq!(declared_of("MakeDate"), "DATE", "date return");
    assert_eq!(declared_of("MakeTime"), "TIME", "time return");
    assert_eq!(
        declared_of("MakeInt32Stop"),
        "INTEGER",
        "widened INTEGER stop preserves declared type"
    );
    assert_eq!(declared_of("MakeByte"), "BYTE", "byte return");
    assert_eq!(declared_of("MakeUInt64"), "UINT64", "uint64 return");
    assert_eq!(declared_of("MakeFloat32"), "FLOAT32", "float32 return");
    assert_eq!(declared_of("ABS_BYTE"), "BYTE", "typed integer overload");
    assert_eq!(declared_of("ABS_INT8"), "INT8", "typed signed overload");
    assert_eq!(
        declared_of("ABS_FLOAT32"),
        "FLOAT32",
        "typed float overload"
    );
    assert_eq!(
        declared_of("Dot_BYTE"),
        "",
        "float-returning vector overload must not narrow to BYTE"
    );
}

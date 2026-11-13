// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! The binding descriptor of `BNWeb` agrees with the module that declares the
//! members and with the library that exports the symbols:
//!
//! - every member of `modules/bn/BNWeb.bn` has a record, or a `bnc` line in
//!   `tests/web_surface.allow`; every record names a declared member;
//! - a `native` record's receiver, parameter words and result are those its
//!   declaration implies (`INTEGER` is `i64`, `BOOLEAN` is `bool`, a
//!   `HOST.Net` value is `endpoint`, `cidr` or `address`, a `FUNCTION` is
//!   `callback`, any object is `handle`; `T OR Error` is `t|error`; a
//!   `CONSTRUCTOR` is static and returns its `handle`: `NEW` yields no `Error`,
//!   so a constructor cannot fail);
//! - its symbol is an export of `libraries/bn_web` whose Rust signature is
//!   the expansion of the record in the C ABI convention of this gate;
//! - every class with a `native` record has a `handle` record whose hooks
//!   are counted-handle exports of the library.

use crate::binding_table::{Export, exports, production_sources, split_top_level};
use bn_ir::binding::{
    AbiType, BindingTable, MemberBinding, NativeBinding, Receiver, ResultConvention,
};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

const MODULE: &str = "modules/bn/BNWeb.bn";
const DESCRIPTOR: &str = "modules/bn/BNWeb.binding";
const SURFACE_ALLOW: &str = "tests/web_surface.allow";
const LIBRARY: &str = "libraries/bn_web/src";
/// The archive the descriptor names.
const ARCHIVE: &str = "bn_web";
/// The backend whose gaps the surface allow file lists for `bnc`.
const NATIVE_BACKEND: &str = "bnc";
/// The macro that exports the retain and release hooks of a counted table.
const COUNTED_MACRO: &str = "counted_abi!(";
/// The macro that lists every counted table as `(table, retain, release)`.
const COUNTED_LIST_MACRO: &str = "counted_abis!(\n";
/// The end of a macro invocation at the start of a line.
const INVOCATION_END: &str = "\n);";
/// The member name of a constructor.
const CONSTRUCTOR: &str = "CONSTRUCTOR";
/// The alternative that makes a result fallible.
const OR_ERROR: &str = " OR Error";

/// A member as the module declares it.
#[derive(Clone, Debug)]
struct Declared {
    is_static: bool,
    parameters: Vec<String>,
    result: Option<String>,
}

/// `Class.Member` → declaration, for every `FUNCTION` of every `EXPORT CLASS`.
fn declared_members(module: &str) -> BTreeMap<String, Declared> {
    let mut found = BTreeMap::new();
    let mut class: Option<String> = None;
    for line in module.lines().map(str::trim) {
        if let Some(name) = line.strip_prefix("EXPORT CLASS ") {
            class = Some(name.trim().to_owned());
            continue;
        }
        if line == "END CLASS" {
            class = None;
            continue;
        }
        let Some(class) = &class else { continue };
        let rest = line.strip_prefix("PUBLIC ").unwrap_or(line);
        let (is_static, rest) = match rest.strip_prefix("STATIC ") {
            Some(rest) => (true, rest),
            None => (false, rest),
        };
        let Some(rest) = rest.strip_prefix("FUNCTION ") else {
            continue;
        };
        let Some((name, after)) = rest.split_once('(') else {
            continue;
        };
        let Some((inside, tail)) = after.rsplit_once(')') else {
            continue;
        };
        let parameters = split_top_level(inside)
            .iter()
            .map(|parameter| {
                parameter
                    .split_once(" AS ")
                    .map_or(parameter.as_str(), |(_, written)| written)
                    .trim()
                    .to_owned()
            })
            .collect();
        let result = tail
            .trim()
            .strip_prefix("AS ")
            .map(|written| written.trim().to_owned());
        found.insert(
            format!("{class}.{}", name.trim()),
            Declared {
                is_static,
                parameters,
                result,
            },
        );
    }
    found
}

/// The descriptor word of a declared parameter or result type.
fn type_word(written: &str) -> &'static str {
    match written {
        "INTEGER" => "i64",
        "DOUBLE" => "f64",
        "BOOLEAN" => "bool",
        "STRING" => "string",
        "Net.Endpoint" => "endpoint",
        "Net.CIDR" => "cidr",
        "Net.Address" => "address",
        _ if written.starts_with("FUNCTION") => "callback",
        _ => "handle",
    }
}

/// The result word a declaration implies (`void`, `string|error`, …).
fn result_word_of(member: &str, declared: &Declared) -> String {
    if member.ends_with(&format!(".{CONSTRUCTOR}")) {
        return "handle".to_owned();
    }
    match declared.result.as_deref() {
        None | Some("VOID") => "void".to_owned(),
        Some(written) => match written.strip_suffix(OR_ERROR) {
            Some("VOID") => "void|error".to_owned(),
            Some(value) => format!("{}|error", type_word(value)),
            None => type_word(written).to_owned(),
        },
    }
}

fn result_word(result: ResultConvention) -> String {
    match result {
        ResultConvention::Void => "void".to_owned(),
        ResultConvention::Value(value) => value.word().to_owned(),
        ResultConvention::VoidOrError => "void|error".to_owned(),
        ResultConvention::ValueOrError(value) => format!("{}|error", value.word()),
    }
}

/// The Rust parameter types one descriptor word crosses as.
fn rust_inputs(word: &str) -> Vec<&'static str> {
    match word {
        "i32" | "bool" => vec!["i32"],
        "i64" => vec!["i64"],
        "f64" => vec!["f64"],
        "string" | "address" => vec!["*const c_char"],
        "bytes" => vec!["*const u8", "i64"],
        "handle" => vec!["u64"],
        "callback" => vec!["extern \"C\" fn(u64, u64)"],
        "endpoint" | "cidr" => vec!["*const c_char", "i32"],
        _ => vec!["?"],
    }
}

/// The Rust result and the out-parameter (if any) of a result word.
fn rust_result(word: &str) -> (&'static str, Option<&'static str>) {
    let value = |word: &str| match word {
        "void" => "",
        "i32" | "bool" => "i32",
        "i64" => "i64",
        "f64" => "f64",
        "string" | "address" => "*mut c_char",
        "handle" => "u64",
        _ => "?",
    };
    let out = |word: &str| match word {
        "i32" | "bool" => Some("*mut i32"),
        "i64" => Some("*mut i64"),
        "f64" => Some("*mut f64"),
        "string" | "address" => Some("*mut *mut c_char"),
        "handle" => Some("*mut u64"),
        _ => Some("?"),
    };
    match word.strip_suffix("|error") {
        Some("void") => ("i32", None),
        Some(fallible) => ("i32", out(fallible)),
        None => (value(word), None),
    }
}

/// The signature a record expands to in the C ABI convention.
fn expansion(words: &[&str], receiver: Receiver, result: &str) -> (Vec<String>, String) {
    let mut parameters = Vec::new();
    if receiver == Receiver::Instance {
        parameters.push("u64".to_owned());
    }
    for word in words {
        parameters.extend(rust_inputs(word).into_iter().map(str::to_owned));
    }
    let (returned, out) = rust_result(result);
    parameters.extend(out.map(str::to_owned));
    (parameters, returned.to_owned())
}

/// The retain and release hooks the library exports through its macro.
fn counted_hooks(sources: &[String]) -> BTreeSet<String> {
    let mut hooks = BTreeSet::new();
    for text in sources {
        let mut rest = text.as_str();
        while let Some(start) = rest.find(COUNTED_MACRO) {
            rest = &rest[start + COUNTED_MACRO.len()..];
            let end = rest.find(')').unwrap_or(rest.len());
            let names = rest[..end]
                .split(',')
                .map(str::trim)
                .filter(|name| !name.is_empty())
                .collect::<Vec<_>>();
            hooks.extend(names.iter().skip(1).map(|name| (*name).to_owned()));
        }
        let mut rest = text.as_str();
        while let Some(start) = rest.find(COUNTED_LIST_MACRO) {
            rest = &rest[start + COUNTED_LIST_MACRO.len()..];
            let end = rest.find(INVOCATION_END).unwrap_or(rest.len());
            for tuple in rest[..end].split('(').skip(1) {
                let names = tuple[..tuple.find(')').unwrap_or(tuple.len())]
                    .split(',')
                    .map(str::trim)
                    .filter(|name| !name.is_empty())
                    .collect::<Vec<_>>();
                hooks.extend(names.iter().skip(1).map(|name| (*name).to_owned()));
            }
        }
    }
    hooks
}

/// The members `bnc` is allowed not to serve.
fn native_gaps(allow: &str) -> BTreeSet<String> {
    allow
        .lines()
        .filter(|line| !line.starts_with('#'))
        .filter_map(|line| {
            let mut fields = line.split('\t');
            let member = fields.next()?;
            (fields.next()? == NATIVE_BACKEND).then(|| member.to_owned())
        })
        .collect()
}

/// Everything the gate compares, read once.
struct Sources {
    module: String,
    descriptor: String,
    allow: String,
    exports: Vec<Export>,
    hooks: BTreeSet<String>,
}

fn repository_sources() -> Sources {
    let mut files = Vec::new();
    production_sources(Path::new(LIBRARY), &mut files);
    let texts = files
        .iter()
        .map(|file| fs::read_to_string(file).expect("read a library source"))
        .collect::<Vec<_>>();
    Sources {
        module: fs::read_to_string(MODULE).expect("read the module"),
        descriptor: fs::read_to_string(DESCRIPTOR)
            .unwrap_or_else(|error| panic!("{DESCRIPTOR}: {error}")),
        allow: fs::read_to_string(SURFACE_ALLOW).expect("read the surface allow file"),
        exports: texts.iter().flat_map(|text| exports(text)).collect(),
        hooks: counted_hooks(&texts),
    }
}

/// The disagreements between descriptor, module and library; empty when the
/// gate passes.
fn problems(sources: &Sources) -> Vec<String> {
    let table = match BindingTable::parse(&sources.descriptor) {
        Ok(table) => table,
        Err(error) => {
            return vec![format!(
                "{DESCRIPTOR}: line {}: {:?}",
                error.line, error.reason
            )];
        }
    };
    let mut found = Vec::new();
    if table.archive != ARCHIVE {
        found.push(format!("archive {} is not {ARCHIVE}", table.archive));
    }
    let declared = declared_members(&sources.module);
    let gaps = native_gaps(&sources.allow);
    for member in declared.keys() {
        if table.member(member).is_none() && !gaps.contains(member) {
            found.push(format!(
                "{member}: declared, no record and no bnc allow line"
            ));
        }
    }
    let mut native_classes = BTreeSet::new();
    for (member, binding) in &table.members {
        let Some(declaration) = declared.get(member) else {
            found.push(format!("{member}: record for an undeclared member"));
            continue;
        };
        let MemberBinding::Native(native) = binding else {
            continue;
        };
        if let Some((class, _)) = member.split_once('.') {
            native_classes.insert(class.to_owned());
        }
        found.extend(native_problems(
            member,
            declaration,
            native,
            &sources.exports,
        ));
    }
    for class in &native_classes {
        match table.handle(class) {
            None => found.push(format!("{class}: native records and no handle record")),
            Some(handle) => {
                for hook in [&handle.retain, &handle.release] {
                    if !sources.hooks.contains(hook) {
                        found.push(format!("{class}: {hook} is not a counted-handle export"));
                    }
                }
            }
        }
    }
    found
}

/// How one native record disagrees with its declaration and its export.
fn native_problems(
    member: &str,
    declaration: &Declared,
    native: &NativeBinding,
    exports: &[Export],
) -> Vec<String> {
    let mut found = Vec::new();
    let is_constructor = member.ends_with(&format!(".{CONSTRUCTOR}"));
    let receiver = if declaration.is_static || is_constructor {
        Receiver::Static
    } else {
        Receiver::Instance
    };
    if native.receiver != receiver {
        found.push(format!(
            "{member}: receiver {:?}, declared {receiver:?}",
            native.receiver
        ));
    }
    let words = native
        .parameters
        .iter()
        .map(|value| value.word())
        .collect::<Vec<_>>();
    let implied = declaration
        .parameters
        .iter()
        .map(|written| type_word(written))
        .collect::<Vec<_>>();
    if words != implied {
        found.push(format!(
            "{member}: parameters {words:?}, declared {implied:?}"
        ));
    }
    let result = result_word(native.result);
    let implied_result = result_word_of(member, declaration);
    if result != implied_result {
        found.push(format!(
            "{member}: result {result}, declared {implied_result}"
        ));
    }
    let Some(export) = exports.iter().find(|export| export.name == native.symbol) else {
        found.push(format!(
            "{member}: {} is not an export of {LIBRARY}",
            native.symbol
        ));
        return found;
    };
    let (parameters, returned) = expansion(&words, native.receiver, &result);
    if export.parameters != parameters || export.result != returned {
        found.push(format!(
            "{member}: {} is ({}) -> {:?}, the record expands to ({}) -> {returned:?}",
            native.symbol,
            export.parameters.join(", "),
            export.result,
            parameters.join(", ")
        ));
    }
    found
}

#[test]
fn binding_table_bnweb_descriptor_agrees_with_module_and_library() {
    let found = problems(&repository_sources());
    assert!(
        found.is_empty(),
        "{} problems:\n{}",
        found.len(),
        found.join("\n")
    );
}

#[test]
fn binding_table_bnweb_descriptor_records_every_served_member() {
    let sources = repository_sources();
    let table = BindingTable::parse(&sources.descriptor).expect("the descriptor reads");
    let served = table
        .members
        .values()
        .filter(|binding| matches!(binding, MemberBinding::Native(_)))
        .count();
    assert!(served >= 100, "only {served} native records");
}

#[test]
fn binding_table_a_planted_record_fails() {
    let mut sources = repository_sources();
    sources
        .descriptor
        .push_str("native\tResponse.Planted\tbn_web_response_status\tself\t-\ti64\n");
    let found = problems(&sources);
    assert!(
        found
            .iter()
            .any(|problem| problem.starts_with("Response.Planted: record for an undeclared")),
        "{found:?}"
    );
}

#[test]
fn binding_table_a_planted_declaration_fails() {
    let mut sources = repository_sources();
    sources.module = sources.module.replacen(
        "EXPORT CLASS Response\n",
        "EXPORT CLASS Response\n    PUBLIC FUNCTION Planted() AS INTEGER\n        RETURN 0\n    END FUNCTION\n",
        1,
    );
    let found = problems(&sources);
    assert!(
        found
            .iter()
            .any(|problem| problem.starts_with("Response.Planted: declared, no record")),
        "{found:?}"
    );
}

#[test]
fn binding_table_a_planted_signature_change_fails() {
    let mut sources = repository_sources();
    let export = sources
        .exports
        .iter_mut()
        .find(|export| export.name == "bn_web_response_set_status")
        .expect("the export exists");
    export.parameters = vec!["u64".to_owned(), "i32".to_owned()];
    let found = problems(&sources);
    assert!(
        found.iter().any(|problem| problem.starts_with("Response.SetStatus: bn_web_response_set_status is")),
        "{found:?}"
    );
}

#[test]
fn binding_table_type_words_cover_the_reader() {
    for word in [
        "i32", "i64", "f64", "bool", "string", "bytes", "handle", "callback", "endpoint", "cidr",
        "address",
    ] {
        assert!(
            AbiType::from_word(word).is_some(),
            "the reader does not know {word}"
        );
        assert!(!rust_inputs(word).contains(&"?"), "no expansion for {word}");
    }
}

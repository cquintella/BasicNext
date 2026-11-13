// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Generates one thunk per native and handle record of the log descriptor.
//! `bn_ir` is a build dependency only.

#![expect(clippy::expect_used, reason = "a build script fails the build")]
#![expect(clippy::panic, reason = "a build script fails the build")]

use std::collections::BTreeMap;
use std::env;
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn emit(code: &mut String, args: std::fmt::Arguments<'_>) {
    code.write_fmt(args).expect("format thunk text");
}

use bn_ir::binding::{AbiType, BindingTable, MemberBinding, Receiver, ResultConvention};

const FUNCTION_WORD: &str = "FUNCTION ";
const STRUCT_WORD: &str = "EXPORT STRUCT ";
const STRUCT_END: &str = "END STRUCT";
const TYPE_SEPARATOR: &str = " AS ";

#[derive(Clone)]
struct Field {
    name: String,
    kind: &'static str,
    rust: &'static str,
}

#[derive(Clone)]
struct StructDef {
    name: String,
    fields: Vec<Field>,
}

enum Param {
    Int64,
    String,
    Handle,
    Struct(StructDef),
}

enum Return {
    Status,
    VoidOrError,
    StringOrError,
    HandleOrError,
}

struct Thunk {
    symbol: String,
    params: Vec<Param>,
    result: Return,
    /// `super` for the log exports, `fixture` for the crossing fixture.
    target: &'static str,
}

fn main() {
    let manifest = Path::new(&env::var("CARGO_MANIFEST_DIR").expect("manifest")).to_path_buf();
    let modules = manifest.join("../../modules/bn");
    let binding_path = modules.join("BNLog.binding");
    let source_path = modules.join("BNLog.bn");
    let fixture_path = manifest.join("fixtures/crossing.binding");
    for path in [&binding_path, &source_path, &fixture_path] {
        println!("cargo:rerun-if-changed={}", path.display());
    }
    let structs = structs(&fs::read_to_string(&source_path).expect("module source"));
    let functions = functions(&fs::read_to_string(&source_path).expect("module source"));
    let log = table(&binding_path);
    let mut thunks = Vec::new();
    for (member, binding) in &log.members {
        let MemberBinding::Native(native) = binding else {
            continue;
        };
        let name = member.split('.').next_back().expect("member");
        let signature = functions
            .get(name)
            .unwrap_or_else(|| panic!("no signature for {member}"));
        thunks.push(thunk(
            &native.symbol,
            native.receiver,
            &native.parameters,
            native.result,
            signature,
            &structs,
            "super",
        ));
    }
    for handle in log.handles.values() {
        for symbol in [&handle.retain, &handle.release] {
            thunks.push(Thunk {
                symbol: symbol.clone(),
                params: vec![Param::Handle],
                result: Return::Status,
                target: "super",
            });
        }
    }
    let fixture = table(&fixture_path);
    let mut string_result = None;
    let mut handle_result = None;
    for (member, binding) in &fixture.members {
        let MemberBinding::Native(native) = binding else {
            continue;
        };
        let name = member.split('.').next_back().expect("member");
        let signature = match native.parameters.as_slice() {
            [AbiType::String] => vec!["STRING".to_owned()],
            other => panic!("{name} fixture parameters {other:?}"),
        };
        let thunk = thunk(
            &native.symbol,
            native.receiver,
            &native.parameters,
            native.result,
            &signature,
            &structs,
            "super::fixture",
        );
        match thunk.result {
            Return::StringOrError => string_result = Some(thunk),
            Return::HandleOrError => handle_result = Some(thunk),
            Return::Status | Return::VoidOrError => {
                panic!("{name} is not a value-or-error fixture")
            }
        }
    }
    let string_result = string_result.expect("one string|error fixture");
    let handle_result = handle_result.expect("one handle|error fixture");
    let event = structs.get("Event").expect("Event");
    let apache = structs.get("Apache").expect("Apache");
    let code = render(
        &structs,
        event,
        apache,
        &thunks,
        &string_result,
        &handle_result,
    );
    let out = Path::new(&env::var("OUT_DIR").expect("out dir")).join("log_thunks.rs");
    fs::write(out, code).expect("write thunks");
    compile_probe();
}

fn compile_probe() {
    let manifest = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("manifest"));
    let abi_source = manifest.join("../../crates/bn_abi/src/lib.rs");
    println!("cargo:rerun-if-changed={}", abi_source.display());
    println!("cargo:rerun-if-changed=abi_c/probe.c");
    println!("cargo:rerun-if-changed=../../crates/bn_abi/header_gen.rs");
    let out = PathBuf::from(env::var("OUT_DIR").expect("out dir"));
    let profile = out
        .ancestors()
        .nth(3)
        .expect("target profile directory")
        .to_path_buf();
    let published = profile.join("bn_abi.h");
    if let Err(error) = fs::copy(&published, out.join("bn_abi.h")) {
        panic!(
            "generated header missing at {} ({error}); build bn_abi first",
            published.display()
        );
    }
    let object = out.join("probe.o");
    let compiled = Command::new("clang")
        .args(["-Wall", "-Werror", "-c"])
        .arg("-I")
        .arg(&out)
        .arg(manifest.join("abi_c/probe.c"))
        .arg("-o")
        .arg(&object)
        .status()
        .expect("run clang");
    assert!(compiled.success(), "clang rejected the C probe");
    let archive_name = if cfg!(windows) {
        "bn_abi_c.lib"
    } else {
        "libbn_abi_c.a"
    };
    let archive = out.join(archive_name);
    if archive.is_file() {
        fs::remove_file(&archive).expect("replace the C archive");
    }
    let archived = Command::new("ar")
        .arg("rcs")
        .arg(&archive)
        .arg(&object)
        .status()
        .expect("run ar");
    assert!(archived.success(), "ar rejected the C probe");
    fs::copy(&archive, profile.join(archive_name)).expect("publish the C archive");
    println!("cargo:rustc-link-search=native={}", out.display());
    println!("cargo:rustc-link-lib=static=bn_abi_c");
}

fn render(
    structs: &BTreeMap<String, StructDef>,
    event: &StructDef,
    apache: &StructDef,
    thunks: &[Thunk],
    string_result: &Thunk,
    handle_result: &Thunk,
) -> String {
    let mut code = String::from("// Generated by build.rs. Do not edit.\n\n");
    for def in structs.values() {
        code.push_str(&struct_code(def));
    }
    code.push_str(&fields_fn("log_event_fields", event));
    code.push_str(&fields_fn("log_apache_fields", apache));
    for (index, thunk) in thunks.iter().enumerate() {
        let name = format!("LOG_{index}");
        code.push_str(&thunk_code(thunk, &name));
    }
    code.push_str(&thunk_code(string_result, "STRING_RESULT"));
    code.push_str(&thunk_code(handle_result, "HANDLE_RESULT"));
    code.push_str("static LOG_THUNKS: &[&Entry] = &[\n");
    for index in 0..thunks.len() {
        emit(&mut code, format_args!("    &LOG_{index},\n"));
    }
    code.push_str(
        "];\n\n\
         pub fn library_thunk(symbol: &str) -> Option<&'static Entry> {\n    \
         LOG_THUNKS.iter().copied().find(|entry| entry.symbol() == symbol)\n}\n\n\
         pub fn string_result_thunk() -> Option<&'static Entry> {\n    Some(&STRING_RESULT)\n}\n\n\
         pub fn handle_result_thunk() -> Option<&'static Entry> {\n    Some(&HANDLE_RESULT)\n}\n",
    );
    code
}

fn table(path: &Path) -> BindingTable {
    let text =
        fs::read_to_string(path).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    BindingTable::parse(&text).unwrap_or_else(|error| panic!("{}: {error:?}", path.display()))
}

fn functions(source: &str) -> BTreeMap<String, Vec<String>> {
    let mut found = BTreeMap::new();
    for line in source.lines() {
        let Some((_, rest)) = line.split_once(FUNCTION_WORD) else {
            continue;
        };
        let Some((name, after_name)) = rest.split_once('(') else {
            continue;
        };
        let Some((inside, _)) = after_name.split_once(')') else {
            panic!("unclosed parameter list: {line}");
        };
        let name = name.trim();
        let types = if inside.trim().is_empty() {
            Vec::new()
        } else {
            inside
                .split(',')
                .map(|param| {
                    param
                        .rsplit_once(TYPE_SEPARATOR)
                        .map_or(param, |(_, ty)| ty)
                        .trim()
                        .to_owned()
                })
                .collect()
        };
        found.insert(name.to_owned(), types);
    }
    found
}

fn structs(source: &str) -> BTreeMap<String, StructDef> {
    let mut found = BTreeMap::new();
    let mut current: Option<String> = None;
    let mut fields = Vec::new();
    for line in source.lines() {
        let trimmed = line.trim();
        if let Some(name) = trimmed.strip_prefix(STRUCT_WORD) {
            current = Some(name.trim().to_owned());
            fields.clear();
            continue;
        }
        if trimmed == STRUCT_END {
            let name = current.take().expect("END STRUCT");
            found.insert(
                name.clone(),
                StructDef {
                    name,
                    fields: fields.clone(),
                },
            );
            continue;
        }
        if current.is_none() || !trimmed.contains(TYPE_SEPARATOR) {
            continue;
        }
        let mut parts = trimmed.split_whitespace();
        let name = parts.next().expect("field").to_owned();
        let ty = parts.nth(1).expect("field type");
        fields.push(field(name, ty));
    }
    found
}

fn field(name: String, ty: &str) -> Field {
    let (kind, rust) = match ty {
        "STRING" => ("String", "*const c_char"),
        "INTEGER" => ("Int64", "i64"),
        other => panic!("field {name} has type {other}"),
    };
    Field { name, kind, rust }
}

fn thunk(
    symbol: &str,
    receiver: Receiver,
    parameters: &[AbiType],
    result: ResultConvention,
    signature: &[String],
    structs: &BTreeMap<String, StructDef>,
    target: &'static str,
) -> Thunk {
    assert!(
        parameters.len() == signature.len(),
        "{symbol} has {} words and {} declared parameters",
        parameters.len(),
        signature.len()
    );
    let mut params = Vec::new();
    if receiver == Receiver::Instance {
        params.push(Param::Handle);
    }
    for (abi, declared) in parameters.iter().zip(signature) {
        params.push(match abi {
            AbiType::Int64 if declared == "INTEGER" => Param::Int64,
            AbiType::String if declared == "STRING" => Param::String,
            AbiType::Handle => Param::Handle,
            AbiType::Struct => Param::Struct(
                structs
                    .get(declared)
                    .unwrap_or_else(|| panic!("{symbol} struct {declared}"))
                    .clone(),
            ),
            other => panic!("{symbol} word {other:?} declared as {declared}"),
        });
    }
    let result = match result {
        ResultConvention::VoidOrError => Return::VoidOrError,
        ResultConvention::ValueOrError(AbiType::String) => Return::StringOrError,
        ResultConvention::ValueOrError(AbiType::Handle) => Return::HandleOrError,
        other => panic!("{symbol} result {other:?}"),
    };
    Thunk {
        symbol: symbol.to_owned(),
        params,
        result,
        target,
    }
}

fn struct_code(def: &StructDef) -> String {
    let mut code = format!(
        "#[derive(Clone, Copy, Debug)]\n#[repr(C)]\npub struct Log{} {{\n",
        def.name
    );
    for field in &def.fields {
        emit(
            &mut code,
            format_args!("    pub {}: {},\n", field.name, field.rust),
        );
    }
    code.push_str("}\n\n");
    code
}

fn fields_fn(name: &str, def: &StructDef) -> String {
    let mut code = format!("pub fn {name}() -> &'static [FieldKind] {{\n    &[\n");
    for field in &def.fields {
        emit(
            &mut code,
            format_args!("        FieldKind::{},\n", field.kind),
        );
    }
    code.push_str("    ]\n}\n\n");
    code
}

fn thunk_code(thunk: &Thunk, static_name: &str) -> String {
    let params: Vec<String> = thunk.params.iter().map(param_word).collect();
    let result = match thunk.result {
        Return::Status => "ResultShape::Status",
        Return::VoidOrError => "ResultShape::VoidOrError",
        Return::StringOrError => "ResultShape::StringOrError",
        Return::HandleOrError => "ResultShape::HandleOrError",
    };
    let mut code = format!("static {static_name}_PARAMS: &[Word] = &[\n");
    for param in &params {
        emit(&mut code, format_args!("    {param},\n"));
    }
    code.push_str("];\n\n");
    emit(
        &mut code,
        format_args!(
            "#[allow(clippy::get_first, reason = \"the parameter index is generated\")]\nfn call_{}(ctx: &bn_ctx, args: &[Argument]) -> Result<Value, Failure> {{\n",
            thunk.symbol
        ),
    );
    emit(
        &mut code,
        format_args!(
            "    if args.len() != {} {{\n        return rejected();\n    }}\n",
            thunk.params.len()
        ),
    );
    let mut call_args = Vec::new();
    for (index, param) in thunk.params.iter().enumerate() {
        call_args.extend(bind_argument(&mut code, index, param));
    }
    let args = call_args.join(", ");
    let prefix = if args.is_empty() {
        String::new()
    } else {
        format!(", {args}")
    };
    let target = format!("{}::{}", thunk.target, thunk.symbol);
    match thunk.result {
        Return::Status | Return::VoidOrError => {
            emit(
                &mut code,
                format_args!("    let status = {target}(ctx{prefix});\n    done(status)\n}}\n\n"),
            );
        }
        Return::HandleOrError => {
            code.push_str("    let mut out = 0_u64;\n");
            emit(
                &mut code,
                format_args!(
                    "    let status = {target}(ctx{prefix}, &raw mut out);\n    done_handle(status, out)\n}}\n\n"
                ),
            );
        }
        Return::StringOrError => {
            code.push_str("    let mut out: *mut c_char = std::ptr::null_mut();\n");
            emit(
                &mut code,
                format_args!(
                    "    let status = {target}(ctx{prefix}, &raw mut out);\n    done_string(status, out)\n}}\n\n"
                ),
            );
        }
    }
    emit(
        &mut code,
        format_args!(
            "static {static_name}: Entry = Entry::new(\n    \"{}\",\n    true,\n    {static_name}_PARAMS,\n    {result},\n    call_{},\n);\n\n",
            thunk.symbol, thunk.symbol
        ),
    );
    code
}

fn bind_argument(code: &mut String, index: usize, param: &Param) -> Vec<String> {
    let variant = match param {
        Param::Handle => "Handle",
        Param::String => "String",
        Param::Int64 => "Int64",
        Param::Struct(_) => "Struct",
    };
    emit(
        code,
        format_args!(
            "    let Some(Argument::{variant}(word{index})) = args.get({index}).copied() else {{\n        return rejected();\n    }};\n"
        ),
    );
    let Param::Struct(def) = param else {
        return vec![format!("word{index}")];
    };
    emit(
        code,
        format_args!("    if word{index}.is_null() {{\n        return rejected();\n    }}\n"),
    );
    emit(
        code,
        format_args!(
            "    // SAFETY: the caller passed a Log{} for this parameter, and it stays alive for the call.\n    let record{index} = unsafe {{ &*word{index}.cast::<Log{}>() }};\n",
            def.name, def.name
        ),
    );
    def.fields
        .iter()
        .map(|field| format!("record{index}.{}", field.name))
        .collect()
}

fn param_word(param: &Param) -> String {
    match param {
        Param::Int64 => "Word::Int64".to_owned(),
        Param::String => "Word::String".to_owned(),
        Param::Handle => "Word::Handle".to_owned(),
        Param::Struct(def) => format!("Word::Struct(\"{}\")", def.name),
    }
}

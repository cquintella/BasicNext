// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! The Rust text of a thunk. Every path is absolute (`::bn_abi::thunk`), so
//! the file that includes the text needs no imports; it needs
//! `unsafe_code` allowed when a thunk reads a struct or calls C.

use crate::module::{FieldType, StructDef};
use crate::shape::{Callee, Param, Return, Thunk};

const THUNK: &str = "::bn_abi::thunk";

pub(crate) fn emit(code: &mut String, args: std::fmt::Arguments<'_>) {
    code.push_str(&std::fmt::format(args));
}

/// The `#[repr(C)]` struct `{prefix}{name}` a thunk reads a `STRUCT` word as.
#[must_use]
pub fn struct_code(def: &StructDef, prefix: &str) -> String {
    let mut code = format!(
        "#[derive(Clone, Copy, Debug)]\n#[repr(C)]\npub struct {prefix}{} {{\n",
        def.name
    );
    for field in &def.fields {
        let rust = match field.kind {
            FieldType::String => "*const ::std::ffi::c_char",
            FieldType::Int64 => "i64",
        };
        emit(&mut code, format_args!("    pub {}: {rust},\n", field.name));
    }
    code.push_str("}\n\n");
    code
}

/// `pub fn {name}() -> &'static [FieldKind]`: the struct's fields in order.
#[must_use]
pub fn fields_fn(name: &str, def: &StructDef) -> String {
    let mut code =
        format!("#[must_use]\npub fn {name}() -> &'static [{THUNK}::FieldKind] {{\n    &[\n");
    for field in &def.fields {
        let kind = match field.kind {
            FieldType::String => "String",
            FieldType::Int64 => "Int64",
        };
        emit(
            &mut code,
            format_args!("        {THUNK}::FieldKind::{kind},\n"),
        );
    }
    code.push_str("    ]\n}\n\n");
    code
}

/// `static {name}: &[&Entry]` over the statics named.
#[must_use]
pub fn table_code(name: &str, statics: &[String]) -> String {
    let mut code = format!("static {name}: &[&{THUNK}::Entry] = &[\n");
    for entry in statics {
        emit(&mut code, format_args!("    &{entry},\n"));
    }
    code.push_str("];\n\n");
    code
}

/// The static `{static_name}` and its call function. A struct parameter is
/// read as `{struct_prefix}{Name}`.
#[must_use]
pub fn thunk_code(thunk: &Thunk, static_name: &str, struct_prefix: &str) -> String {
    let mut code = format!("static {static_name}_PARAMS: &[{THUNK}::Word] = &[\n");
    for param in &thunk.params {
        emit(&mut code, format_args!("    {},\n", param_word(param)));
    }
    code.push_str("];\n\n");
    if thunk.callee == Callee::C {
        code.push_str(&extern_code(thunk));
    }
    emit(
        &mut code,
        format_args!(
            "#[allow(clippy::get_first, reason = \"the parameter index is generated\")]\n\
             fn call_{}(ctx: &::bn_abi::bn_ctx, args: &[{THUNK}::Argument]) -> Result<{THUNK}::Value, {THUNK}::Failure> {{\n",
            thunk.symbol
        ),
    );
    let wrong_count = if thunk.params.is_empty() {
        "!args.is_empty()".to_owned()
    } else {
        format!("args.len() != {}", thunk.params.len())
    };
    emit(
        &mut code,
        format_args!(
            "    if {wrong_count} {{\n        return {THUNK}::glue::rejected();\n    }}\n"
        ),
    );
    let mut call_args = vec!["ctx".to_owned()];
    for (index, param) in thunk.params.iter().enumerate() {
        call_args.extend(bind_argument(&mut code, index, param, struct_prefix));
    }
    code.push_str(&result_code(thunk, &mut call_args));
    code.push_str("}\n\n");
    let declaring = if thunk.declared.is_empty() {
        String::new()
    } else {
        format!(".declaring(\"{}\")", thunk.declared)
    };
    emit(
        &mut code,
        format_args!(
            "static {static_name}: {THUNK}::Entry = {THUNK}::Entry::new(\n    \"{symbol}\",\n    true,\n    {static_name}_PARAMS,\n    {THUNK}::ResultShape::{shape:?},\n    call_{symbol},\n){declaring};\n\n",
            symbol = thunk.symbol,
            shape = thunk.result,
        ),
    );
    code
}

fn param_word(param: &Param) -> String {
    match param {
        Param::Int32 => format!("{THUNK}::Word::Int32"),
        Param::Int64 => format!("{THUNK}::Word::Int64"),
        Param::Float64 => format!("{THUNK}::Word::Float64"),
        Param::Boolean => format!("{THUNK}::Word::Boolean"),
        Param::String => format!("{THUNK}::Word::String"),
        Param::Endpoint => format!("{THUNK}::Word::Endpoint"),
        Param::Cidr => format!("{THUNK}::Word::Cidr"),
        Param::Address => format!("{THUNK}::Word::Address"),
        Param::Handle => format!("{THUNK}::Word::Handle"),
        Param::Struct(def) => format!("{THUNK}::Word::Struct(\"{}\")", def.name),
        Param::Vector(element) => format!("{THUNK}::Word::Vector(\"{element}\")"),
        Param::Region(element) => format!("{THUNK}::Word::Region(\"{element}\")"),
        Param::Callback => format!("{THUNK}::Word::Callback"),
    }
}

/// The argument variant a word arrives as.
fn variant(param: &Param) -> &'static str {
    match param {
        Param::Int32 => "Int32",
        Param::Int64 => "Int64",
        Param::Float64 => "Float64",
        Param::Boolean => "Boolean",
        Param::String => "String",
        Param::Endpoint => "Endpoint",
        Param::Cidr => "Cidr",
        Param::Address => "Address",
        Param::Handle => "Handle",
        Param::Struct(_) => "Struct",
        Param::Vector(_) => "Vector",
        Param::Region(_) => "Region",
        Param::Callback => "Callback",
    }
}

/// Binds argument `index` and returns the C arguments it becomes.
fn bind_argument(
    code: &mut String,
    index: usize,
    param: &Param,
    struct_prefix: &str,
) -> Vec<String> {
    emit(
        code,
        format_args!(
            "    let Some({THUNK}::Argument::{}(word{index})) = args.get({index}).copied() else {{\n        return {THUNK}::glue::rejected();\n    }};\n",
            variant(param)
        ),
    );
    match param {
        Param::Struct(def) => {
            emit(
                code,
                format_args!(
                    "    if word{index}.is_null() {{\n        return {THUNK}::glue::rejected();\n    }}\n"
                ),
            );
            emit(
                code,
                format_args!(
                    "    // SAFETY: the caller passed a {struct_prefix}{name} for this parameter, and it stays alive for the call.\n    let record{index} = unsafe {{ &*word{index}.cast::<{struct_prefix}{name}>() }};\n",
                    name = def.name
                ),
            );
            def.fields
                .iter()
                .map(|field| format!("record{index}.{}", field.name))
                .collect()
        }
        Param::Endpoint => vec![format!("word{index}.address"), format!("word{index}.port")],
        Param::Cidr => vec![format!("word{index}.net"), format!("word{index}.prefix")],
        Param::Vector(_) => vec![
            format!("word{index}.pointer"),
            format!("word{index}.length"),
            format!("word{index}.element"),
        ],
        Param::Region(_) => vec![
            format!("word{index}.pointer.cast_mut()"),
            format!("word{index}.length"),
            format!("word{index}.element"),
        ],
        Param::Callback => vec![
            format!("word{index}.task"),
            format!("word{index}.context"),
            format!("word{index}.drop_context"),
            format!("word{index}.arguments"),
            format!("word{index}.argument_count"),
        ],
        _ => vec![format!("word{index}")],
    }
}

/// The C types of a parameter, as the `extern` block declares them.
fn c_types(param: &Param) -> Vec<&'static str> {
    match param {
        Param::Int32 | Param::Boolean => vec!["i32"],
        Param::Int64 => vec!["i64"],
        Param::Float64 => vec!["f64"],
        Param::String | Param::Address => vec!["*const ::std::ffi::c_char"],
        Param::Endpoint | Param::Cidr => vec!["*const ::std::ffi::c_char", "i32"],
        Param::Handle => vec!["u64"],
        Param::Struct(def) => def
            .fields
            .iter()
            .map(|field| match field.kind {
                FieldType::String => "*const ::std::ffi::c_char",
                FieldType::Int64 => "i64",
            })
            .collect(),
        Param::Vector(_) => vec!["*const u8", "i32", "i32"],
        Param::Region(_) => vec!["*mut u8", "i32", "i32"],
        Param::Callback => vec![
            "Option<::bn_abi::callback::BnCallbackFn>",
            "*mut ::std::ffi::c_void",
            "::bn_abi::callback::BnCallbackDropFn",
            "*const ::bn_abi::callback::BnCallbackValue",
            "u32",
        ],
    }
}

/// The out-parameter of a value-or-status result: its C type, its initial
/// value and how a [`bn_abi::thunk::Value`] is made of it.
struct Out {
    ty: &'static str,
    init: &'static str,
    value: &'static str,
}

fn out_of(result: Return) -> Option<Out> {
    let (ty, init, value) = match result {
        Return::StringOrError | Return::StringOrNaOrError => (
            "*mut ::std::ffi::c_char",
            "::std::ptr::null_mut::<::std::ffi::c_char>()",
            "String(out)",
        ),
        Return::AddressOrError => (
            "*mut ::std::ffi::c_char",
            "::std::ptr::null_mut::<::std::ffi::c_char>()",
            "Address(out)",
        ),
        Return::HandleOrError => ("u64", "0_u64", "Handle(out)"),
        Return::Int64OrError | Return::Int64OrNaOrError => ("i64", "0_i64", "Int64(out)"),
        Return::Float64OrError | Return::Float64OrNaOrError => ("f64", "0.0_f64", "Float64(out)"),
        Return::BooleanOrError | Return::BooleanOrNaOrError => {
            ("i32", "0_i32", "Boolean(::bn_abi::thunk::glue::flag(out))")
        }
        Return::Status
        | Return::Void
        | Return::VoidOrError
        | Return::ErrorOrNa
        | Return::Int32
        | Return::Int64
        | Return::Float64
        | Return::Boolean
        | Return::String
        | Return::Address
        | Return::Handle => return None,
    };
    Some(Out { ty, init, value })
}

const fn has_na_flag(result: Return) -> bool {
    matches!(
        result,
        Return::Int64OrNaOrError
            | Return::Float64OrNaOrError
            | Return::StringOrNaOrError
            | Return::BooleanOrNaOrError
    )
}

/// The C return type of the symbol.
fn return_type(result: Return) -> &'static str {
    match result {
        Return::Void => "()",
        Return::Int64 => "i64",
        Return::Float64 => "f64",
        Return::String | Return::Address => "*mut ::std::ffi::c_char",
        Return::Handle => "u64",
        Return::Status
        | Return::VoidOrError
        | Return::ErrorOrNa
        | Return::Int32
        | Return::Boolean
        | Return::StringOrError
        | Return::AddressOrError
        | Return::HandleOrError
        | Return::Int64OrError
        | Return::Float64OrError
        | Return::BooleanOrError
        | Return::Int64OrNaOrError
        | Return::Float64OrNaOrError
        | Return::StringOrNaOrError
        | Return::BooleanOrNaOrError => "i32",
    }
}

/// The C parameter types of `thunk`'s symbol, the context typed as
/// `ctx_type` first, and its return clause (empty for `void`).
fn c_signature(thunk: &Thunk, ctx_type: &str) -> (Vec<String>, String) {
    let cb_prefix = ctx_type
        .strip_suffix("::bn_ctx")
        .filter(|prefix| *prefix != "::bn_abi")
        .unwrap_or("::bn_abi::callback");
    let mut params = vec![format!("*const {ctx_type}")];
    for param in &thunk.params {
        if matches!(param, Param::Callback) {
            params.push(format!("Option<{cb_prefix}::BnCallbackFn>"));
            params.push("*mut ::std::ffi::c_void".to_owned());
            params.push(format!("{cb_prefix}::BnCallbackDropFn"));
            params.push(format!("*const {cb_prefix}::BnCallbackValue"));
            params.push("u32".to_owned());
        } else {
            params.extend(c_types(param).into_iter().map(str::to_owned));
        }
    }
    if let Some(out) = out_of(thunk.result) {
        params.push(format!("*mut {}", out.ty));
    }
    if has_na_flag(thunk.result) {
        params.push("*mut u8".to_owned());
    }
    let ret = match return_type(thunk.result) {
        "()" => String::new(),
        ty => format!(" -> {ty}"),
    };
    (params, ret)
}

fn extern_code(thunk: &Thunk) -> String {
    let (types, ret) = c_signature(thunk, "::bn_abi::bn_ctx");
    let words = thunk
        .params
        .iter()
        .map(|param| c_types(param).len())
        .sum::<usize>();
    let names = std::iter::once("ctx".to_owned())
        .chain((0..words).map(|index| format!("a{index}")))
        .chain(out_of(thunk.result).map(|_| "out".to_owned()))
        .chain(has_na_flag(thunk.result).then(|| "na".to_owned()));
    let params = names
        .zip(&types)
        .map(|(name, ty)| format!("{name}: {ty}"))
        .collect::<Vec<_>>();
    format!(
        "unsafe extern \"C\" {{\n    fn {}({}){ret};\n}}\n\n",
        thunk.symbol,
        params.join(", ")
    )
}

/// A compile-time assertion that the Rust export `{path}::{symbol}` has the
/// C signature `thunk` calls, the context typed as `ctx_type`: a provider
/// whose export drifted from its descriptor fails to build.
#[must_use]
pub fn signature_check(thunk: &Thunk, ctx_type: &str, path: &str) -> String {
    let (types, ret) = c_signature(thunk, ctx_type);
    format!(
        "const _: unsafe extern \"C\" fn({}){ret} = {path}::{};\n",
        types.join(", "),
        thunk.symbol
    )
}

/// The call and the conversion of its result, ending the thunk body.
fn result_code(thunk: &Thunk, call_args: &mut Vec<String>) -> String {
    let mut code = String::new();
    let out = out_of(thunk.result);
    if let Some(out) = &out {
        emit(&mut code, format_args!("    let mut out = {};\n", out.init));
        call_args.push("&raw mut out".to_owned());
    }
    if has_na_flag(thunk.result) {
        code.push_str("    let mut na = 0_u8;\n");
        call_args.push("&raw mut na".to_owned());
    }
    let call = match &thunk.callee {
        Callee::Rust(path) => format!("{path}::{}({})", thunk.symbol, call_args.join(", ")),
        Callee::C => {
            code.push_str(
                "    // SAFETY: the symbol is declared above with the descriptor's C signature; every pointer is valid for the call.\n",
            );
            format!("unsafe {{ {}({}) }}", thunk.symbol, call_args.join(", "))
        }
    };
    let value = |text: &str| format!("{THUNK}::Value::{text}");
    let tail = match thunk.result {
        Return::Status | Return::VoidOrError => {
            format!("    let status = {call};\n    {THUNK}::glue::done(status)\n")
        }
        Return::ErrorOrNa => {
            format!("    let status = {call};\n    {THUNK}::glue::done_error_or_na(status)\n")
        }
        Return::Void => format!("    {call};\n    Ok({THUNK}::Value::None)\n"),
        Return::Int32 => format!(
            "    let result = {call};\n    Ok({})\n",
            value("Int64(i64::from(result))")
        ),
        Return::Int64 => format!(
            "    let result = {call};\n    Ok({})\n",
            value("Int64(result)")
        ),
        Return::Float64 => format!(
            "    let result = {call};\n    Ok({})\n",
            value("Float64(result)")
        ),
        Return::Boolean => format!(
            "    let result = {call};\n    Ok({})\n",
            value("Boolean(::bn_abi::thunk::glue::flag(result))")
        ),
        Return::String => format!(
            "    let result = {call};\n    Ok({})\n",
            value("String(result)")
        ),
        Return::Address => format!(
            "    let result = {call};\n    Ok({})\n",
            value("Address(result)")
        ),
        Return::Handle => format!(
            "    let result = {call};\n    Ok({})\n",
            value("Handle(result)")
        ),
        Return::Int64OrNaOrError
        | Return::Float64OrNaOrError
        | Return::StringOrNaOrError
        | Return::BooleanOrNaOrError => format!(
            "    let status = {call};\n    {THUNK}::glue::done_na_or_error(status, na, {})\n",
            value(out.as_ref().map_or("None", |out| out.value))
        ),
        Return::StringOrError
        | Return::AddressOrError
        | Return::HandleOrError
        | Return::Int64OrError
        | Return::Float64OrError
        | Return::BooleanOrError => format!(
            "    let status = {call};\n    {THUNK}::glue::done_with(status, {})\n",
            value(out.as_ref().map_or("None", |out| out.value))
        ),
    };
    code.push_str(&tail);
    code
}

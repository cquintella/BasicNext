// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

// `PRINT` statements: stream locking, the text of floats by BN type, and
// printing `T OR Error` and sentinel alternatives.
#![allow(clippy::wildcard_imports, clippy::too_many_lines)]
use super::*;
use crate::ir::{CastOp, ICmpCond, InstSink as _, LlvmInst as I, LlvmOperand as O, LlvmType as T};
use crate::ir::{LlvmInst, LlvmOperand, LlvmType};
use crate::layout::handle_result_ty;
use emission2::union_ty;
use general_alternative::{extract, layout, tag};

/// The stream code `bn_rt_print_begin` takes for a `PRINT` line.
const LINE_TO_STANDARD_OUTPUT: i64 = 0;
/// The stream code `bn_rt_print_begin` takes for an `EPRINT` line.
const LINE_TO_STANDARD_ERROR: i64 = 1;

/// Starts the type name of every value of `HOST.FileSystem`.
const FILE_SYSTEM_PREFIX: &str = "FS.";
const TASK: &str = "Task";

/// The `bn_rt` helper that adds a value to the open print line as the
/// `printf` `format` global (`%s`, `%lld`, `%llu`) wrote it.
fn print_helper(format: &str) -> &'static str {
    match format {
        ".bn_fmt_int" => "bn_rt_print_int",
        ".bn_fmt_uint" => "bn_rt_print_uint",
        _ => "bn_rt_print_cstr",
    }
}

/// Adds `value`, written as `format`, to the open print line.
fn print_text(
    text: &mut crate::ir::LlvmModule,
    _dest: Option<String>,
    format: &str,
    value: (T, O),
) {
    text.emit(I::call(T::Void, print_helper(format), vec![value]));
}

/// Adds one byte to the open print line.
fn print_byte(text: &mut crate::ir::LlvmModule, _dest: String, byte: i64) {
    text.emit(I::call(
        T::Void,
        "bn_rt_print_byte",
        vec![(T::I32, O::int(byte))],
    ));
}

fn br(text: &mut crate::ir::LlvmModule, dest: String) {
    text.emit(I::Br { dest });
}

fn cond_br(text: &mut crate::ir::LlvmModule, cond: O, yes: String, no: String) {
    text.emit(I::CondBr {
        cond,
        true_dest: yes,
        false_dest: no,
    });
}

pub(crate) fn lower_print_emission(
    text: &mut crate::ir::LlvmModule,
    instruction: &Instruction,
    analysis: &LoweringAnalysis<'_>,
    block_id: BlockId,
    state: &mut EmissionState,
) -> bool {
    let Instruction::Print {
        values: printed,
        stream: target,
        ..
    } = instruction
    else {
        return false;
    };
    let stdout = format!("stdout{}", state.print_count);
    let (lock, unlock) = crate::platform_stdio::stdout_lock_functions();
    let stream = |text: &mut crate::ir::LlvmModule, function: &str| {
        let args = vec![(T::Ptr, O::reg(&stdout))];
        text.emit(I::call(T::Void, function, args));
    };
    text.assign(&stdout, crate::platform_stdio::stdout_stream());
    if state.synchronize_prints {
        stream(text, lock);
    }
    // The line is rendered by `bn_rt` and written whole at its end: to the
    // task's output in a task, else to standard output or, for `EPRINT`,
    // to standard error after standard output is flushed (console.md).
    let line_stream = match target {
        bn_ir::OutputStream::Standard => LINE_TO_STANDARD_OUTPUT,
        bn_ir::OutputStream::Error => LINE_TO_STANDARD_ERROR,
    };
    text.emit(I::call(
        T::Void,
        "bn_rt_print_begin",
        vec![(T::I32, O::int(line_stream))],
    ));
    for (index, value) in printed.iter().enumerate() {
        if index > 0 {
            print_byte(text, format!("separator{}", state.print_count), 32);
            state.print_count += 1;
        }
        lower_print_value(
            text,
            analysis.module,
            *value,
            analysis
                .values
                .get(value)
                .expect("validated printable type"),
            state,
        );
    }
    print_byte(text, format!("newline{}", state.print_count), 10);
    state.print_count += 1;
    let status = format!("printrc{}", state.print_count);
    let failed = format!("printfail{}", state.print_count);
    state.print_count += 1;
    text.assign(
        &status,
        I::call(T::I32, "bn_rt_print_end", vec![(T::Ptr, O::reg(&stdout))]),
    );
    if state.synchronize_prints {
        stream(text, unlock);
    }
    // A line that was not written stops the program (console.md).
    text.assign(
        &failed,
        I::icmp(ICmpCond::Ne, T::I32, O::reg(&status), O::int(0)),
    );
    let ok = take_continuation(block_id, state);
    emit_failure_trap(
        text,
        block_id,
        state,
        &O::reg(&failed),
        ok,
        &[bn_diag::DiagId::OUTPUT_ERROR],
    );
    true
}

/// Floats reach `bn_rt` widened to `double`; the symbol keeps the BN type so
/// the text round-trips to it (console.md).
pub(crate) const fn float_print_symbol(kind: FloatType) -> &'static str {
    match kind {
        FloatType::Float32 => "bn_rt_print_float32",
        FloatType::Float64 => "bn_rt_print_float",
    }
}

pub(crate) fn lower_print_language_error_union(
    text: &mut crate::ir::LlvmModule,
    value: ValueId,
    integer_value: bool,
    void_value: bool,
    sentinel: Option<Sentinel>,
    scalar: Option<&Type>,
    state: &mut EmissionState,
) {
    let count = state.print_count;
    let r = |name: &str| O::reg(format!("union{name}{count}"));
    let label = |name: &str| format!("union{name}{count}");
    let union = handle_result_ty();
    let own = O::reg(format!("v{}", value.0));
    for (index, name) in ["error", "message", "payload"].into_iter().enumerate() {
        text.assign(label(name), I::extract(union.clone(), own.clone(), index));
    }
    cond_br(text, r("error"), label("err"), label("value"));
    state.control_flow.label(text, label("err"));
    let args = vec![(T::I64, r("payload")), (T::Ptr, r("message"))];
    text.emit(I::call(T::Void, "bn_rt_error_print", args));
    br(text, label("join"));
    state.control_flow.label(text, label("value"));
    if let Some(sentinel) = sentinel {
        text.assign(
            label("naptr"),
            I::select(
                O::bool(true),
                T::Ptr,
                sentinel.pointer(),
                sentinel.pointer(),
            ),
        );
        let is_na = I::icmp(ICmpCond::Eq, T::Ptr, r("message"), r("naptr"));
        text.assign(label("isna"), is_na);
        cond_br(text, r("isna"), label("na"), label("present"));
        state.control_flow.label(text, label("na"));
        print_text(text, None, ".bn_fmt_str", (T::Ptr, r("naptr")));
        br(text, label("join"));
        state.control_flow.label(text, label("present"));
    }
    if let Some(Type::Float(kind)) = scalar {
        let float = I::cast(CastOp::BitCast, T::I64, r("payload"), T::Double);
        text.assign(label("float"), float);
        let args = vec![(T::Double, r("float"))];
        text.emit(I::call(T::Void, float_print_symbol(*kind), args));
    } else if matches!(scalar, Some(Type::Boolean)) {
        let flag = I::icmp(ICmpCond::Ne, T::I64, r("payload"), O::int(0));
        text.assign(label("bool"), flag);
        let words = I::select(
            r("bool"),
            T::Ptr,
            crate::layout::string_payload(".bn_true"),
            crate::layout::string_payload(".bn_false"),
        );
        text.assign(label("boolstr"), words);
        print_text(text, None, ".bn_fmt_str", (T::Ptr, r("boolstr")));
    } else if integer_value || matches!(scalar, Some(Type::Integer(_))) {
        print_text(
            text,
            Some(label("intprint")),
            ".bn_fmt_int",
            (T::I64, r("payload")),
        );
    } else if void_value {
        let null = (T::Ptr, O::global(".bn_null"));
        print_text(text, Some(label("nullprint")), ".bn_fmt_str", null);
    } else {
        print_text(
            text,
            Some(label("strprint")),
            ".bn_fmt_str",
            (T::Ptr, r("message")),
        );
    }
    br(text, label("join"));
    state.control_flow.label(text, label("join"));
    state.print_count += 1;
}

/// The type name `PRINT` writes for a file, a `HOST.Net` value or a `Task`
/// (0.7.md, "Values and copies"); `None` for any other type.
fn opaque_value_name(ty: &Type) -> Option<&str> {
    let Type::Named(name) = ty else {
        return None;
    };
    let is_opaque = name.starts_with(bn_catalog::text("llvm", "msg.host_net"))
        || name.starts_with(FILE_SYSTEM_PREFIX)
        || name == TASK;
    is_opaque.then_some(name.as_str())
}

/// `PRINT` of a HOST value `OR Error` (`FS.File OR Error`, `HOST.Net.Endpoint OR
/// Error`): the `Error`, or the value's type name as the interpreter prints it.
/// False for any other type.
pub(crate) fn lower_print_handle_error_union(
    text: &mut crate::ir::LlvmModule,
    value: ValueId,
    ty: &Type,
    state: &mut EmissionState,
) -> bool {
    let Type::Alternative(alternatives) = ty else {
        return false;
    };
    let [first, second] = alternatives.as_slice() else {
        return false;
    };
    let name = match (first, second) {
        (Type::Named(name), other) | (other, Type::Named(name))
            if is_error_type(other) && name != "Error" && name != "VOID" =>
        {
            name
        }
        _ => return false,
    };
    let Some(union) = llvm_type(ty) else {
        return false;
    };
    let carries_code = union == handle_result_ty();
    if !carries_code
        && !crate::layout::is_one_of(
            &union,
            &[
                crate::layout::status_pointer_ty(),
                crate::layout::status_endpoint_ty(),
            ],
        )
    {
        return false;
    }
    let count = state.print_count;
    let r = |name: &str| O::reg(format!("handle{name}{count}"));
    let label = |name: &str| format!("handle{name}{count}");
    let own = O::reg(format!("v{}", value.0));
    for (index, name) in ["error", "ptr"].into_iter().enumerate() {
        text.assign(label(name), I::extract(union.clone(), own.clone(), index));
    }
    if carries_code {
        text.assign(label("code"), I::extract(union, own, 2));
    }
    cond_br(text, r("error"), label("err"), label("ok"));
    state.control_flow.label(text, label("err"));
    if !carries_code {
        // The error record holds the code.
        let code = I::call(T::I64, "bn_rt_error_code", vec![(T::Ptr, r("ptr"))]);
        text.assign(label("code"), code);
    }
    let args = vec![(T::I64, r("code")), (T::Ptr, r("ptr"))];
    text.emit(I::call(T::Void, "bn_rt_error_print", args));
    br(text, label("join"));
    state.control_flow.label(text, label("ok"));
    let type_name = (T::Ptr, O::global(type_name_global(name)));
    print_text(text, Some(label("name")), ".bn_fmt_str", type_name);
    br(text, label("join"));
    state.control_flow.label(text, label("join"));
    state.print_count += 1;
    true
}

/// Prints a `HOST.Net` value in an `OR NULL` status aggregate: `NULL` when
/// field 0 is true, otherwise the value's type name.
pub(crate) fn lower_print_handle_null_union(
    text: &mut crate::ir::LlvmModule,
    value: ValueId,
    ty: &Type,
    state: &mut EmissionState,
) -> bool {
    let Type::Alternative(alternatives) = ty else {
        return false;
    };
    let [first, second] = alternatives.as_slice() else {
        return false;
    };
    let name = match (first, second) {
        (Type::Named(name), Type::Null) | (Type::Null, Type::Named(name))
            if name != "Error" && name != "VOID" =>
        {
            name
        }
        _ => return false,
    };
    let Some(union) = llvm_type(ty) else {
        return false;
    };
    if !crate::layout::is_one_of(
        &union,
        &[
            handle_result_ty(),
            crate::layout::status_pointer_ty(),
            crate::layout::status_endpoint_ty(),
        ],
    ) {
        return false;
    }
    let count = state.print_count;
    let is_null = format!("handlenull{count}");
    text.assign(
        &is_null,
        I::extract(union, O::reg(format!("v{}", value.0)), 0),
    );
    let selected = format!("handlenullstr{count}");
    text.assign(
        &selected,
        I::select(
            O::reg(is_null),
            T::Ptr,
            O::global(".bn_null"),
            O::global(type_name_global(name)),
        ),
    );
    print_text(
        text,
        Some(format!("handlenullprint{count}")),
        ".bn_fmt_str",
        (T::Ptr, O::reg(selected)),
    );
    state.print_count += 1;
    true
}

/// The global holding `name` as a C string, defined at the end of the module
/// by [`define_type_name_globals`]: the symbol carries the name in hex.
pub(crate) fn type_name_global(name: &str) -> String {
    let hex = name.bytes().fold(String::new(), |mut hex, byte| {
        let _ = write!(hex, "{byte:02x}");
        hex
    });
    format!("@.bn_typename_{hex}")
}

/// The C string of an object's runtime class: the pointer in the object
/// header (`@.bn_cls_*`) points at the descriptor's class name.
fn object_class_pointer(
    text: &mut crate::ir::LlvmModule,
    object: LlvmOperand,
    count: usize,
) -> LlvmOperand {
    let name = format!("objclass{count}");
    text.assign(&name, LlvmInst::load(LlvmType::Ptr, object));
    LlvmOperand::reg(name)
}

/// Prints the runtime class of `object`, or `static_label` when the value has
/// no runtime class (a `STRUCT`, placeholder or masked secret class).
fn print_object_class(
    text: &mut crate::ir::LlvmModule,
    object: LlvmOperand,
    count: usize,
    static_label: Option<&str>,
    dest: String,
) {
    let args = if let Some(label) = static_label {
        let name_sym = print_emission::type_name_global(label);
        vec![
            (LlvmType::Ptr, LlvmOperand::global(".bn_fmt_str")),
            (LlvmType::Ptr, LlvmOperand::global(&name_sym)),
        ]
    } else {
        let target = object_class_pointer(text, object, count);
        vec![
            (LlvmType::Ptr, LlvmOperand::global(".bn_fmt_str")),
            (LlvmType::Ptr, target),
        ]
    };
    print_text_call(text, dest, args);
}

/// Defines every `@.bn_typename_<hex>` the module references.
pub(crate) fn define_type_name_globals(text: &mut crate::ir::LlvmModule) {
    let names: std::collections::BTreeSet<String> = (text.referenced_globals().iter())
        .filter_map(|name| name.strip_prefix(".bn_typename_"))
        .map(|rest| rest.chars().take_while(char::is_ascii_hexdigit).collect())
        .collect();
    for hex in names {
        let bytes: Vec<u8> = (0..hex.len())
            .step_by(2)
            .filter_map(|at| u8::from_str_radix(&hex[at..at + 2], 16).ok())
            .collect();
        let name = format!(".bn_typename_{hex}");
        let global = crate::ir::LlvmGlobal::text(name, &String::from_utf8_lossy(&bytes), true);
        text.global(global);
    }
}

/// Adds `args[1]` to the open print line as the format global `args[0]`
/// names (see [`print_text`]).
fn print_text_call(
    text: &mut crate::ir::LlvmModule,
    dest: String,
    args: Vec<(LlvmType, LlvmOperand)>,
) {
    let mut args = args.into_iter();
    let parts = (args.next(), args.next());
    debug_assert!(
        matches!(parts, (Some((_, LlvmOperand::Global(_))), Some(_))),
        "{parts:?}"
    );
    if let (Some((_, LlvmOperand::Global(format))), Some(value)) = parts {
        print_text(text, Some(dest), &format, value);
    }
}

pub(crate) fn lower_print_value(
    text: &mut crate::ir::LlvmModule,
    module: &Module,
    value: ValueId,
    ty: &Type,
    state: &mut EmissionState,
) {
    let reg = LlvmOperand::reg;
    let own = reg(format!("v{}", value.0));
    let global = LlvmOperand::global;
    if let Some(members) = general_alternative(ty) {
        emit_print(text, module, value, members, state);
        return;
    }
    if *ty == Type::Null {
        let args = vec![
            (LlvmType::Ptr, global(".bn_fmt_str")),
            (LlvmType::Ptr, global(".bn_null")),
        ];
        print_text_call(text, format!("print{}", state.print_count), args);
        state.print_count += 1;
        return;
    }
    if let Type::Alternative(alternatives) = ty
        && (integer_or_error(alternatives)
            || float_or_error(alternatives)
            || boolean_or_error(alternatives)
            || string_or_error(alternatives)
            || void_or_error(alternatives)
            || string_na_or_error(alternatives)
            || string_eof_or_error(alternatives)
            || integer_eof_or_error(alternatives)
            || scalar_na_or_error(alternatives))
    {
        lower_print_language_error_union(
            text,
            value,
            integer_or_error(alternatives) || integer_eof_or_error(alternatives),
            void_or_error(alternatives),
            Sentinel::of(alternatives),
            if float_or_error(alternatives)
                || boolean_or_error(alternatives)
                || string_na_or_error(alternatives)
                || string_eof_or_error(alternatives)
                || scalar_na_or_error(alternatives)
            {
                alternatives.iter().find(|ty| {
                    matches!(
                        ty,
                        Type::Integer(_) | Type::Float(_) | Type::Boolean | Type::String
                    )
                })
            } else {
                None
            },
            state,
        );
        return;
    }
    if lower_print_handle_error_union(text, value, ty, state)
        || lower_print_handle_null_union(text, value, ty, state)
    {
        return;
    }
    let union = union_ty();
    if is_error_type(ty) && llvm_type(ty) == Some(crate::layout::handle_result_ty()) {
        // An `Error` (a narrowed union too): its pointer is the runtime
        // record, not text; print it as the unions do.
        let count = state.print_count;
        text.assign(
            format!("errprintptr{count}"),
            LlvmInst::extract(union.clone(), own.clone(), 1),
        );
        text.assign(
            format!("errprintcode{count}"),
            LlvmInst::extract(union, own, 2),
        );
        let args = vec![
            (LlvmType::I64, reg(format!("errprintcode{count}"))),
            (LlvmType::Ptr, reg(format!("errprintptr{count}"))),
        ];
        text.emit(LlvmInst::call(LlvmType::Void, "bn_rt_error_print", args));
        return;
    }
    if let Type::Vector {
        element,
        dimensions,
    } = ty
        && !dimensions.is_empty()
    {
        lower_print_vector(text, module, value, element, dimensions, state);
        return;
    }
    for (name, runtime) in [("DATE", "bn_rt_print_date"), ("TIME", "bn_rt_print_time")] {
        if matches!(ty, Type::Named(named) if named == name) {
            text.emit(LlvmInst::call(
                LlvmType::Void,
                runtime,
                vec![(LlvmType::I32, own)],
            ));
            return;
        }
    }
    if let Some(name) = opaque_value_name(ty) {
        let args = vec![
            (LlvmType::Ptr, global(".bn_fmt_str")),
            (LlvmType::Ptr, global(&type_name_global(name))),
        ];
        print_text_call(text, format!("print{}", state.print_count), args);
        state.print_count += 1;
        return;
    }
    if llvm_type(ty) == Some(crate::layout::handle_result_ty()) {
        let count = state.print_count;
        text.assign(format!("netprint{count}"), LlvmInst::extract(union, own, 1));
        let args = vec![
            (LlvmType::Ptr, global(".bn_fmt_str")),
            (LlvmType::Ptr, reg(format!("netprint{count}"))),
        ];
        print_text_call(text, format!("print{count}"), args);
        state.print_count += 1;
        return;
    }
    if llvm_type(ty) == Some(crate::layout::optional_float_ty()) {
        let count = state.print_count;
        let optional = LlvmType::struct_of([LlvmType::I1, LlvmType::Double]);
        text.assign(
            format!("optisna{count}"),
            LlvmInst::extract(optional.clone(), own.clone(), 0),
        );
        text.assign(
            format!("optval{count}"),
            LlvmInst::extract(optional, own, 1),
        );
        text.emit(LlvmInst::CondBr {
            cond: reg(format!("optisna{count}")),
            true_dest: format!("optna{count}"),
            false_dest: format!("optnum{count}"),
        });
        state.control_flow.label(text, format!("optna{count}"));
        let args = vec![
            (LlvmType::Ptr, global(".bn_fmt_str")),
            (LlvmType::Ptr, crate::layout::string_payload(".bn_na")),
        ];
        print_text_call(text, format!("optnaprint{count}"), args);
        text.emit(LlvmInst::Br {
            dest: format!("optjoin{count}"),
        });
        state.control_flow.label(text, format!("optnum{count}"));
        let args = vec![(LlvmType::Double, reg(format!("optval{count}")))];
        text.emit(LlvmInst::call(LlvmType::Void, "bn_rt_print_float", args));
        text.emit(LlvmInst::Br {
            dest: format!("optjoin{count}"),
        });
        state.control_flow.label(text, format!("optjoin{count}"));
        return;
    }
    if let Type::Alternative(alternatives) = ty
        && alternatives.len() == 2
        && alternatives.contains(&Type::Null)
        && let Some(name) = alternatives.iter().find_map(|item| match item {
            Type::Named(name) => Some(name.as_str()),
            Type::ImportedNamed { name, .. } => Some(name.as_str()),
            _ => None,
        })
    {
        let short_name = name.rsplit('.').next().unwrap_or(name);
        let static_label = if matches!(short_name, "Secret" | "SecretKey" | "PrivateKey") {
            Some("***")
        } else if alternatives.iter().any(|item| is_struct_type(module, item)) {
            Some(short_name)
        } else {
            None
        };
        let count = state.print_count;
        let is_null = format!("printnullcond{count}");
        text.assign(
            &is_null,
            LlvmInst::icmp(
                crate::ir::ICmpCond::Eq,
                LlvmType::Ptr,
                own.clone(),
                LlvmOperand::null(),
            ),
        );
        let null_label = format!("printnull{count}");
        let object_label = format!("printobject{count}");
        let join_label = format!("printjoin{count}");
        text.emit(LlvmInst::CondBr {
            cond: LlvmOperand::reg(&is_null),
            true_dest: null_label.clone(),
            false_dest: object_label.clone(),
        });
        state.control_flow.label(text, null_label.clone());
        let args = vec![
            (LlvmType::Ptr, global(".bn_fmt_str")),
            (LlvmType::Ptr, global(".bn_null")),
        ];
        print_text_call(text, null_label, args);
        text.emit(LlvmInst::Br {
            dest: join_label.clone(),
        });
        state.control_flow.label(text, object_label.clone());
        print_object_class(text, own.clone(), count, static_label, object_label);
        text.emit(LlvmInst::Br {
            dest: join_label.clone(),
        });
        state.control_flow.label(text, join_label);
        state.print_count += 1;
        return;
    }
    if let Type::Named(name) = ty
        && !matches!(
            name.as_str(),
            "DATE" | "TIME" | "TIMEZONE" | "Error" | "VOID"
        )
        && !name.starts_with(bn_catalog::text("llvm", "msg.host_net"))
        && !name.starts_with("FS.")
        && llvm_type(ty) == Some(LlvmType::Ptr)
    {
        let short_name = name.rsplit('.').next().unwrap_or(name.as_str());
        let count = state.print_count;
        let static_label = if matches!(short_name, "Secret" | "SecretKey" | "PrivateKey") {
            Some("***")
        } else if is_struct_type(module, ty) {
            Some(short_name)
        } else {
            None
        };
        print_object_class(
            text,
            own.clone(),
            count,
            static_label,
            format!("print{count}"),
        );
        state.print_count += 1;
        return;
    }
    if let Type::ImportedNamed { name, .. } = ty
        && !matches!(
            name.as_str(),
            "Address"
                | "PingReply"
                | "Error"
                | "Addresses"
                | "Endpoint"
                | "TCPStream"
                | "TCPListener"
                | "UDPSocket"
                | "UDPPacket"
        )
        && llvm_type(ty) == Some(LlvmType::Ptr)
    {
        let short_name = name.rsplit('.').next().unwrap_or(name.as_str());
        let count = state.print_count;
        let static_label = if matches!(short_name, "Secret" | "SecretKey" | "PrivateKey") {
            Some("***")
        } else if is_struct_type(module, ty) {
            Some(short_name)
        } else {
            None
        };
        print_object_class(
            text,
            own.clone(),
            count,
            static_label,
            format!("print{count}"),
        );
        state.print_count += 1;
        return;
    }
    if matches!(ty, Type::Pointer { .. }) {
        let name_sym = print_emission::type_name_global("POINTER");
        let count = state.print_count;
        let args = vec![
            (LlvmType::Ptr, global(".bn_fmt_str")),
            (LlvmType::Ptr, global(&name_sym)),
        ];
        print_text_call(text, format!("print{count}"), args);
        state.print_count += 1;
        return;
    }
    if *ty == Type::String || matches!(ty, Type::Named(name) if name == "TIMEZONE") {
        // The header length is authoritative; printf would stop at U+0000.
        text.emit(LlvmInst::call(
            LlvmType::Void,
            "bn_rt_print_str",
            vec![
                (LlvmType::Ptr, own.clone()),
                (LlvmType::I64, LlvmOperand::int(-1)),
            ],
        ));
        state.print_count += 1;
        return;
    }
    let count = state.print_count;
    let print = format!("print{count}");
    match llvm_type(ty).expect("validated print type") {
        LlvmType::I1 => {
            let text_of = LlvmInst::select(
                own,
                LlvmType::Ptr,
                crate::layout::string_payload(".bn_true"),
                crate::layout::string_payload(".bn_false"),
            );
            text.assign(format!("bool{count}"), text_of);
            let args = vec![
                (LlvmType::Ptr, global(".bn_fmt_str")),
                (LlvmType::Ptr, reg(format!("bool{count}"))),
            ];
            print_text_call(text, print, args);
        }
        width @ (LlvmType::I8 | LlvmType::I16 | LlvmType::I32) => {
            let opcode = if is_unsigned(ty) {
                CastOp::ZExt
            } else {
                CastOp::SExt
            };
            let wide = LlvmInst::cast(opcode, width, own, LlvmType::I64);
            text.assign(format!("printint{count}"), wide);
            let args = vec![
                (LlvmType::Ptr, global(".bn_fmt_int")),
                (LlvmType::I64, reg(format!("printint{count}"))),
            ];
            print_text_call(text, print, args);
        }
        LlvmType::I64 => {
            let fmt = if is_unsigned(ty) {
                ".bn_fmt_uint"
            } else {
                ".bn_fmt_int"
            };
            print_text_call(
                text,
                print,
                vec![(LlvmType::Ptr, global(fmt)), (LlvmType::I64, own)],
            );
        }
        LlvmType::Float => {
            let wide = LlvmInst::cast(CastOp::FPExt, LlvmType::Float, own, LlvmType::Double);
            text.assign(format!("printfloat{count}"), wide);
            let args = vec![(LlvmType::Double, reg(format!("printfloat{count}")))];
            text.emit(LlvmInst::call(LlvmType::Void, "bn_rt_print_float32", args));
        }
        LlvmType::Double => {
            text.emit(LlvmInst::call(
                LlvmType::Void,
                "bn_rt_print_float",
                vec![(LlvmType::Double, own)],
            ));
        }
        LlvmType::Ptr => {
            print_text_call(
                text,
                print,
                vec![(LlvmType::Ptr, global(".bn_fmt_str")), (LlvmType::Ptr, own)],
            );
        }
        _ => unreachable!("validated printable LLVM type"),
    }
    state.print_count += 1;
}

fn lower_print_vector(
    text: &mut crate::ir::LlvmModule,
    module: &Module,
    value: ValueId,
    element: &Type,
    dimensions: &[u64],
    state: &mut EmissionState,
) {
    let reg = LlvmOperand::reg;
    let vector = state.print_count;
    print_byte(text, format!("vecopen{vector}"), 91);
    let fat = crate::layout::vector_ty();
    let source = reg(format!("v{}", value.0));
    text.assign(
        format!("vecprintdata{vector}"),
        LlvmInst::extract(fat.clone(), source.clone(), 0),
    );
    text.assign(
        format!("vecprintlen32_{vector}"),
        LlvmInst::extract(fat, source, 1),
    );
    text.assign(
        format!("vecprintlen{vector}"),
        LlvmInst::cast(
            CastOp::ZExt,
            LlvmType::I32,
            reg(format!("vecprintlen32_{vector}")),
            LlvmType::I64,
        ),
    );
    let item_ty = if dimensions.len() > 1 {
        Type::Vector {
            element: Box::new(element.clone()),
            dimensions: dimensions[1..].to_vec(),
        }
    } else {
        element.clone()
    };
    let item_llvm = llvm_type(&item_ty).expect("validated printable vector element type");
    state.print_count += 1;
    let tag = format!("vecprintloop{vector}");
    let length = reg(format!("vecprintlen{vector}"));
    crate::counted_loop::emit_loop_to(text, state, &tag, &length, |text, state, at| {
        let item = state.print_count;
        let (first, next, own) = (
            format!("vecfirst{item}"),
            format!("vecnext{item}"),
            format!("vecown{item}"),
        );
        text.assign(
            &first,
            LlvmInst::icmp(ICmpCond::Eq, LlvmType::I64, at.clone(), LlvmOperand::int(0)),
        );
        cond_br(text, reg(first), own.clone(), next.clone());
        state.control_flow.label(text, next);
        print_byte(text, format!("veccomma{item}"), 44);
        print_byte(text, format!("vecspace{item}"), 32);
        br(text, own.clone());
        state.control_flow.label(text, own);
        let at = vec![(LlvmType::I64, at.clone())];
        text.assign(
            format!("vecitemptr{item}"),
            LlvmInst::gep(item_llvm.clone(), reg(format!("vecprintdata{vector}")), at),
        );
        let held = state.fresh_value();
        text.assign(
            format!("v{}", held.0),
            LlvmInst::load(item_llvm.clone(), reg(format!("vecitemptr{item}"))),
        );
        state.print_count += 1;
        lower_print_value(text, module, held, &item_ty, state);
    });
    let close = state.print_count;
    print_byte(text, format!("vecclose{close}"), 93);
    state.print_count += 1;
}

/// `PRINT` of a general alternative: one branch per member, each printing
/// the member as `PRINT` prints a value of that type.
pub(crate) fn emit_print(
    text: &mut crate::ir::LlvmModule,
    module: &Module,
    value: ValueId,
    members: &[Type],
    state: &mut EmissionState,
) {
    let n = state.continuation_count;
    state.continuation_count += 1;
    let label = |suffix: &str| format!("genprint{n}_{suffix}");
    text.assign(
        label("tag"),
        LlvmInst::extract(layout(), value_reg(value), 0),
    );
    text.emit(LlvmInst::br(label("test0")));
    for (index, member) in members.iter().enumerate() {
        state
            .control_flow
            .label(text, label(&format!("test{index}")));
        let matched = label(&format!("is{index}"));
        text.assign(
            matched.clone(),
            LlvmInst::icmp(
                ICmpCond::Eq,
                LlvmType::I32,
                LlvmOperand::reg(label("tag")),
                tag(member),
            ),
        );
        let next = if index + 1 == members.len() {
            label("done")
        } else {
            label(&format!("test{}", index + 1))
        };
        text.emit(LlvmInst::CondBr {
            cond: LlvmOperand::reg(matched),
            true_dest: label(&format!("print{index}")),
            false_dest: next,
        });
        state
            .control_flow
            .label(text, label(&format!("print{index}")));
        // A fresh value id names the extracted member, so the existing per-type
        // `PRINT` lowering prints it.
        let held = state.fresh_value();
        if *member == Type::Null {
            lower_print_value(text, module, held, &Type::Null, state);
        } else if let Some(global) = match member {
            Type::NotAvailable => Some(".bn_na"),
            Type::EndOfFile => Some(".bn_eof"),
            _ => None,
        } {
            let address = crate::layout::string_payload_address(global);
            text.assign(format!("v{}", held.0), address);
            lower_print_value(text, module, held, &Type::String, state);
        } else {
            extract(text, &format!("v{}", held.0), &value_reg(value), member);
            lower_print_value(text, module, held, member, state);
        }
        text.emit(LlvmInst::Br {
            dest: label("done"),
        });
    }
    state.control_flow.label(text, label("done"));
}

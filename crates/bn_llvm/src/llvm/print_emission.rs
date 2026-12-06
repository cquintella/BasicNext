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

/// `printf(fmt, value)`, named `dest` when it is `Some`.
fn printf(text: &mut crate::ir::LlvmModule, dest: Option<String>, format: &str, value: (T, O)) {
    let args = vec![(T::Ptr, O::global(format)), value];
    let call = I::call_variadic(T::I32, vec![T::Ptr], "printf", args);
    match dest {
        Some(dest) => text.assign(dest, call),
        None => text.emit(call),
    }
}

fn putchar(text: &mut crate::ir::LlvmModule, dest: String, byte: i64) {
    text.assign(
        dest,
        I::call(T::I32, "putchar", vec![(T::I32, O::int(byte))]),
    );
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
    _block_state: &mut BlockState,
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
    if state.synchronize_prints {
        text.assign(&stdout, crate::platform_stdio::stdout_stream());
        stream(text, lock);
    }
    // `EPRINT`: standard output points at standard error for this line
    // (`bn_rt_eprint_begin`); a line that cannot be redirected is skipped.
    let error_line = (*target == bn_ir::OutputStream::Error).then(|| {
        let count = state.print_count;
        let saved = format!("eprintsaved{count}");
        text.assign(&saved, I::call(T::I32, "bn_rt_eprint_begin", Vec::new()));
        let failed = format!("eprintfailed{count}");
        text.assign(
            &failed,
            I::icmp(ICmpCond::Slt, T::I32, O::reg(&saved), O::int(0)),
        );
        let (body, done) = (format!("eprintbody{count}"), format!("eprintdone{count}"));
        cond_br(text, O::reg(&failed), done.clone(), body.clone());
        state.control_flow.label(text, body);
        state.print_count += 1;
        (saved, done)
    });
    for (index, value) in printed.iter().enumerate() {
        if index > 0 {
            putchar(text, format!("separator{}", state.print_count), 32);
            state.print_count += 1;
        }
        lower_print_value(
            text,
            *value,
            analysis
                .values
                .get(value)
                .expect("validated printable type"),
            state,
        );
    }
    putchar(text, format!("newline{}", state.print_count), 10);
    state.print_count += 1;
    if let Some((saved, done)) = error_line {
        let args = vec![(T::I32, O::reg(&saved))];
        text.emit(I::call(T::Void, "bn_rt_eprint_end", args));
        br(text, done.clone());
        state.control_flow.label(text, done);
    }
    if state.synchronize_prints {
        stream(text, unlock);
    }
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
        printf(text, None, ".bn_fmt_str", (T::Ptr, r("naptr")));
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
        printf(text, None, ".bn_fmt_str", (T::Ptr, r("boolstr")));
    } else if integer_value || matches!(scalar, Some(Type::Integer(_))) {
        printf(
            text,
            Some(label("intprint")),
            ".bn_fmt_int",
            (T::I64, r("payload")),
        );
    } else if void_value {
        let null = (T::Ptr, O::global(".bn_null"));
        printf(text, Some(label("nullprint")), ".bn_fmt_str", null);
    } else {
        printf(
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

/// `PRINT` of a HOST handle `OR Error` (`FS.File OR Error`, `HOST.Net.TCPStream
/// OR Error`): the `Error`, or the handle's type name as the interpreter
/// prints it. False for any other type.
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
    if llvm_type(ty) != Some(crate::layout::handle_result_ty()) {
        return false;
    }
    let count = state.print_count;
    let r = |name: &str| O::reg(format!("handle{name}{count}"));
    let label = |name: &str| format!("handle{name}{count}");
    let union = handle_result_ty();
    let own = O::reg(format!("v{}", value.0));
    for (index, name) in ["error", "ptr", "code"].into_iter().enumerate() {
        text.assign(label(name), I::extract(union.clone(), own.clone(), index));
    }
    cond_br(text, r("error"), label("err"), label("ok"));
    state.control_flow.label(text, label("err"));
    let args = vec![(T::I64, r("code")), (T::Ptr, r("ptr"))];
    text.emit(I::call(T::Void, "bn_rt_error_print", args));
    br(text, label("join"));
    state.control_flow.label(text, label("ok"));
    let type_name = (T::Ptr, O::global(type_name_global(name)));
    printf(text, Some(label("name")), ".bn_fmt_str", type_name);
    br(text, label("join"));
    state.control_flow.label(text, label("join"));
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

/// `%dest = call i32 (ptr, ...) @printf(args)`.
fn printf_call(text: &mut crate::ir::LlvmModule, dest: String, args: Vec<(LlvmType, LlvmOperand)>) {
    let call = LlvmInst::call_variadic(LlvmType::I32, vec![LlvmType::Ptr], "printf", args);
    text.assign(dest, call);
}

pub(crate) fn lower_print_value(
    text: &mut crate::ir::LlvmModule,
    value: ValueId,
    ty: &Type,
    state: &mut EmissionState,
) {
    let reg = LlvmOperand::reg;
    let own = reg(format!("v{}", value.0));
    let global = LlvmOperand::global;
    if let Some(members) = general_alternative(ty) {
        emit_print(text, value, members, state);
        return;
    }
    if *ty == Type::Null {
        let args = vec![
            (LlvmType::Ptr, global(".bn_fmt_str")),
            (LlvmType::Ptr, global(".bn_null")),
        ];
        printf_call(text, format!("print{}", state.print_count), args);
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
    if lower_print_handle_error_union(text, value, ty, state) {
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
        && dimensions.len() == 1
        && matches!(element.as_ref(), Type::Integer(IntegerType::Int32))
    {
        lower_print_int32_vector(text, value, dimensions[0], state);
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
    if llvm_type(ty) == Some(crate::layout::handle_result_ty()) {
        let count = state.print_count;
        text.assign(format!("netprint{count}"), LlvmInst::extract(union, own, 1));
        let args = vec![
            (LlvmType::Ptr, global(".bn_fmt_str")),
            (LlvmType::Ptr, reg(format!("netprint{count}"))),
        ];
        printf_call(text, format!("print{count}"), args);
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
        printf_call(text, format!("optnaprint{count}"), args);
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
        let name_sym = print_emission::type_name_global(short_name);
        let count = state.print_count;
        let is_null = LlvmInst::icmp(
            crate::ir::ICmpCond::Eq,
            LlvmType::Ptr,
            own.clone(),
            LlvmOperand::null(),
        );
        text.assign(format!("printnullcond{count}"), is_null);
        let target_str = LlvmInst::select(
            LlvmOperand::reg(format!("printnullcond{count}")),
            LlvmType::Ptr,
            global(".bn_null"),
            global(&name_sym),
        );
        text.assign(format!("printstr{count}"), target_str);
        let args = vec![
            (LlvmType::Ptr, global(".bn_fmt_str")),
            (LlvmType::Ptr, LlvmOperand::reg(format!("printstr{count}"))),
        ];
        printf_call(text, format!("print{count}"), args);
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
        let display_name = if matches!(short_name, "Secret" | "SecretKey" | "PrivateKey") {
            "***"
        } else {
            short_name
        };
        let name_sym = print_emission::type_name_global(display_name);
        let count = state.print_count;
        let args = vec![
            (LlvmType::Ptr, global(".bn_fmt_str")),
            (LlvmType::Ptr, global(&name_sym)),
        ];
        printf_call(text, format!("print{count}"), args);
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
        let display_name = if matches!(short_name, "Secret" | "SecretKey" | "PrivateKey") {
            "***"
        } else {
            short_name
        };
        let name_sym = print_emission::type_name_global(display_name);
        let count = state.print_count;
        let args = vec![
            (LlvmType::Ptr, global(".bn_fmt_str")),
            (LlvmType::Ptr, global(&name_sym)),
        ];
        printf_call(text, format!("print{count}"), args);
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
        printf_call(text, format!("print{count}"), args);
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
            printf_call(text, print, args);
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
            printf_call(text, print, args);
        }
        LlvmType::I64 => {
            let fmt = if is_unsigned(ty) {
                ".bn_fmt_uint"
            } else {
                ".bn_fmt_int"
            };
            printf_call(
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
            printf_call(
                text,
                print,
                vec![(LlvmType::Ptr, global(".bn_fmt_str")), (LlvmType::Ptr, own)],
            );
        }
        _ => unreachable!("validated printable LLVM type"),
    }
    state.print_count += 1;
}

fn lower_print_int32_vector(
    text: &mut crate::ir::LlvmModule,
    value: ValueId,
    length: u64,
    state: &mut EmissionState,
) {
    let reg = LlvmOperand::reg;
    let putchar = |text: &mut crate::ir::LlvmModule, dest: String, code: i64| {
        text.assign(
            dest,
            LlvmInst::call(
                LlvmType::I32,
                "putchar",
                vec![(LlvmType::I32, LlvmOperand::int(code))],
            ),
        );
    };
    let vector = state.print_count;
    putchar(text, format!("vecopen{vector}"), 91);
    let fat = LlvmType::struct_of([LlvmType::Ptr, LlvmType::I32]);
    text.assign(
        format!("vecprintdata{vector}"),
        LlvmInst::extract(fat, reg(format!("v{}", value.0)), 0),
    );
    state.print_count += 1;
    for index in 0..length {
        let item = state.print_count;
        if index > 0 {
            putchar(text, format!("veccomma{item}"), 44);
            putchar(text, format!("vecspace{item}"), 32);
        }
        let at = vec![(LlvmType::I64, LlvmOperand::uint(index))];
        text.assign(
            format!("vecitemptr{item}"),
            LlvmInst::gep(LlvmType::I32, reg(format!("vecprintdata{vector}")), at),
        );
        text.assign(
            format!("vecitem{item}"),
            LlvmInst::load(LlvmType::I32, reg(format!("vecitemptr{item}"))),
        );
        let wide = LlvmInst::cast(
            CastOp::SExt,
            LlvmType::I32,
            reg(format!("vecitem{item}")),
            LlvmType::I64,
        );
        text.assign(format!("vecitem64_{item}"), wide);
        let args = vec![
            (LlvmType::Ptr, LlvmOperand::global(".bn_fmt_int")),
            (LlvmType::I64, reg(format!("vecitem64_{item}"))),
        ];
        printf_call(text, format!("vecprint{item}"), args);
        state.print_count += 1;
    }
    let close = state.print_count;
    putchar(text, format!("vecclose{close}"), 93);
    state.print_count += 1;
}

/// `PRINT` of a general alternative: one branch per member, each printing
/// the member as `PRINT` prints a value of that type.
pub(crate) fn emit_print(
    text: &mut crate::ir::LlvmModule,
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
            lower_print_value(text, held, &Type::Null, state);
        } else if let Some(global) = match member {
            Type::NotAvailable => Some(".bn_na"),
            Type::EndOfFile => Some(".bn_eof"),
            _ => None,
        } {
            let address = crate::layout::string_payload_address(global);
            text.assign(format!("v{}", held.0), address);
            lower_print_value(text, held, &Type::String, state);
        } else {
            extract(text, &format!("v{}", held.0), &value_reg(value), member);
            lower_print_value(text, held, member, state);
        }
        text.emit(LlvmInst::Br {
            dest: label("done"),
        });
    }
    state.control_flow.label(text, label("done"));
}

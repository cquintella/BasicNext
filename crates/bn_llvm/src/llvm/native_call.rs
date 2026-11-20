// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Generic lowering of standard-library native calls from their descriptor
//! bindings into C ABI declarations, argument/result marshaling, and error
//! construction.

#![allow(clippy::wildcard_imports)]
use super::host_results::{emit_handle_result, emit_status_result, emit_void_result};
use super::*;
use crate::ir::{
    BinaryOp, CastOp, ExternalSignature, ICmpCond, InstSink as _, LlvmInst as I, LlvmOperand as O,
    LlvmType as T,
};
use crate::layout::vector_ty;
use crate::layout::{class_layout_fields, field_byte_offset, llvm_type};
use crate::native_args::{
    CallSite, assign_integer_result, extract_address_ptr, extract_bytes_parts, extract_cidr_parts,
    extract_endpoint_parts, extract_handle, extract_int32, extract_int64,
};
use bn_ir::binding::{AbiType, MemberBinding, NativeBinding, Receiver, ResultConvention};

/// Resolves a callee name to its [`NativeBinding`] from the module's loaded
/// library descriptors. Returns `None` if the callee is not a library member
/// or the library ships no native binding for it.
#[must_use]
pub(crate) fn native_binding<'a>(module: &'a Module, name: &str) -> Option<&'a NativeBinding> {
    if let Some(rest) = name.strip_prefix('#') {
        let (module_id, member) = rest.split_once('.')?;
        let module_id = bn_ir::ModuleId(module_id.parse().ok()?);
        module.standard_library_of(module_id)?;
        match module.library_bindings.get(&module_id)?.member(member)? {
            MemberBinding::Native(binding) => Some(binding),
            MemberBinding::Body => None,
        }
    } else {
        for table in module.library_bindings.values() {
            if let Some(MemberBinding::Native(binding)) = table.member(name) {
                return Some(binding);
            }
        }
        None
    }
}

/// Whether `name` is the constructor call that follows `NEW`. A native
/// constructor's symbol runs at the object's `Allocate`
/// (`vectors::emit_allocate`), which owns the handle it returns; the call
/// passes the new object first, then the constructor's arguments, and
/// lowers to nothing.
#[must_use]
pub(crate) fn is_constructor_call(name: &str) -> bool {
    bn_ir::names::classify(name) == Some(bn_ir::names::EmittedNameKind::Constructor)
}

/// Whether a call to the member `name` passes the arguments `binding`
/// declares: the new object plus the parameters for the constructor call,
/// [`NativeBinding::argument_count`] for any other member.
#[must_use]
pub(crate) fn call_arity_matches(
    name: &str,
    binding: &NativeBinding,
    argument_count: usize,
) -> bool {
    let expected = if is_constructor_call(name) {
        binding.parameters.len() + 1
    } else {
        binding.argument_count()
    };
    argument_count == expected
}

/// Whether this emitter lowers the parameter and result forms of `binding`.
/// The remaining forms (`Endpoint` and `Cidr` values, and the fallible forms of
/// `Callback`, `Bytes`, `Struct`, `Endpoint`, and `Cidr`) have no proven
/// marshaling yet, so the call is refused at its span instead of being emitted.
#[must_use]
pub(crate) fn lowering_supported(binding: &NativeBinding) -> bool {
    let parameters = binding.parameters.iter().all(|parameter| {
        matches!(
            parameter,
            AbiType::Int32
                | AbiType::Int64
                | AbiType::Float64
                | AbiType::Boolean
                | AbiType::Handle
                | AbiType::String
                | AbiType::Address
                | AbiType::Callback
                | AbiType::Bytes
                | AbiType::Endpoint
                | AbiType::Cidr
                | AbiType::Struct
                | AbiType::Vector
        )
    });
    let result = match binding.result {
        ResultConvention::Void | ResultConvention::VoidOrError => true,
        ResultConvention::Value(value) => matches!(
            value,
            AbiType::Int32
                | AbiType::Int64
                | AbiType::Float64
                | AbiType::Boolean
                | AbiType::Handle
                | AbiType::String
                | AbiType::Address
                | AbiType::Callback
                | AbiType::Bytes
                | AbiType::Struct
        ),
        ResultConvention::ValueOrError(value)
        | ResultConvention::ValueOrNa(value)
        | ResultConvention::ValueOrNaOrError(value)
        | ResultConvention::ValueOrStop(value) => matches!(
            value,
            AbiType::Int32
                | AbiType::Int64
                | AbiType::Float64
                | AbiType::Boolean
                | AbiType::Handle
                | AbiType::String
                | AbiType::Address
        ),
    };
    parameters && result
}

/// The C return type of `binding`'s symbol: the value of an infallible call,
/// the `i32` status of a fallible one.
fn return_type(binding: &NativeBinding) -> T {
    match binding.result {
        ResultConvention::Void => T::Void,
        ResultConvention::VoidOrError
        | ResultConvention::ValueOrError(_)
        | ResultConvention::ValueOrNa(_)
        | ResultConvention::ValueOrNaOrError(_)
        | ResultConvention::ValueOrStop(_) => T::I32,
        ResultConvention::Value(ty) => match ty {
            AbiType::Int32 | AbiType::Boolean => T::I32,
            AbiType::Int64 | AbiType::Handle => T::I64,
            AbiType::Float64 => T::Double,
            AbiType::String
            | AbiType::Address
            | AbiType::Callback
            | AbiType::Bytes
            | AbiType::Struct
            | AbiType::Vector => T::Ptr,
            AbiType::Endpoint | AbiType::Cidr => T::struct_of([T::Ptr, T::I32]),
        },
    }
}

/// The external declaration of `binding`'s symbol, from the C arguments this
/// call passes (a `struct` parameter is as many as its fields) and the
/// out-parameter of a `T OR Error` result.
/// The symbol a compiled program calls to obtain the context it passes.
const PROGRAM_CONTEXT: &str = "bn_abi_program_context";
/// Copies that call's report into the thread-local the compiled `Error` reads.
const ADOPT_REPORT: &str = "bn_abi_adopt_report";

/// Whether `symbol` is a native or handle hook of a version-0 library ABI.
#[must_use]
pub(crate) fn symbol_takes_context(module: &Module, symbol: &str) -> bool {
    module
        .library_bindings
        .values()
        .any(|table| table.passes_context(symbol))
}

/// Loads the compiled program's context into `reg` and returns that pointer.
pub(crate) fn emit_program_context(text: &mut crate::ir::LlvmModule, reg: &str) -> (T, O) {
    text.declare_external(ExternalSignature {
        name: PROGRAM_CONTEXT.to_string(),
        ret: T::Ptr,
        params: Vec::new(),
        variadic: false,
    });
    text.assign(reg, I::call(T::Ptr, PROGRAM_CONTEXT, Vec::new()));
    (T::Ptr, O::reg(reg))
}

/// After a context-taking call that can fail, copies `abictx{dest}`'s report
/// before the compiled `Error` reads the thread-local.
fn emit_adopt_report(text: &mut crate::ir::LlvmModule, dest: u32) {
    text.declare_external(ExternalSignature {
        name: ADOPT_REPORT.to_string(),
        ret: T::Void,
        params: vec![T::Ptr],
        variadic: false,
    });
    text.emit(I::call(
        T::Void,
        ADOPT_REPORT,
        vec![(T::Ptr, O::reg(format!("abictx{dest}")))],
    ));
}

fn external_signature(binding: &NativeBinding, call_args: &[(T, O)]) -> ExternalSignature {
    let mut params: Vec<T> = call_args.iter().map(|(ty, _)| ty.clone()).collect();
    if matches!(
        binding.result,
        ResultConvention::ValueOrError(_)
            | ResultConvention::ValueOrNa(_)
            | ResultConvention::ValueOrStop(_)
    ) {
        params.push(T::Ptr);
    } else if matches!(binding.result, ResultConvention::ValueOrNaOrError(_)) {
        params.push(T::Ptr);
        params.push(T::Ptr);
    }
    ExternalSignature {
        name: binding.symbol.clone(),
        ret: return_type(binding),
        params,
        variadic: false,
    }
}

/// Whether every `struct` parameter of `binding` receives a `STRUCT` whose
/// fields this emitter passes: `STRING` and integer fields.
#[must_use]
pub(crate) fn struct_arguments_supported(
    module: &Module,
    binding: &NativeBinding,
    arguments: &[ValueId],
    values: &HashMap<ValueId, Type>,
) -> bool {
    let offset = usize::from(binding.receiver == Receiver::Instance);
    binding
        .parameters
        .iter()
        .enumerate()
        .filter(|(_, parameter)| **parameter == AbiType::Struct)
        .all(|(index, _)| {
            let Some(Type::ImportedNamed {
                module: module_id,
                name,
            }) = arguments
                .get(index + offset)
                .and_then(|value| values.get(value))
            else {
                return false;
            };
            let fields = class_layout_fields(module, &format!("#{}.{name}", module_id.0));
            !fields.is_empty()
                && fields.iter().all(|field| {
                    field.ty == Type::String
                        || llvm_type(&field.ty).is_some_and(|ty| ty.is_integer())
                })
        })
}

/// The fields of the `STRUCT` `value`, in declaration order, as the C ABI
/// takes them: a `STRING` as `ptr`, an integer widened to `i64`.
/// [`struct_arguments_supported`] admitted the type before lowering.
fn struct_fields(
    text: &mut crate::ir::LlvmModule,
    dest: u32,
    parameter: usize,
    value: ValueId,
    analysis: &LoweringAnalysis<'_>,
) -> Vec<(T, O)> {
    let Some(Type::ImportedNamed {
        module: module_id,
        name,
    }) = analysis.values.get(&value)
    else {
        return Vec::new();
    };
    let module = analysis.module;
    let owner = format!("#{}.{name}", module_id.0);
    let mut fields = Vec::new();
    for (index, field) in class_layout_fields(module, &owner).into_iter().enumerate() {
        let Some(offset) = field_byte_offset(module, &field.reference) else {
            continue;
        };
        let at = vec![(T::I32, O::uint(u64::from(offset)))];
        let pointer = format!("nbfieldptr{dest}_{parameter}_{index}");
        let loaded = format!("nbfield{dest}_{parameter}_{index}");
        text.assign(&pointer, I::gep(T::I8, O::reg(format!("v{}", value.0)), at));
        if field.ty == Type::String {
            text.assign(&loaded, I::load(T::Ptr, O::reg(pointer)));
            fields.push((T::Ptr, O::reg(loaded)));
        } else {
            let Some(field_ty) = llvm_type(&field.ty) else {
                continue;
            };
            text.assign(&loaded, I::load(field_ty.clone(), O::reg(pointer)));
            if field_ty == T::I64 {
                fields.push((T::I64, O::reg(loaded)));
            } else if field_ty == T::Ptr {
                let wide = format!("nbfieldwide{dest}_{parameter}_{index}");
                text.assign(
                    &wide,
                    I::cast(CastOp::PtrToInt, T::Ptr, O::reg(loaded), T::I64),
                );
                fields.push((T::I64, O::reg(wide)));
            } else {
                let wide = format!("nbfieldwide{dest}_{parameter}_{index}");
                let extend = if crate::helpers::is_unsigned(&field.ty) {
                    CastOp::ZExt
                } else {
                    CastOp::SExt
                };
                text.assign(&wide, I::cast(extend, field_ty, O::reg(loaded), T::I64));
                fields.push((T::I64, O::reg(wide)));
            }
        }
    }
    fields
}

/// Lowers a native library member call into its declaration, argument marshaling,
/// C ABI invocation, result marshaling and `Error` construction.
pub(crate) fn lower_native_call(
    text: &mut crate::ir::LlvmModule,
    site: &mut CallSite<'_>,
    destination: ValueId,
    binding: &NativeBinding,
    arguments: &[ValueId],
    analysis: &LoweringAnalysis<'_>,
) {
    let dest = destination.0;
    let mut call_args = Vec::new();
    let mut arg_idx = 0;
    let takes_context = symbol_takes_context(analysis.module, &binding.symbol);

    if takes_context {
        let reg = format!("abictx{dest}");
        call_args.push(emit_program_context(text, &reg));
    }

    if binding.receiver == Receiver::Instance && !arguments.is_empty() {
        let recv_val = arguments[arg_idx];
        arg_idx += 1;
        call_args.push((
            T::I64,
            extract_handle(text, dest, "recv", recv_val, analysis),
        ));
    }

    for (p_idx, param) in binding.parameters.iter().enumerate() {
        if arg_idx >= arguments.len() {
            break;
        }
        let val_id = arguments[arg_idx];
        arg_idx += 1;
        match param {
            AbiType::Handle => {
                let tag = format!("arg{p_idx}");
                call_args.push((T::I64, extract_handle(text, dest, &tag, val_id, analysis)));
            }
            AbiType::Int32 => {
                let val = extract_int32(text, dest, p_idx, val_id, analysis);
                call_args.push((T::I32, val));
            }
            AbiType::Int64 => {
                let val = extract_int64(text, val_id, analysis);
                call_args.push((T::I64, val));
            }
            AbiType::Float64 => {
                let own = O::reg(format!("v{}", val_id.0));
                if analysis.values.get(&val_id).and_then(llvm_type) == Some(T::Float) {
                    let wide = format!("nbf64_{dest}_{p_idx}");
                    text.assign(&wide, I::cast(CastOp::FPExt, T::Float, own, T::Double));
                    call_args.push((T::Double, O::reg(wide)));
                } else {
                    call_args.push((T::Double, own));
                }
            }
            AbiType::Boolean => {
                let reg_name = format!("nbflag{dest}_{p_idx}");
                let own = O::reg(format!("v{}", val_id.0));
                text.assign(&reg_name, I::cast(CastOp::ZExt, T::I1, own, T::I32));
                call_args.push((T::I32, O::reg(reg_name)));
            }
            AbiType::String => {
                call_args.push((T::Ptr, O::reg(format!("v{}", val_id.0))));
            }
            AbiType::Address => {
                let addr_ptr = extract_address_ptr(text, dest, p_idx, val_id, analysis);
                call_args.push((T::Ptr, addr_ptr));
            }
            AbiType::Callback => {
                call_args.push((T::Ptr, O::reg(format!("v{}", val_id.0))));
            }
            AbiType::Bytes => {
                let (ptr, len) = extract_bytes_parts(text, dest, p_idx, val_id, analysis);
                call_args.push((T::Ptr, ptr));
                call_args.push((T::I64, len));
            }
            AbiType::Endpoint => {
                let (addr, port) = extract_endpoint_parts(text, dest, p_idx, val_id, analysis);
                call_args.push((T::Ptr, addr));
                call_args.push((T::I32, port));
            }
            AbiType::Cidr => {
                let (net, pfx) = extract_cidr_parts(text, dest, p_idx, val_id);
                call_args.push((T::Ptr, net));
                call_args.push((T::I32, pfx));
            }
            AbiType::Struct => {
                let fields = struct_fields(text, dest, p_idx, val_id, analysis);
                call_args.extend(fields);
            }
            AbiType::Vector => {
                let reg = O::reg(format!("v{}", val_id.0));
                let ptr_reg = format!("nbvptr{dest}_{p_idx}");
                let len_reg = format!("nbvlen{dest}_{p_idx}");
                text.assign(&ptr_reg, I::extract(vector_ty(), reg.clone(), 0));
                text.assign(&len_reg, I::extract(vector_ty(), reg, 1));
                let elem_code = match analysis.values.get(&val_id) {
                    Some(Type::Vector { element, .. } | Type::Pointer { element, .. }) => {
                        bn_types::numeric_abi::NumericElement::of(element)
                            .map_or(0, bn_types::numeric_abi::NumericElement::code)
                    }
                    _ => 0,
                };
                call_args.push((T::Ptr, O::reg(ptr_reg)));
                call_args.push((T::I32, O::reg(len_reg)));
                call_args.push((T::I32, O::int(i64::from(elem_code))));
            }
        }
    }
    text.declare_external(external_signature(binding, &call_args));

    match binding.result {
        ResultConvention::ValueOrStop(_) => {
            let context = takes_context.then(|| O::reg(format!("abictx{dest}")));
            crate::native_stop::lower_stop_call(
                text,
                site,
                destination,
                binding,
                call_args,
                context,
                analysis,
            );
        }
        ResultConvention::Void => {
            text.emit(I::call(T::Void, &binding.symbol, call_args));
        }
        ResultConvention::VoidOrError => {
            let rc_reg = format!("nbrc{dest}");
            text.assign(&rc_reg, I::call(T::I32, &binding.symbol, call_args));
            if takes_context {
                emit_adopt_report(text, dest);
            }
            emit_void_result(text, destination, &O::reg(rc_reg));
        }
        ResultConvention::Value(ty) => match ty {
            AbiType::Int32 => {
                let call = I::call(T::I32, &binding.symbol, call_args);
                assign_integer_result(text, site, dest, call, T::I32, destination, analysis);
            }
            AbiType::Int64 => {
                let call = I::call(T::I64, &binding.symbol, call_args);
                assign_integer_result(text, site, dest, call, T::I64, destination, analysis);
            }
            AbiType::Float64 => {
                text.assign(
                    format!("v{dest}"),
                    I::call(T::Double, &binding.symbol, call_args),
                );
            }
            AbiType::Boolean => {
                let rc_reg = format!("nbrc{dest}");
                text.assign(&rc_reg, I::call(T::I32, &binding.symbol, call_args));
                text.assign(
                    format!("v{dest}"),
                    I::icmp(ICmpCond::Ne, T::I32, O::reg(rc_reg), O::int(0)),
                );
            }
            AbiType::String
            | AbiType::Address
            | AbiType::Callback
            | AbiType::Bytes
            | AbiType::Struct
            | AbiType::Vector => {
                text.assign(
                    format!("v{dest}"),
                    I::call(T::Ptr, &binding.symbol, call_args),
                );
            }
            AbiType::Handle => {
                let h_reg = format!("nbh{dest}");
                text.assign(&h_reg, I::call(T::I64, &binding.symbol, call_args));
                text.assign(
                    format!("v{dest}"),
                    I::cast(CastOp::IntToPtr, T::I64, O::reg(h_reg), T::Ptr),
                );
            }
            AbiType::Endpoint | AbiType::Cidr => {
                text.assign(
                    format!("v{dest}"),
                    I::call(T::Ptr, &binding.symbol, call_args),
                );
            }
        },
        ResultConvention::ValueOrError(ty) => {
            let (slot_ty, init_op) = match ty {
                AbiType::Int32 | AbiType::Boolean => (T::I32, O::int(0)),
                AbiType::Int64 | AbiType::Handle => (T::I64, O::int(0)),
                AbiType::Float64 => (T::Double, O::float(0.0)),
                AbiType::String
                | AbiType::Address
                | AbiType::Callback
                | AbiType::Bytes
                | AbiType::Struct
                | AbiType::Vector => (T::Ptr, O::null()),
                AbiType::Endpoint | AbiType::Cidr => (T::I64, O::int(0)),
            };
            let slot = format!("nbout{dest}");
            text.entry_alloca(&slot, slot_ty.clone());
            text.emit(I::store(slot_ty.clone(), init_op, O::reg(&slot)));
            call_args.push((T::Ptr, O::reg(&slot)));
            let rc_reg = format!("nbrc{dest}");
            text.assign(&rc_reg, I::call(T::I32, &binding.symbol, call_args));
            if takes_context {
                emit_adopt_report(text, dest);
            }
            let val_reg = format!("nbval{dest}");
            text.assign(&val_reg, I::load(slot_ty, O::reg(&slot)));

            match ty {
                AbiType::Handle => {
                    emit_handle_result(text, destination, &O::reg(&rc_reg), &O::reg(&val_reg));
                }
                AbiType::String | AbiType::Address => {
                    emit_status_result(
                        text,
                        destination,
                        &O::reg(&rc_reg),
                        None,
                        &O::reg(&val_reg),
                        &O::int(0),
                    );
                }
                AbiType::Boolean => {
                    let pay_reg = format!("nbpay{dest}");
                    text.assign(
                        &pay_reg,
                        I::cast(CastOp::ZExt, T::I32, O::reg(&val_reg), T::I64),
                    );
                    emit_status_result(
                        text,
                        destination,
                        &O::reg(&rc_reg),
                        None,
                        &O::null(),
                        &O::reg(&pay_reg),
                    );
                }
                AbiType::Int64 => {
                    emit_status_result(
                        text,
                        destination,
                        &O::reg(&rc_reg),
                        None,
                        &O::null(),
                        &O::reg(&val_reg),
                    );
                }
                AbiType::Int32 => {
                    let pay_reg = format!("nbpay{dest}");
                    text.assign(
                        &pay_reg,
                        I::cast(CastOp::SExt, T::I32, O::reg(&val_reg), T::I64),
                    );
                    emit_status_result(
                        text,
                        destination,
                        &O::reg(&rc_reg),
                        None,
                        &O::null(),
                        &O::reg(&pay_reg),
                    );
                }
                AbiType::Float64 => {
                    let pay_reg = format!("nbpay{dest}");
                    text.assign(
                        &pay_reg,
                        I::cast(CastOp::BitCast, T::Double, O::reg(&val_reg), T::I64),
                    );
                    emit_status_result(
                        text,
                        destination,
                        &O::reg(&rc_reg),
                        None,
                        &O::null(),
                        &O::reg(&pay_reg),
                    );
                }
                _ => {
                    emit_status_result(
                        text,
                        destination,
                        &O::reg(&rc_reg),
                        None,
                        &O::null(),
                        &O::reg(&val_reg),
                    );
                }
            }
        }
        ResultConvention::ValueOrNa(ty) => {
            let (slot_ty, init_op, val_bn_ty) = match ty {
                AbiType::Float64 => (T::Double, O::float(0.0), Type::Float(FloatType::Float64)),
                AbiType::Int64 | AbiType::Handle => {
                    (T::I64, O::int(0), Type::Integer(IntegerType::Int64))
                }
                AbiType::Int32 => (T::I32, O::int(0), Type::Integer(IntegerType::Int32)),
                AbiType::Boolean => (T::I32, O::int(0), Type::Boolean),
                _ => (T::Ptr, O::null(), Type::String),
            };
            let slot = format!("nbout{dest}");
            text.entry_alloca(&slot, slot_ty.clone());
            text.emit(I::store(slot_ty.clone(), init_op, O::reg(&slot)));
            call_args.push((T::Ptr, O::reg(&slot)));
            let rc_reg = format!("nbrc{dest}");
            text.assign(&rc_reg, I::call(T::I32, &binding.symbol, call_args));
            if takes_context {
                emit_adopt_report(text, dest);
            }
            let val_reg = format!("nbval{dest}");
            text.assign(&val_reg, I::load(slot_ty, O::reg(&slot)));
            let pay_reg = format!("nbpay{dest}");
            let pay_op = match ty {
                AbiType::Float64 => {
                    text.assign(
                        &pay_reg,
                        I::cast(CastOp::BitCast, T::Double, O::reg(&val_reg), T::I64),
                    );
                    O::reg(&pay_reg)
                }
                AbiType::Int32 | AbiType::Boolean => {
                    text.assign(
                        &pay_reg,
                        I::cast(CastOp::SExt, T::I32, O::reg(&val_reg), T::I64),
                    );
                    O::reg(&pay_reg)
                }
                AbiType::Int64 | AbiType::Handle => O::reg(&val_reg),
                _ => {
                    text.assign(
                        &pay_reg,
                        I::cast(CastOp::PtrToInt, T::Ptr, O::reg(&val_reg), T::I64),
                    );
                    O::reg(&pay_reg)
                }
            };
            let is_na = format!("nbna{dest}");
            text.assign(
                &is_na,
                I::icmp(ICmpCond::Ne, T::I32, O::reg(&rc_reg), O::int(0)),
            );
            let ok_code = i64::from(bn_types::alternatives::member_code(&val_bn_ty).unwrap_or(0));
            let na_code =
                i64::from(bn_types::alternatives::member_code(&Type::NotAvailable).unwrap_or(0));
            let tag_reg = format!("nbtag{dest}");
            text.assign(
                &tag_reg,
                I::select(O::reg(&is_na), T::I32, O::int(na_code), O::int(ok_code)),
            );
            let final_pay = format!("nbfpay{dest}");
            text.assign(
                &final_pay,
                I::select(O::reg(&is_na), T::I64, O::int(0), pay_op),
            );
            let layout = crate::general_alternative::layout();
            let s0 = format!("nbs0_{dest}");
            let s1 = format!("nbs1_{dest}");
            text.assign(
                &s0,
                I::insert(layout.clone(), O::undef(), T::I32, O::reg(&tag_reg), 0),
            );
            text.assign(
                &s1,
                I::insert(layout.clone(), O::reg(&s0), T::Ptr, O::null(), 1),
            );
            text.assign(
                format!("v{dest}"),
                I::insert(layout, O::reg(&s1), T::I64, O::reg(&final_pay), 2),
            );
        }
        ResultConvention::ValueOrNaOrError(ty) => {
            let (slot_ty, init_op) = match ty {
                AbiType::Int32 | AbiType::Boolean => (T::I32, O::int(0)),
                AbiType::Int64 | AbiType::Handle => (T::I64, O::int(0)),
                AbiType::Float64 => (T::Double, O::float(0.0)),
                _ => (T::Ptr, O::null()),
            };
            let slot = format!("nbout{dest}");
            text.entry_alloca(&slot, slot_ty.clone());
            text.emit(I::store(slot_ty.clone(), init_op, O::reg(&slot)));

            let na_slot = format!("nbna_out{dest}");
            text.entry_alloca(&na_slot, T::I8);
            text.emit(I::store(T::I8, O::int(0), O::reg(&na_slot)));

            call_args.push((T::Ptr, O::reg(&slot)));
            call_args.push((T::Ptr, O::reg(&na_slot)));

            let rc_reg = format!("nbrc{dest}");
            text.assign(&rc_reg, I::call(T::I32, &binding.symbol, call_args));
            if takes_context {
                emit_adopt_report(text, dest);
            }

            let val_reg = format!("nbval{dest}");
            text.assign(&val_reg, I::load(slot_ty, O::reg(&slot)));

            let raw_na_reg = format!("nbrawna{dest}");
            text.assign(&raw_na_reg, I::load(T::I8, O::reg(&na_slot)));

            let is_err_reg = format!("nberr{dest}");
            text.assign(
                &is_err_reg,
                I::icmp(ICmpCond::Ne, T::I32, O::reg(&rc_reg), O::int(0)),
            );

            let err_int_reg = format!("nberrint{dest}");
            text.assign(
                &err_int_reg,
                I::cast(CastOp::ZExt, T::I1, O::reg(&is_err_reg), T::I32),
            );

            let err_msg_reg = format!("nberrmsg{dest}");
            text.assign(
                &err_msg_reg,
                I::call(
                    T::Ptr,
                    "bn_rt_error_take",
                    vec![(T::I32, O::reg(&err_int_reg)), (T::Ptr, O::null())],
                ),
            );

            let err_code_reg = format!("nberrcode{dest}");
            text.assign(
                &err_code_reg,
                I::call(
                    T::I64,
                    "bn_rt_error_code",
                    vec![(T::Ptr, O::reg(&err_msg_reg))],
                ),
            );

            let is_na_raw = format!("nbnaraw{dest}");
            text.assign(
                &is_na_raw,
                I::icmp(ICmpCond::Ne, T::I8, O::reg(&raw_na_reg), O::int(0)),
            );

            let not_err_reg = format!("nbnoterr{dest}");
            text.assign(
                &not_err_reg,
                I::binary(BinaryOp::Xor, T::I1, O::reg(&is_err_reg), O::bool(true)),
            );

            let is_na_reg = format!("nbna{dest}");
            text.assign(
                &is_na_reg,
                I::binary(
                    BinaryOp::And,
                    T::I1,
                    O::reg(&is_na_raw),
                    O::reg(&not_err_reg),
                ),
            );

            let (val_ptr_op, val_pay_op) = match ty {
                AbiType::String | AbiType::Address => (O::reg(&val_reg), O::int(0)),
                AbiType::Float64 => {
                    let pay_reg = format!("nbpay{dest}");
                    text.assign(
                        &pay_reg,
                        I::cast(CastOp::BitCast, T::Double, O::reg(&val_reg), T::I64),
                    );
                    (O::null(), O::reg(pay_reg))
                }
                AbiType::Int32 => {
                    let pay_reg = format!("nbpay{dest}");
                    text.assign(
                        &pay_reg,
                        I::cast(CastOp::SExt, T::I32, O::reg(&val_reg), T::I64),
                    );
                    (O::null(), O::reg(pay_reg))
                }
                AbiType::Boolean => {
                    let pay_reg = format!("nbpay{dest}");
                    text.assign(
                        &pay_reg,
                        I::cast(CastOp::ZExt, T::I32, O::reg(&val_reg), T::I64),
                    );
                    (O::null(), O::reg(pay_reg))
                }
                AbiType::Int64 | AbiType::Handle => (O::null(), O::reg(&val_reg)),
                _ => (O::null(), O::int(0)),
            };

            let na_or_val_ptr = format!("nbnavptr{dest}");
            text.assign(
                &na_or_val_ptr,
                I::select(
                    O::reg(&is_na_reg),
                    T::Ptr,
                    crate::layout::string_payload(".bn_na"),
                    val_ptr_op,
                ),
            );

            let final_ptr = format!("nbfptr{dest}");
            text.assign(
                &final_ptr,
                I::select(
                    O::reg(&is_err_reg),
                    T::Ptr,
                    O::reg(&err_msg_reg),
                    O::reg(&na_or_val_ptr),
                ),
            );

            let na_or_val_pay = format!("nbnavpay{dest}");
            text.assign(
                &na_or_val_pay,
                I::select(O::reg(&is_na_reg), T::I64, O::int(0), val_pay_op),
            );

            let final_pay = format!("nbfpay{dest}");
            text.assign(
                &final_pay,
                I::select(
                    O::reg(&is_err_reg),
                    T::I64,
                    O::reg(&err_code_reg),
                    O::reg(&na_or_val_pay),
                ),
            );

            let status_ty = T::struct_of([T::I1, T::Ptr, T::I64]);
            let s0 = format!("nbs0_{dest}");
            let s1 = format!("nbs1_{dest}");
            text.assign(
                &s0,
                I::insert(status_ty.clone(), O::undef(), T::I1, O::reg(&is_err_reg), 0),
            );
            text.assign(
                &s1,
                I::insert(
                    status_ty.clone(),
                    O::reg(&s0),
                    T::Ptr,
                    O::reg(&final_ptr),
                    1,
                ),
            );
            text.assign(
                format!("v{dest}"),
                I::insert(status_ty, O::reg(&s1), T::I64, O::reg(&final_pay), 2),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bn_ir::binding::BindingTable;
    use std::collections::{BTreeMap, HashMap, HashSet};

    /// `lower_native_call` at block 0 of a fresh function.
    fn lower_in_test(
        text: &mut crate::ir::LlvmModule,
        destination: ValueId,
        binding: &NativeBinding,
        arguments: &[ValueId],
        analysis: &LoweringAnalysis<'_>,
    ) {
        let mut state = crate::EmissionState::for_tests();
        let mut site = CallSite {
            block_id: BlockId(0),
            state: &mut state,
        };
        lower_native_call(text, &mut site, destination, binding, arguments, analysis);
    }

    fn static_binding(parameters: Vec<AbiType>) -> NativeBinding {
        NativeBinding {
            symbol: "bn_test_widget_create".into(),
            parameters,
            result: ResultConvention::Value(AbiType::Handle),
            receiver: Receiver::Static,
            stops: Vec::new(),
        }
    }

    #[test]
    fn native_constructor_call_passes_the_new_object_first() {
        let binding = static_binding(vec![AbiType::String]);
        assert!(is_constructor_call("#3.Widget.CONSTRUCTOR"));
        assert!(call_arity_matches("#3.Widget.CONSTRUCTOR", &binding, 2));
        assert!(!call_arity_matches("#3.Widget.CONSTRUCTOR", &binding, 1));
    }

    #[test]
    fn native_lowering_refuses_the_forms_it_has_no_marshaling_for() {
        let with = |parameters: Vec<AbiType>, result| NativeBinding {
            symbol: "bn_test_member".into(),
            parameters,
            result,
            receiver: Receiver::Instance,
            stops: Vec::new(),
        };
        for value in [AbiType::Endpoint, AbiType::Cidr] {
            let binding = with(vec![], ResultConvention::Value(value));
            assert!(!lowering_supported(&binding), "{value:?} value");
        }
        for value in [
            AbiType::Bytes,
            AbiType::Callback,
            AbiType::Endpoint,
            AbiType::Cidr,
            AbiType::Struct,
        ] {
            let binding = with(vec![], ResultConvention::ValueOrError(value));
            assert!(!lowering_supported(&binding), "{value:?} OR Error");
        }
        for value in [
            AbiType::Int32,
            AbiType::Int64,
            AbiType::Float64,
            AbiType::Boolean,
            AbiType::Handle,
            AbiType::String,
            AbiType::Address,
        ] {
            let binding = with(vec![value], ResultConvention::ValueOrError(value));
            assert!(lowering_supported(&binding), "{value:?} OR Error supported");
        }
    }

    #[test]
    fn native_static_member_call_passes_only_its_parameters() {
        let binding = static_binding(vec![AbiType::String]);
        assert!(!is_constructor_call("#3.Widget.Open"));
        assert!(call_arity_matches("#3.Widget.Open", &binding, 1));
        assert!(!call_arity_matches("#3.Widget.Open", &binding, 2));
    }

    fn test_analysis(module: &Module, values: HashMap<ValueId, Type>) -> LoweringAnalysis<'_> {
        LoweringAnalysis {
            module,
            values,
            symbols: HashMap::new(),
            functions: HashMap::new(),
            strings: Vec::new(),
            input_count: 0,
            released_symbols: HashSet::new(),
            owned_struct_results: HashSet::new(),
            uses_string_concat: false,
            uses_bn_rt: true,
            uses_arc: false,
            uses_temporal: false,
            uses_float_print: false,
            uses_string_ops: false,
            uses_temporal_print: false,
            uses_heap: false,
            multi_defs: HashSet::new(),
            intrinsics: std::collections::BTreeSet::new(),
        }
    }

    #[test]
    fn native_binding_resolves_from_module_descriptors() {
        let mut module = Module::default();
        let module_id = bn_ir::ModuleId(1);
        module.library_modules.insert(module_id, "BNWeb".into());

        let mut members = BTreeMap::new();
        members.insert(
            "Widget.DoWork".into(),
            MemberBinding::Native(NativeBinding {
                symbol: "bn_test_widget_do_work".into(),
                parameters: vec![AbiType::Int32],
                result: ResultConvention::Void,
                receiver: Receiver::Instance,
                stops: Vec::new(),
            }),
        );
        let table = BindingTable {
            version: 1,
            abi: None,
            archive: "libbntest.a".into(),
            link: Vec::new(),
            handles: BTreeMap::new(),
            members,
            uses: Vec::new(),
        };
        module
            .library_bindings
            .insert(module_id, std::sync::Arc::new(table));

        let binding = native_binding(&module, "#1.Widget.DoWork");
        assert!(binding.is_some());
        let b = binding.unwrap();
        assert_eq!(b.symbol, "bn_test_widget_do_work");
        assert_eq!(b.receiver, Receiver::Instance);
        assert_eq!(b.parameters, vec![AbiType::Int32]);
        assert_eq!(b.result, ResultConvention::Void);

        assert!(native_binding(&module, "#1.Widget.Missing").is_none());
        assert!(native_binding(&module, "#99.Widget.DoWork").is_none());
        assert!(native_binding(&module, "PlainFunction").is_none());
    }

    #[test]
    fn lower_native_call_void_infallible() {
        let module = Module::default();
        let mut values = HashMap::new();
        values.insert(ValueId(1), Type::Integer(IntegerType::Int32));
        values.insert(ValueId(2), Type::Named("STRING".into()));
        let analysis = test_analysis(&module, values);

        let mut text = crate::ir::LlvmModule::new();
        let binding = NativeBinding {
            symbol: "test_void_call".into(),
            parameters: vec![AbiType::Int32, AbiType::String],
            result: ResultConvention::Void,
            receiver: Receiver::Static,
            stops: Vec::new(),
        };

        lower_in_test(
            &mut text,
            ValueId(3),
            &binding,
            &[ValueId(1), ValueId(2)],
            &analysis,
        );

        let rendered = text.render();
        assert!(rendered.contains("declare void @test_void_call(i32, ptr)"));
        assert!(rendered.contains("call void @test_void_call(i32 %v1, ptr %v2)"));
    }

    #[test]
    fn lower_native_call_instance_receiver() {
        let module = Module::default();
        let mut values = HashMap::new();
        values.insert(ValueId(10), Type::Named("Widget".into()));
        values.insert(ValueId(11), Type::Integer(IntegerType::Int64));
        let analysis = test_analysis(&module, values);

        let mut text = crate::ir::LlvmModule::new();
        let binding = NativeBinding {
            symbol: "test_instance_call".into(),
            parameters: vec![AbiType::Int64],
            result: ResultConvention::VoidOrError,
            receiver: Receiver::Instance,
            stops: Vec::new(),
        };

        lower_in_test(
            &mut text,
            ValueId(12),
            &binding,
            &[ValueId(10), ValueId(11)],
            &analysis,
        );

        let rendered = text.render();
        assert!(rendered.contains("declare i32 @test_instance_call(i64, i64)"));
        assert!(rendered.contains("%nbh12_recv = ptrtoint ptr %v10 to i64"));
        assert!(rendered.contains("call i32 @test_instance_call(i64 %nbh12_recv, i64 %v11)"));
        assert!(rendered.contains("call ptr @bn_rt_error_take"));
    }

    #[test]
    fn lower_native_call_value_or_error_handle() {
        let module = Module::default();
        let mut values = HashMap::new();
        values.insert(ValueId(20), Type::Named("STRING".into()));
        let analysis = test_analysis(&module, values);

        let mut text = crate::ir::LlvmModule::new();
        let binding = NativeBinding {
            symbol: "test_create_handle".into(),
            parameters: vec![AbiType::String],
            result: ResultConvention::ValueOrError(AbiType::Handle),
            receiver: Receiver::Static,
            stops: Vec::new(),
        };

        lower_in_test(&mut text, ValueId(21), &binding, &[ValueId(20)], &analysis);

        let rendered = text.render();
        assert!(rendered.contains("declare i32 @test_create_handle(ptr, ptr)"));
        assert!(rendered.contains("%nbout21 = alloca i64"));
        assert!(rendered.contains("store i64 0, ptr %nbout21"));
        assert!(rendered.contains("call i32 @test_create_handle(ptr %v20, ptr %nbout21)"));
        assert!(rendered.contains("%nbval21 = load i64, ptr %nbout21"));
    }

    #[test]
    fn lower_native_call_value_or_error_string() {
        let module = Module::default();
        let mut values = HashMap::new();
        values.insert(ValueId(30), Type::Integer(IntegerType::Int64));
        let analysis = test_analysis(&module, values);

        let mut text = crate::ir::LlvmModule::new();
        let binding = NativeBinding {
            symbol: "test_read_string".into(),
            parameters: vec![AbiType::Int64],
            result: ResultConvention::ValueOrError(AbiType::String),
            receiver: Receiver::Static,
            stops: Vec::new(),
        };

        lower_in_test(&mut text, ValueId(31), &binding, &[ValueId(30)], &analysis);

        let rendered = text.render();
        assert!(rendered.contains("declare i32 @test_read_string(i64, ptr)"));
        assert!(rendered.contains("%nbout31 = alloca ptr"));
        assert!(rendered.contains("store ptr null, ptr %nbout31"));
        assert!(rendered.contains("call i32 @test_read_string(i64 %v30, ptr %nbout31)"));
        assert!(rendered.contains("%nbval31 = load ptr, ptr %nbout31"));
    }

    #[test]
    fn lower_native_call_value_or_error_boolean() {
        let module = Module::default();
        let analysis = test_analysis(&module, HashMap::new());

        let mut text = crate::ir::LlvmModule::new();
        let binding = NativeBinding {
            symbol: "test_check_flag".into(),
            parameters: vec![],
            result: ResultConvention::ValueOrError(AbiType::Boolean),
            receiver: Receiver::Static,
            stops: Vec::new(),
        };

        lower_in_test(&mut text, ValueId(40), &binding, &[], &analysis);

        let rendered = text.render();
        assert!(rendered.contains("declare i32 @test_check_flag(ptr)"));
        assert!(rendered.contains("%nbout40 = alloca i32"));
        assert!(rendered.contains("store i32 0, ptr %nbout40"));
        assert!(rendered.contains("call i32 @test_check_flag(ptr %nbout40)"));
        assert!(rendered.contains("%nbval40 = load i32, ptr %nbout40"));
        assert!(rendered.contains("%nbpay40 = zext i32 %nbval40 to i64"));
    }

    #[test]
    fn lower_native_call_infallible_scalar_and_boolean() {
        let module = Module::default();
        let mut values = HashMap::new();
        values.insert(ValueId(50), Type::Named("Widget".into()));
        let analysis = test_analysis(&module, values);

        let mut text = crate::ir::LlvmModule::new();
        let binding = NativeBinding {
            symbol: "test_is_active".into(),
            parameters: vec![],
            result: ResultConvention::Value(AbiType::Boolean),
            receiver: Receiver::Instance,
            stops: Vec::new(),
        };

        lower_in_test(&mut text, ValueId(51), &binding, &[ValueId(50)], &analysis);

        let rendered = text.render();
        assert!(rendered.contains("declare i32 @test_is_active(i64)"));
        assert!(rendered.contains("%nbrc51 = call i32 @test_is_active(i64 %nbh51_recv)"));
        assert!(rendered.contains("%v51 = icmp ne i32 %nbrc51, 0"));
    }

    #[test]
    fn lower_native_call_no_branch_on_library_or_member_name() {
        let mut module = Module::default();
        let module_id = bn_ir::ModuleId(42);
        module.library_modules.insert(module_id, "BNWeb".into());

        let mut members = BTreeMap::new();
        members.insert(
            "Superposition.Collapse".into(),
            MemberBinding::Native(NativeBinding {
                symbol: "quantum_superposition_collapse".into(),
                parameters: vec![AbiType::Float64, AbiType::Boolean],
                result: ResultConvention::Value(AbiType::Int64),
                receiver: Receiver::Static,
                stops: Vec::new(),
            }),
        );
        let table = BindingTable {
            version: 1,
            abi: None,
            archive: "libquantum.a".into(),
            link: Vec::new(),
            handles: BTreeMap::new(),
            members,
            uses: Vec::new(),
        };
        module
            .library_bindings
            .insert(module_id, std::sync::Arc::new(table));

        let binding = native_binding(&module, "#42.Superposition.Collapse")
            .expect("arbitrary library member resolved without name branching");

        let mut values = HashMap::new();
        values.insert(ValueId(100), Type::Float(FloatType::Float64));
        values.insert(ValueId(101), Type::Boolean);
        let analysis = test_analysis(&module, values);

        let mut text = crate::ir::LlvmModule::new();
        lower_in_test(
            &mut text,
            ValueId(102),
            binding,
            &[ValueId(100), ValueId(101)],
            &analysis,
        );

        let rendered = text.render();
        assert!(rendered.contains("declare i64 @quantum_superposition_collapse(double, i32)"));
        assert!(
            rendered.contains(
                "call i64 @quantum_superposition_collapse(double %v100, i32 %nbflag102_1)"
            )
        );
    }

    #[test]
    fn lower_native_call_emits_the_descriptor_symbol_and_adopts_its_report() {
        let mut module = Module::default();
        let module_id = bn_ir::ModuleId(7);
        let mut members = BTreeMap::new();
        members.insert(
            "Desk.Mark".into(),
            MemberBinding::Native(NativeBinding {
                symbol: "desk_member".into(),
                parameters: vec![],
                result: ResultConvention::VoidOrError,
                receiver: Receiver::Static,
                stops: Vec::new(),
            }),
        );
        module.library_bindings.insert(
            module_id,
            std::sync::Arc::new(BindingTable {
                version: 1,
                abi: Some(0),
                archive: "libdesk.a".into(),
                link: Vec::new(),
                handles: BTreeMap::new(),
                members,
                uses: Vec::new(),
            }),
        );
        let analysis = test_analysis(&module, HashMap::new());
        let mut text = crate::ir::LlvmModule::new();
        let binding = NativeBinding {
            symbol: "desk_member".into(),
            parameters: vec![],
            result: ResultConvention::VoidOrError,
            receiver: Receiver::Static,
            stops: Vec::new(),
        };
        lower_in_test(&mut text, ValueId(3), &binding, &[], &analysis);
        let rendered = text.render();
        assert!(rendered.contains("call ptr @bn_abi_program_context()"));
        assert!(rendered.contains("call i32 @desk_member(ptr %abictx3)"));
        let adopt = rendered
            .find("call void @bn_abi_adopt_report(ptr %abictx3)")
            .expect("adopt");
        let take = rendered.find("call ptr @bn_rt_error_take").expect("take");
        assert!(adopt < take);
    }
}

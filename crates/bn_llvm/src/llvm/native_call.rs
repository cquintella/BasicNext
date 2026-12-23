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
    CallSite, assign_float_result, assign_handle_result, assign_integer_result,
    extract_address_ptr, extract_bytes_parts, extract_cidr_parts, extract_endpoint_parts,
    extract_handle, extract_int32, extract_int64,
};
pub(crate) use crate::native_args::{
    context_owner, emit_adopt_report, emit_library_owners, emit_program_context,
    symbol_takes_context,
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
        // In module order, so a member two libraries name resolves the same
        // way on every compile.
        let mut tables = module.library_bindings.iter().collect::<Vec<_>>();
        tables.sort_by_key(|(module, _)| module.0);
        for (_, table) in tables {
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
                | AbiType::Region
        )
    });
    let result = match binding.result {
        ResultConvention::Void | ResultConvention::VoidOrError | ResultConvention::VoidOrStop => {
            true
        }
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
        ResultConvention::ErrorOrNa => true,
    };
    parameters && result
}

/// The C return type of `binding`'s symbol: the value of an infallible call,
/// the `i32` status of a fallible one.
fn return_type(binding: &NativeBinding) -> T {
    match binding.result {
        ResultConvention::Void => T::Void,
        ResultConvention::VoidOrError
        | ResultConvention::VoidOrStop
        | ResultConvention::ErrorOrNa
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
            | AbiType::Vector
            | AbiType::Region => T::Ptr,
            AbiType::Endpoint | AbiType::Cidr => T::struct_of([T::Ptr, T::I32]),
        },
    }
}

/// The external declaration of `binding`'s symbol, from the C arguments this
/// call passes (a `struct` parameter is as many as its fields) and the
/// out-parameter of a `T OR Error` result.
fn external_signature(binding: &NativeBinding, call_args: &[(T, O)]) -> ExternalSignature {
    let mut params: Vec<T> = call_args.iter().map(|(ty, _)| ty.clone()).collect();
    if matches!(
        binding.result,
        ResultConvention::ValueOrError(_) | ResultConvention::ValueOrStop(_)
    ) {
        params.push(T::Ptr);
    } else if matches!(
        binding.result,
        ResultConvention::ValueOrNa(_) | ResultConvention::ValueOrNaOrError(_)
    ) {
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

/// Whether every `AbiType::Callback` parameter of `binding` receives a direct
/// non-`@super:` function constant so `bn_llvm` can emit its 5-argument
/// `BnCallback` trampoline instead of passing an incompatible raw pointer.
#[must_use]
pub(crate) fn callback_arguments_supported(
    binding: &NativeBinding,
    arguments: &[ValueId],
    functions: &HashMap<ValueId, &str>,
) -> bool {
    let offset = usize::from(binding.receiver == Receiver::Instance);
    binding
        .parameters
        .iter()
        .enumerate()
        .filter(|(_, parameter)| **parameter == AbiType::Callback)
        .all(|(index, _)| {
            arguments
                .get(offset + index)
                .and_then(|val_id| functions.get(val_id))
                .is_some_and(|name| !name.starts_with("@super:"))
        })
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
                let extend = if crate::type_names::is_unsigned(&field.ty) {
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
    lower_native_call_into(
        text,
        site,
        destination,
        destination.0,
        binding,
        arguments,
        analysis,
    );
}

pub(crate) fn lower_native_call_into(
    text: &mut crate::ir::LlvmModule,
    site: &mut CallSite<'_>,
    destination: ValueId,
    dest: u32,
    binding: &NativeBinding,
    arguments: &[ValueId],
    analysis: &LoweringAnalysis<'_>,
) {
    let dest_id = ValueId(dest);
    let mut call_args = Vec::new();
    let mut arg_idx = 0;
    let takes_context = symbol_takes_context(analysis.module, &binding.symbol);

    if takes_context {
        let reg = format!("abictx{dest}");
        let owner = context_owner(analysis.module, &binding.symbol);
        call_args.push(emit_program_context(text, &reg, owner));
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
                let fn_ptr = if let Some(&name) = analysis.functions.get(&val_id)
                    && !name.starts_with("@super:")
                {
                    O::global(super::functions::callback_trampoline_symbol(name))
                } else {
                    O::null()
                };
                call_args.push((T::Ptr, fn_ptr));
                call_args.push((T::Ptr, O::null()));
                call_args.push((T::Ptr, O::null()));
                call_args.push((T::Ptr, O::null()));
                call_args.push((T::I32, O::int(0)));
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
            AbiType::Vector | AbiType::Region => {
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
        ResultConvention::ValueOrStop(_)
        | ResultConvention::ValueOrNa(_)
        | ResultConvention::VoidOrStop => {
            let context = takes_context.then(|| O::reg(format!("abictx{dest}")));
            crate::native_stop::lower_stop_call(
                text,
                site,
                (destination, dest),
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
            crate::native_args::emit_library_report(text, analysis.module, binding, dest);
            emit_void_result(text, dest_id, &O::reg(rc_reg));
        }
        ResultConvention::ErrorOrNa => {
            let rc_reg = format!("nbrc{dest}");
            text.assign(&rc_reg, I::call(T::I32, &binding.symbol, call_args));
            crate::native_args::emit_library_report(text, analysis.module, binding, dest);
            let is_err_reg = format!("nberr{dest}");
            text.assign(
                &is_err_reg,
                I::icmp(ICmpCond::Ne, T::I32, O::reg(&rc_reg), O::int(0)),
            );
            text.declare_external(ExternalSignature {
                name: "bn_rt_error_take".to_string(),
                ret: T::Ptr,
                params: vec![T::I32, T::Ptr],
                variadic: false,
            });
            text.declare_external(ExternalSignature {
                name: "bn_rt_error_code".to_string(),
                ret: T::I64,
                params: vec![T::Ptr],
                variadic: false,
            });
            let err_take_reg = format!("nbtake{dest}");
            text.assign(
                &err_take_reg,
                I::call(
                    T::Ptr,
                    "bn_rt_error_take",
                    vec![(T::I32, O::reg(&rc_reg)), (T::Ptr, O::null())],
                ),
            );
            let err_msg_reg = format!("nbemsg{dest}");
            text.assign(
                &err_msg_reg,
                I::select(
                    O::reg(&is_err_reg),
                    T::Ptr,
                    O::reg(&err_take_reg),
                    crate::layout::string_payload(".bn_na"),
                ),
            );
            let err_code_call = format!("nbecode{dest}");
            text.assign(
                &err_code_call,
                I::call(
                    T::I64,
                    "bn_rt_error_code",
                    vec![(T::Ptr, O::reg(&err_take_reg))],
                ),
            );
            let err_code_reg = format!("nbfcode{dest}");
            text.assign(
                &err_code_reg,
                I::select(
                    O::reg(&is_err_reg),
                    T::I64,
                    O::reg(&err_code_call),
                    O::int(0),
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
                    O::reg(&err_msg_reg),
                    1,
                ),
            );
            text.assign(
                format!("v{dest}"),
                I::insert(status_ty, O::reg(&s1), T::I64, O::reg(&err_code_reg), 2),
            );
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
                let call = I::call(T::Double, &binding.symbol, call_args);
                assign_float_result(text, dest, call, destination, analysis);
            }
            AbiType::Boolean => {
                let rc_reg = format!("nbrc{dest}");
                text.assign(&rc_reg, I::call(T::I32, &binding.symbol, call_args));
                text.assign(
                    format!("v{dest}"),
                    I::icmp(ICmpCond::Ne, T::I32, O::reg(rc_reg), O::int(0)),
                );
            }
            AbiType::Address => {
                let ptr_reg = format!("nbaddr{dest}");
                text.assign(&ptr_reg, I::call(T::Ptr, &binding.symbol, call_args));
                let status_ty = crate::layout::handle_result_ty();
                let s0 = format!("nbaddrs0_{dest}");
                let s1 = format!("nbaddrs1_{dest}");
                text.assign(
                    &s0,
                    I::insert(status_ty.clone(), O::undef(), T::I1, O::bool(false), 0),
                );
                text.assign(
                    &s1,
                    I::insert(status_ty.clone(), O::reg(s0), T::Ptr, O::reg(ptr_reg), 1),
                );
                text.assign(
                    format!("v{dest}"),
                    I::insert(status_ty, O::reg(s1), T::I64, O::int(0), 2),
                );
            }
            AbiType::String
            | AbiType::Callback
            | AbiType::Bytes
            | AbiType::Struct
            | AbiType::Vector
            | AbiType::Region => {
                text.assign(
                    format!("v{dest}"),
                    I::call(T::Ptr, &binding.symbol, call_args),
                );
            }
            AbiType::Handle => {
                let h_reg = format!("nbh{dest}");
                text.assign(&h_reg, I::call(T::I64, &binding.symbol, call_args));
                assign_handle_result(text, dest, O::reg(h_reg), destination, analysis);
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
                | AbiType::Vector
                | AbiType::Region => (T::Ptr, O::null()),
                AbiType::Endpoint | AbiType::Cidr => (T::I64, O::int(0)),
            };
            let slot = format!("nbout{dest}");
            text.entry_alloca(&slot, slot_ty.clone());
            text.emit(I::store(slot_ty.clone(), init_op, O::reg(&slot)));
            call_args.push((T::Ptr, O::reg(&slot)));
            let rc_reg = format!("nbrc{dest}");
            text.assign(&rc_reg, I::call(T::I32, &binding.symbol, call_args));
            crate::native_args::emit_library_report(text, analysis.module, binding, dest);
            let val_reg = format!("nbval{dest}");
            text.assign(&val_reg, I::load(slot_ty, O::reg(&slot)));

            match ty {
                AbiType::Handle => {
                    emit_handle_result(text, dest_id, &O::reg(&rc_reg), &O::reg(&val_reg));
                }
                AbiType::String | AbiType::Address => {
                    emit_status_result(
                        text,
                        dest_id,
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
                        dest_id,
                        &O::reg(&rc_reg),
                        None,
                        &O::null(),
                        &O::reg(&pay_reg),
                    );
                }
                AbiType::Int64 => {
                    emit_status_result(
                        text,
                        dest_id,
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
                        dest_id,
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
                        dest_id,
                        &O::reg(&rc_reg),
                        None,
                        &O::null(),
                        &O::reg(&pay_reg),
                    );
                }
                _ => {
                    emit_status_result(
                        text,
                        dest_id,
                        &O::reg(&rc_reg),
                        None,
                        &O::null(),
                        &O::reg(&val_reg),
                    );
                }
            }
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
            crate::native_args::emit_library_report(text, analysis.module, binding, dest);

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
#[path = "native_call_tests.rs"]
mod tests;

/// Assigns `v{dest}`, a `T OR NA` value in the general alternative layout,
/// from the loaded native value `value` (of ABI type `ty`) and the `i1`
/// register `is_na` read from the call's `NA` flag.
pub(crate) fn assign_value_or_na(
    text: &mut crate::ir::LlvmModule,
    dest: u32,
    ty: AbiType,
    value: &str,
    is_na: &str,
) {
    let value_type = match ty {
        AbiType::Float64 => Type::Float(FloatType::Float64),
        AbiType::Int64 | AbiType::Handle => Type::Integer(IntegerType::Int64),
        AbiType::Int32 => Type::Integer(IntegerType::Int32),
        AbiType::Boolean => Type::Boolean,
        _ => Type::String,
    };
    let pay_reg = format!("nbpay{dest}");
    let pay_op = match ty {
        AbiType::Float64 => {
            text.assign(
                &pay_reg,
                I::cast(CastOp::BitCast, T::Double, O::reg(value), T::I64),
            );
            O::reg(&pay_reg)
        }
        AbiType::Int32 | AbiType::Boolean => {
            text.assign(
                &pay_reg,
                I::cast(CastOp::SExt, T::I32, O::reg(value), T::I64),
            );
            O::reg(&pay_reg)
        }
        AbiType::Int64 | AbiType::Handle => O::reg(value),
        _ => {
            text.assign(
                &pay_reg,
                I::cast(CastOp::PtrToInt, T::Ptr, O::reg(value), T::I64),
            );
            O::reg(&pay_reg)
        }
    };
    let ok_code = i64::from(bn_types::alternatives::member_code(&value_type).unwrap_or(0));
    let na_code = i64::from(bn_types::alternatives::member_code(&Type::NotAvailable).unwrap_or(0));
    let tag_reg = format!("nbtag{dest}");
    text.assign(
        &tag_reg,
        I::select(O::reg(is_na), T::I32, O::int(na_code), O::int(ok_code)),
    );
    let final_pay = format!("nbfpay{dest}");
    text.assign(
        &final_pay,
        I::select(O::reg(is_na), T::I64, O::int(0), pay_op),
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

#[cfg(test)]
mod callback_tests {
    use super::*;
    use bn_ir::binding::{AbiType, NativeBinding, Receiver, ResultConvention};

    fn callback_binding(receiver: Receiver) -> NativeBinding {
        NativeBinding {
            symbol: "bn_web_server_use".into(),
            receiver,
            parameters: vec![AbiType::Callback],
            result: ResultConvention::VoidOrError,
            stops: Vec::new(),
            declared_parameters: Vec::new(),
            declared_result: String::new(),
        }
    }

    #[test]
    fn callback_arguments_supported_requires_direct_non_super_function_constant() {
        let binding = callback_binding(Receiver::Instance);
        let recv = ValueId(1);
        let cb = ValueId(2);

        let mut functions = HashMap::new();
        functions.insert(cb, "GuardFilter");
        assert!(callback_arguments_supported(
            &binding,
            &[recv, cb],
            &functions
        ));

        let empty: HashMap<ValueId, &str> = HashMap::new();
        assert!(!callback_arguments_supported(&binding, &[recv, cb], &empty));

        let mut super_fn = HashMap::new();
        super_fn.insert(cb, "@super:Base.Handle");
        assert!(!callback_arguments_supported(
            &binding,
            &[recv, cb],
            &super_fn
        ));
    }
}

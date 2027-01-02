// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Argument and result marshaling for a native call.

use super::{BlockId, EmissionState, IntegerType, LoweringAnalysis, Module, Type, ValueId};
use crate::casts::emit_i128_fit_trunc;
use crate::coercions::extend_to_i64;
use crate::ir::{
    CastOp, ExternalSignature, ICmpCond, InstSink as _, LlvmInst as I, LlvmOperand as O,
    LlvmType as T,
};
use crate::layout::{handle_result_ty, llvm_type};

/// Initializes a caller-allocated `(bn_ctx, bn_report)` pair for one call.
const PROGRAM_CONTEXT_INIT: &str = "bn_abi_program_context_init";
/// Copies that call's report into the thread-local the compiled `Error` reads.
const ADOPT_REPORT: &str = "bn_abi_adopt_report";
/// Names the library a context is made for, before its call (`bn_rt`).
const CONTEXT_OWNER: &str = "bn_abi_program_context_owner";
/// The prefix of the private global naming a library to the host.
const LIBRARY_OWNER_PREFIX: &str = "bn.library.";

/// The archive of the library whose native member `symbol` is: the owner
/// the host records for the files that library opens.
#[must_use]
pub(crate) fn context_owner<'m>(module: &'m Module, symbol: &str) -> Option<&'m str> {
    module
        .library_bindings
        .values()
        .find(|table| table.passes_context(symbol))
        .map(|table| table.archive.as_str())
        .filter(|archive| !archive.is_empty())
}

/// One private NUL-terminated global per library archive of a version-0
/// binding: the identity [`emit_program_context`] gives the host.
pub(crate) fn emit_library_owners(text: &mut crate::ir::LlvmModule, module: &Module) {
    let mut modules = module.library_modules.iter().collect::<Vec<_>>();
    modules.sort_by_key(|(id, _)| id.0);
    for (id, name) in modules {
        text.global(crate::ir::LlvmGlobal::string_literal(
            format!("bn.domain.{}", id.0),
            name,
            true,
        ));
    }
    let archives = module
        .library_bindings
        .values()
        .filter(|table| table.abi == Some(0) && !table.archive.is_empty())
        .map(|table| table.archive.as_str())
        .collect::<std::collections::BTreeSet<_>>();
    for archive in archives {
        text.global(crate::ir::LlvmGlobal::text(
            format!("{LIBRARY_OWNER_PREFIX}{archive}"),
            archive,
            true,
        ));
    }
}

/// Use the resolved binding, since a report can omit or override Operation.
pub(crate) fn emit_library_report(
    text: &mut crate::ir::LlvmModule,
    module: &Module,
    binding: &bn_ir::binding::NativeBinding,
    dest: u32,
) {
    if symbol_takes_context(module, &binding.symbol) {
        emit_adopt_report(text, dest);
    }
    let Some((id, _)) = module.library_bindings.iter().find(|(_, table)| {
        table.members.values().any(|member| {
            matches!(member,
            bn_ir::binding::MemberBinding::Native(native) if std::ptr::eq(native, binding))
        })
    }) else {
        return;
    };
    emit_report_domain(text, *id, format!("nbrc{dest}"));
}

/// The domain of a failed call of `symbol`, whose status is in `status`, when
/// the library gave none.
pub(crate) fn emit_symbol_domain(
    text: &mut crate::ir::LlvmModule,
    module: &Module,
    symbol: &str,
    status: String,
) {
    let owner = module
        .library_bindings
        .iter()
        .find(|(_, table)| table.passes_context(symbol));
    if let Some((id, _)) = owner {
        crate::ir::write_declarations(text, &[&crate::runtime_abi::ERROR_OWNER]);
        emit_report_domain(text, *id, status);
    }
}

fn emit_report_domain(text: &mut crate::ir::LlvmModule, id: bn_ir::ModuleId, status: String) {
    let domain = crate::layout::string_payload(&format!("bn.domain.{}", id.0));
    text.emit(crate::runtime_abi::ERROR_OWNER.call([O::reg(status), domain]));
}

/// Whether `symbol` is a native or handle hook of a version-0 library ABI.
#[must_use]
pub(crate) fn symbol_takes_context(module: &Module, symbol: &str) -> bool {
    module
        .library_bindings
        .values()
        .any(|table| table.passes_context(symbol))
}

/// Stack-allocates a call-scoped `(bn_ctx, bn_report)` pair, initializes it via
/// `bn_abi_program_context_init`, names `owner` (the called library's archive,
/// `None` for a runtime call) as this thread's calling library, and returns
/// the context pointer.
pub(crate) fn emit_program_context(
    text: &mut crate::ir::LlvmModule,
    reg: &str,
    owner: Option<&str>,
) -> (T, O) {
    let report_reg = format!("{reg}_report");
    let report_ty = T::struct_of([T::I32, T::Ptr, T::Ptr, T::Ptr, T::Ptr]);
    let ctx_ty = T::struct_of([T::I32, T::I32, T::Ptr, T::Ptr, T::Ptr, T::Ptr]);
    text.entry_alloca(&report_reg, report_ty);
    text.entry_alloca(reg, ctx_ty);
    text.declare_external(ExternalSignature {
        name: PROGRAM_CONTEXT_INIT.to_string(),
        ret: T::Void,
        params: vec![T::Ptr, T::Ptr],
        variadic: false,
    });
    text.emit(I::call(
        T::Void,
        PROGRAM_CONTEXT_INIT,
        vec![(T::Ptr, O::reg(reg)), (T::Ptr, O::reg(&report_reg))],
    ));
    text.declare_external(ExternalSignature {
        name: CONTEXT_OWNER.to_string(),
        ret: T::Void,
        params: vec![T::Ptr],
        variadic: false,
    });
    let owner = owner.map_or_else(O::null, |archive| {
        O::global(format!("{LIBRARY_OWNER_PREFIX}{archive}"))
    });
    text.emit(I::call(T::Void, CONTEXT_OWNER, vec![(T::Ptr, owner)]));
    (T::Ptr, O::reg(reg))
}

/// After a context-taking call that can fail, copies `abictx{dest}`'s report
/// before the compiled `Error` reads the thread-local.
pub(crate) fn emit_adopt_report(text: &mut crate::ir::LlvmModule, dest: u32) {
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

/// Where a native call may stop the program: its block and the emission state.
pub(crate) struct CallSite<'s> {
    pub(crate) block_id: BlockId,
    pub(crate) state: &'s mut EmissionState,
}

/// Assigns the integer a native call returns (`call`, of LLVM type `width`,
/// `i32` or `i64`) to `v{dest}`. A destination that cannot hold every value of
/// `width` is range-checked: a value that does not fit stops the program with
/// `NUMERIC_OVERFLOW` at the call, as `bni` refuses it. `UINT64` crosses as the
/// bits of an `int64_t`. A non-integer destination (`DATE`, `TIME`) takes the
/// value at its own width.
pub(crate) fn assign_integer_result(
    text: &mut crate::ir::LlvmModule,
    site: &mut CallSite<'_>,
    dest: u32,
    call: I,
    width: T,
    destination: ValueId,
    analysis: &LoweringAnalysis<'_>,
) {
    let declared = analysis.values.get(&destination);
    let checked = match declared {
        Some(ty @ Type::Integer(kind)) if !holds_every_value(*kind, &width) => {
            llvm_type(ty).map(|target| (ty, target))
        }
        _ => None,
    };
    let Some((declared, target)) = checked else {
        assign_at_width(text, dest, call, &width, declared.and_then(llvm_type));
        return;
    };
    let result = format!("nbint{dest}");
    text.assign(&result, call);
    text.assign(
        format!("castw{dest}"),
        I::cast(CastOp::SExt, width, O::reg(result), T::I128),
    );
    emit_i128_fit_trunc(text, site.block_id, dest, target, declared, site.state);
}

/// Whether `kind` holds every value of a native integer of `width`; `UINT64`
/// takes the bits of an `int64_t`.
fn holds_every_value(kind: IntegerType, width: &T) -> bool {
    matches!(
        (kind, width),
        (IntegerType::UInt64 | IntegerType::Int64, _) | (IntegerType::Int32, T::I32)
    )
}

/// `v{dest}` from a result of `width` that the destination holds whole:
/// sign-extended to a wider destination, truncated to an `i32` one, else as is.
fn assign_at_width(
    text: &mut crate::ir::LlvmModule,
    dest: u32,
    call: I,
    width: &T,
    target: Option<T>,
) {
    let result = format!("nbint{dest}");
    match (width, target) {
        (T::I32, Some(T::I64)) => {
            text.assign(&result, call);
            text.assign(
                format!("v{dest}"),
                I::cast(CastOp::SExt, T::I32, O::reg(result), T::I64),
            );
        }
        (T::I64, Some(T::I32)) => {
            text.assign(&result, call);
            text.assign(
                format!("v{dest}"),
                I::cast(CastOp::Trunc, T::I64, O::reg(result), T::I32),
            );
        }
        _ => text.assign(format!("v{dest}"), call),
    }
}

/// The `Net.Address` whose text `source` gives: the layout of `Net.Address OR
/// Error`, with no error.
pub(crate) fn assign_address_result(text: &mut crate::ir::LlvmModule, dest: u32, source: I) {
    let address = format!("nbaddr{dest}");
    text.assign(&address, source);
    let layout = handle_result_ty();
    let tagged = format!("nbaddrs0_{dest}");
    let named = format!("nbaddrs1_{dest}");
    text.assign(
        &tagged,
        I::insert(layout.clone(), O::undef(), T::I1, O::bool(false), 0),
    );
    text.assign(
        &named,
        I::insert(layout.clone(), O::reg(tagged), T::Ptr, O::reg(address), 1),
    );
    text.assign(
        format!("v{dest}"),
        I::insert(layout, O::reg(named), T::I64, O::int(0), 2),
    );
}

pub(crate) fn assign_handle_result(
    text: &mut crate::ir::LlvmModule,
    dest: u32,
    handle: O,
    destination: ValueId,
    analysis: &LoweringAnalysis<'_>,
) {
    if let Some(class_name) = analysis
        .values
        .get(&destination)
        .and_then(|ty| crate::type_names::boxed_library_handle_class(analysis.module, ty))
    {
        crate::arc_ops::library_ownership::emit_box_library_handle(
            text,
            &class_name,
            handle,
            format!("v{dest}"),
        );
    } else {
        text.assign(
            format!("v{dest}"),
            I::cast(CastOp::IntToPtr, T::I64, handle, T::Ptr),
        );
    }
}

pub(crate) fn extract_handle(
    text: &mut crate::ir::LlvmModule,
    site: &mut CallSite<'_>,
    dest: u32,
    tag: &str,
    val_id: ValueId,
    analysis: &LoweringAnalysis<'_>,
) -> O {
    let reg_name = format!("nbh{dest}_{tag}");
    let own = O::reg(format!("v{}", val_id.0));
    let ty = analysis.values.get(&val_id);
    if matches!(ty, Some(Type::Alternative(_)))
        || ty.and_then(llvm_type) == Some(handle_result_ty())
    {
        text.assign(&reg_name, I::extract(handle_result_ty(), own, 2));
        return O::reg(reg_name);
    }
    if ty.and_then(llvm_type) == Some(T::I64) {
        return own;
    }
    if ty.is_some_and(|ty| {
        crate::type_names::boxed_library_handle_class(analysis.module, ty).is_some()
    }) {
        crate::arc_ops::library_ownership::emit_unbox_library_handle(text, own, &reg_name);
        return O::reg(reg_name);
    }
    if ty.is_some_and(|ty| {
        crate::type_names::is_interface_type(analysis.module, ty)
            || crate::arc::is_class_type(analysis.module, ty)
    }) {
        // An interface (such as `C.Value`) or a program class implementing it
        // may hold a non-library object at run time; stop with `TYPE_MISMATCH`
        // before crossing the native boundary, matching `bni` (`handle_argument`).
        crate::arc_ops::library_ownership::emit_unbox_library_handle(text, own, &reg_name);
        text.declare_external(ExternalSignature {
            name: crate::runtime_abi::ARC_IS_LIBRARY.name.to_string(),
            ret: T::I32,
            params: vec![T::I64],
            variadic: false,
        });
        let is_lib = format!("nbhislib{dest}_{tag}");
        text.assign(
            &is_lib,
            I::call(
                T::I32,
                crate::runtime_abi::ARC_IS_LIBRARY.name,
                vec![(T::I64, O::reg(&reg_name))],
            ),
        );
        let not_lib = format!("nbhnotlib{dest}_{tag}");
        text.assign(
            &not_lib,
            I::icmp(ICmpCond::Eq, T::I32, O::reg(is_lib), O::int(0)),
        );
        let ok = crate::names::take_continuation(site.block_id, site.state);
        crate::traps::emit_trap(
            text,
            site.block_id,
            site.state,
            &O::reg(not_lib),
            ok,
            bn_diag::DiagId::TYPE_MISMATCH,
            vec![
                (
                    "expected",
                    crate::traps::Fact::Text(bn_catalog::text("modules", "type.handle").to_owned()),
                ),
                (
                    "actual",
                    crate::traps::Fact::Text(
                        bn_catalog::text("modules", "type.non_handle").to_owned(),
                    ),
                ),
                (
                    "context",
                    crate::traps::Fact::Text(
                        bn_catalog::text("modules", "op.library_call").to_owned(),
                    ),
                ),
            ],
        );
        return O::reg(reg_name);
    }
    text.assign(&reg_name, I::cast(CastOp::PtrToInt, T::Ptr, own, T::I64));
    O::reg(reg_name)
}

pub(crate) fn extract_int32(
    text: &mut crate::ir::LlvmModule,
    dest: u32,
    idx: usize,
    val_id: ValueId,
    analysis: &LoweringAnalysis<'_>,
) -> O {
    let own = O::reg(format!("v{}", val_id.0));
    let ty = analysis.values.get(&val_id);
    if ty.and_then(llvm_type) == Some(T::I32) {
        own
    } else {
        let reg = format!("nbi32_{dest}_{idx}");
        text.assign(&reg, I::cast(CastOp::Trunc, T::I64, own, T::I32));
        O::reg(reg)
    }
}

pub(crate) fn extract_int64(
    text: &mut crate::ir::LlvmModule,
    val_id: ValueId,
    analysis: &LoweringAnalysis<'_>,
) -> O {
    let ty = analysis
        .values
        .get(&val_id)
        .unwrap_or(&Type::Integer(IntegerType::Int64));
    extend_to_i64(text, val_id, ty)
}

pub(crate) fn extract_address_ptr(
    text: &mut crate::ir::LlvmModule,
    dest: u32,
    idx: usize,
    val_id: ValueId,
    analysis: &LoweringAnalysis<'_>,
) -> O {
    let ty = analysis.values.get(&val_id).and_then(llvm_type);
    if ty == Some(handle_result_ty())
        || matches!(
            analysis.values.get(&val_id),
            Some(Type::Alternative(_) | Type::Named(_) | Type::ImportedNamed { .. })
        )
    {
        let reg = format!("nbaddrpay{dest}_{idx}");
        text.assign(
            &reg,
            I::extract(handle_result_ty(), O::reg(format!("v{}", val_id.0)), 1),
        );
        O::reg(reg)
    } else {
        O::reg(format!("v{}", val_id.0))
    }
}

pub(crate) fn extract_endpoint_parts(
    text: &mut crate::ir::LlvmModule,
    dest: u32,
    idx: usize,
    val_id: ValueId,
    analysis: &LoweringAnalysis<'_>,
) -> (O, O) {
    let ty = analysis
        .values
        .get(&val_id)
        .and_then(llvm_type)
        .unwrap_or_else(crate::layout::vector_ty);
    let first = usize::from(ty != crate::layout::vector_ty());
    let address = format!("nbepaddr{dest}_{idx}");
    let port = format!("nbepport{dest}_{idx}");
    text.assign(
        address.clone(),
        I::extract(ty.clone(), O::reg(format!("v{}", val_id.0)), first),
    );
    text.assign(
        port.clone(),
        I::extract(ty, O::reg(format!("v{}", val_id.0)), first + 1),
    );
    (O::reg(address), O::reg(port))
}

pub(crate) fn extract_cidr_parts(
    text: &mut crate::ir::LlvmModule,
    dest: u32,
    idx: usize,
    val_id: ValueId,
) -> (O, O) {
    let temp_ptr = format!("nbcidrp{dest}_{idx}");
    text.assign(
        temp_ptr.clone(),
        I::extract(handle_result_ty(), O::reg(format!("v{}", val_id.0)), 1),
    );
    let temp_pfx64 = format!("nbcidrpfx64{dest}_{idx}");
    text.assign(
        temp_pfx64.clone(),
        I::extract(handle_result_ty(), O::reg(format!("v{}", val_id.0)), 2),
    );
    let temp_pfx32 = format!("nbcidrpfx32{dest}_{idx}");
    text.assign(
        temp_pfx32.clone(),
        I::cast(CastOp::Trunc, T::I64, O::reg(temp_pfx64), T::I32),
    );
    (O::reg(temp_ptr), O::reg(temp_pfx32))
}

pub(crate) fn extract_bytes_parts(
    text: &mut crate::ir::LlvmModule,
    dest: u32,
    idx: usize,
    val_id: ValueId,
    analysis: &LoweringAnalysis<'_>,
) -> (O, O) {
    let ty = analysis
        .values
        .get(&val_id)
        .and_then(llvm_type)
        .unwrap_or_else(crate::layout::vector_ty);
    let ptr_reg = format!("nbbytesptr{dest}_{idx}");
    let len_reg = format!("nbbyteslen{dest}_{idx}");
    text.assign(
        ptr_reg.clone(),
        I::extract(ty.clone(), O::reg(format!("v{}", val_id.0)), 0),
    );
    text.assign(
        len_reg.clone(),
        I::extract(ty, O::reg(format!("v{}", val_id.0)), 1),
    );
    (O::reg(ptr_reg), O::reg(len_reg))
}

/// Assigns the `double` a native call returns (`call`) to `v{dest}`. A
/// `FLOAT32` destination takes it as `float`: a member declared `FLOAT32`
/// returns a value of that type, which the conversion keeps exactly.
pub(crate) fn assign_float_result(
    text: &mut crate::ir::LlvmModule,
    dest: u32,
    call: I,
    destination: ValueId,
    analysis: &LoweringAnalysis<'_>,
) {
    if matches!(
        analysis.values.get(&destination),
        Some(Type::Float(bn_types::FloatType::Float32))
    ) {
        let result = format!("nbflt{dest}");
        text.assign(&result, call);
        text.assign(
            format!("v{dest}"),
            I::cast(CastOp::FPTrunc, T::Double, O::reg(result), T::Float),
        );
    } else {
        text.assign(format!("v{dest}"), call);
    }
}

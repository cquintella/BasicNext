// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! A call of a library member whose failures stop: the `stop` result
//! convention (`T|stop:ID+ID`), crossing as `T OR Error` (an `i32` status and
//! the value through the last parameter), and `FLOAT OR NA`, crossing as
//! `T OR NA OR Error` (the value, then an `NA` flag). A non-zero status stops
//! the program at the call:
//! `bn_rt_library_stop` records the declared id the report names (or
//! `LIBRARY_CONTRACT_BROKEN`), and the site prints the text rendered here with
//! the member's name, as `bni` prints it.

use bn_diag::DiagId;
use bn_ir::binding::{AbiType, MemberBinding, NativeBinding, ResultConvention};

use super::{LoweringAnalysis, ValueId};
use crate::ir::{
    ExternalSignature, ICmpCond, InstSink as _, LlvmInst as I, LlvmOperand as O, LlvmType as T,
};
use crate::native_args::{
    CallSite, assign_address_result, assign_float_result, assign_handle_result,
    assign_integer_result,
};

/// Records the failure of a `stop` call (`bn_rt::library_stop_abi`).
const LIBRARY_STOP: &str = "bn_rt_library_stop";
/// Joins the declared ids in the call's constant.
const DECLARED_SEPARATOR: &str = "+";

/// The C type of the out-parameter of a `stop` member returning `value`, and
/// the value the caller initialises it with.
fn slot_of(value: AbiType) -> (T, O) {
    match value {
        AbiType::Int32 | AbiType::Boolean => (T::I32, O::int(0)),
        AbiType::Int64 | AbiType::Handle => (T::I64, O::int(0)),
        AbiType::Float64 => (T::Double, O::float(0.0)),
        _ => (T::Ptr, O::null()),
    }
}

/// How a stop names `binding`: its library and member, `Lib.Member`.
fn member_name(module: &bn_ir::Module, binding: &NativeBinding) -> Option<String> {
    module.library_bindings.iter().find_map(|(id, table)| {
        let library = module.standard_library_of(*id)?;
        table
            .members
            .iter()
            .find_map(|(member, recorded)| match recorded {
                MemberBinding::Native(native) if std::ptr::eq(native, binding) => {
                    Some(bn_diag::library_stop::member_name(library, member))
                }
                _ => None,
            })
    })
}

/// Lowers the call of `binding` (a `ValueOrStop` or `VoidOrStop` record, or a `ValueOrNa` one,
/// which also passes an `NA` flag after the value) whose arguments are
/// `call_args`; `context` is the program context the call passes, if any
/// (value-memory-abi.md, "Native member result statuses").
pub(crate) fn lower_stop_call(
    text: &mut crate::ir::LlvmModule,
    site: &mut CallSite<'_>,
    target: (ValueId, u32),
    binding: &NativeBinding,
    mut call_args: Vec<(T, O)>,
    context: Option<O>,
    analysis: &LoweringAnalysis<'_>,
) {
    let (destination, dest) = target;
    // A `VoidOrStop` member passes no out-slot: only its status crosses.
    let (value, not_available) = match binding.result {
        ResultConvention::ValueOrStop(value) => (Some(value), false),
        ResultConvention::VoidOrStop => (None, false),
        ResultConvention::ValueOrNa(value) => (Some(value), true),
        _ => return,
    };
    let member = member_name(analysis.module, binding).unwrap_or_default();
    let member = member.as_str();
    let slot = format!("nbout{dest}");
    let slot_ty = value.map(|value| {
        let (slot_ty, init) = slot_of(value);
        text.entry_alloca(&slot, slot_ty.clone());
        text.emit(I::store(slot_ty.clone(), init, O::reg(&slot)));
        call_args.push((T::Ptr, O::reg(&slot)));
        slot_ty
    });
    let na_slot = format!("nbna_out{dest}");
    if not_available {
        text.entry_alloca(&na_slot, T::I8);
        text.emit(I::store(T::I8, O::int(0), O::reg(&na_slot)));
        call_args.push((T::Ptr, O::reg(&na_slot)));
    }
    let status = format!("nbrc{dest}");
    text.assign(&status, I::call(T::I32, &binding.symbol, call_args));

    // A successful call must not publish a null native handle. Route a zero
    // handle through the existing undeclared-stop contract diagnostic.
    let effective_status = if value == Some(AbiType::Handle) {
        let handle = format!("nbh{dest}");
        text.assign(&handle, I::load(T::I64, O::reg(&slot)));
        let missing = format!("nbhzero{dest}");
        text.assign(
            &missing,
            I::icmp(ICmpCond::Eq, T::I64, O::reg(handle), O::int(0)),
        );
        let effective = format!("nbstatus{dest}");
        text.assign(
            &effective,
            I::select(O::reg(missing), T::I32, O::int(1), O::reg(&status)),
        );
        O::reg(effective)
    } else {
        O::reg(&status)
    };

    let declared = binding
        .stops
        .iter()
        .map(|id| id.code())
        .collect::<Vec<_>>()
        .join(DECLARED_SEPARATOR);
    text.declare_external(ExternalSignature {
        name: LIBRARY_STOP.to_string(),
        ret: T::Void,
        params: vec![T::Ptr, T::I32, T::Ptr],
        variadic: false,
    });
    text.emit(I::call(
        T::Void,
        LIBRARY_STOP,
        vec![
            (T::Ptr, context.unwrap_or_else(O::null)),
            (T::I32, effective_status.clone()),
            (
                T::Ptr,
                O::global(crate::traps::stop_call_symbol(
                    site.state, member, &declared,
                )),
            ),
        ],
    ));
    let failed = format!("nbstop{dest}");
    text.assign(
        &failed,
        I::icmp(ICmpCond::Ne, T::I32, effective_status, O::int(0)),
    );
    // Inside a library member written in BN, the runtime names the member the
    // program called (error.md; BDFL decision, 2026-12-26).
    let called = (site.state.library_body.as_ref()).map(|_| crate::traps::called_member_slot());
    let named = called.as_deref().unwrap_or(member);
    let mut entries = binding
        .stops
        .iter()
        .map(|id| {
            (
                *id,
                bn_diag::library_stop::facts(*id, named).unwrap_or_default(),
            )
        })
        .collect::<Vec<_>>();
    // The broken contract's `detail` is what the library reported: a slot the
    // runtime fills.
    entries.push((DiagId::LIBRARY_CONTRACT_BROKEN, Vec::new()));
    let set = crate::traps::trap_set_symbol_with_facts(site.state, &entries);
    let ok = crate::names::take_continuation(site.block_id, site.state);
    crate::traps::emit_set_trap(text, site.block_id, site.state, &O::reg(&failed), ok, set);

    let (Some(value), Some(slot_ty)) = (value, slot_ty) else {
        return;
    };
    if not_available {
        let loaded = format!("nbval{dest}");
        text.assign(&loaded, I::load(slot_ty, O::reg(&slot)));
        let flag = format!("nbrawna{dest}");
        text.assign(&flag, I::load(T::I8, O::reg(&na_slot)));
        let is_na = format!("nbna{dest}");
        text.assign(
            &is_na,
            I::icmp(ICmpCond::Ne, T::I8, O::reg(flag), O::int(0)),
        );
        super::native_call::assign_float_or_na(text, dest, &loaded, &is_na);
        return;
    }
    let load = I::load(slot_ty.clone(), O::reg(&slot));
    match value {
        AbiType::Int32 => {
            assign_integer_result(text, site, dest, load, T::I32, destination, analysis);
        }
        AbiType::Int64 => {
            assign_integer_result(text, site, dest, load, T::I64, destination, analysis);
        }
        AbiType::Boolean => {
            let flag = format!("nbval{dest}");
            text.assign(&flag, load);
            text.assign(
                format!("v{dest}"),
                I::icmp(ICmpCond::Ne, T::I32, O::reg(flag), O::int(0)),
            );
        }
        AbiType::Float64 => assign_float_result(text, dest, load, destination, analysis),
        AbiType::Handle => {
            let handle = format!("nbh{dest}");
            assign_handle_result(text, dest, O::reg(handle), destination, analysis);
        }
        AbiType::Address => assign_address_result(text, dest, load),
        _ => text.assign(format!("v{dest}"), load),
    }
}

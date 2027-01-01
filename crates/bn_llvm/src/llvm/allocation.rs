// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

// Allocation of objects, `Error` records and regions (`NEW`).
#![allow(
    clippy::wildcard_imports,
    clippy::match_same_arms,
    clippy::too_many_arguments
)]
use super::*;
use super::{arc_ops::library_ownership, native_call};
use crate::ir::{
    BinaryOp, CastOp, ICmpCond, InstSink as _, LlvmInst as I, LlvmOperand as O, LlvmType as T,
};
use crate::layout::handle_result_ty;
use crate::names::value_reg as v;
use crate::vectors::*;

pub(crate) fn emit_allocate(
    text: &mut crate::ir::LlvmModule,
    site: &mut crate::native_args::CallSite<'_>,
    module: &Module,
    destination: ValueId,
    arguments: &[ValueId],
    ty: &Type,
    analysis: &LoweringAnalysis<'_>,
    object_bytes: u64,
) {
    let dest = destination.0;
    let r = |name: &str| O::reg(format!("{name}{dest}"));
    if matches!(ty, Type::Named(name) if name == "FS.File") {
        // `NEW FS.File()` is a file that was never opened (host.md): a runtime
        // handle whose methods, Close aside, return `Error(FS.CLOSED)`.
        let union = handle_result_ty();
        text.entry_alloca(format!("fsnewout{dest}"), T::I64);
        text.emit(I::store(T::I64, O::int(0), r("fsnewout")));
        let call = I::call(T::I32, "bn_rt_file_new", vec![(T::Ptr, r("fsnewout"))]);
        text.assign(format!("fsnewrc{dest}"), call);
        text.assign(format!("fsnewhandle{dest}"), I::load(T::I64, r("fsnewout")));
        let head = I::insert(union.clone(), O::undef(), T::I1, O::bool(false), 0);
        text.assign(format!("fsnew0{dest}"), head);
        let null = I::insert(union.clone(), r("fsnew0"), T::Ptr, O::null(), 1);
        text.assign(format!("fsnew1{dest}"), null);
        let handle = I::insert(union, r("fsnew1"), T::I64, r("fsnewhandle"), 2);
        text.assign(format!("v{dest}"), handle);
        return;
    }
    if let Some((module_id, name)) = library_ownership::module_and_name(ty)
        && let Some(table) = module.library_bindings.get(&module_id)
        && let Some(bn_ir::binding::MemberBinding::Native(binding)) =
            table.member(&bn_ir::names::constructor_name(name))
    {
        native_call::lower_native_call(text, site, destination, binding, arguments, analysis);
        return;
    }
    if let Type::Pointer { element, .. } = ty {
        let elem_ty = llvm_type(element).expect("validated allocate element");
        let elem_bytes: u64 = match elem_ty {
            T::I8 => 1,
            T::I16 => 2,
            T::I32 | T::Float => 4,
            T::I64 | T::Double | T::Ptr => 8,
            _ => 4,
        };
        let count = if let Some(len_value) = arguments.first().copied() {
            let len_ty = analysis
                .values
                .get(&len_value)
                .expect("validated allocate length type");
            let width = llvm_type(len_ty).expect("validated allocate length type");
            if width == T::I128 {
                v(len_value)
            } else {
                let widen = if crate::type_names::is_unsigned(len_ty) {
                    CastOp::ZExt
                } else {
                    CastOp::SExt
                };
                text.assign(
                    format!("alloccount{dest}"),
                    I::cast(widen, width, v(len_value), T::I128),
                );
                r("alloccount")
            }
        } else {
            O::int128(1)
        };
        emit_region_size_checks(text, site, dest, &count, elem_bytes);
        // The checks leave a count that fits `INTEGER`, the region's length.
        text.assign(
            format!("alloclen32{dest}"),
            I::cast(CastOp::Trunc, T::I128, count, T::I32),
        );
        let length = r("alloclen32");
        let wide = I::cast(CastOp::ZExt, T::I32, length.clone(), T::I64);
        text.assign(format!("alloclen{dest}"), wide);
        let bytes = I::binary(BinaryOp::Mul, T::I64, r("alloclen"), O::uint(elem_bytes));
        text.assign(format!("allocbytes{dest}"), bytes);
        // Region header (`REGION_HEADER_BYTES`) precedes the elements so the region
        // is counted by the ARC core as an object is.
        let header = O::uint(REGION_HEADER_BYTES);
        let texts = region_runtime::holds_texts(element);
        let before = if texts {
            region_runtime::COUNT_BYTES
        } else {
            0
        };
        let extra = O::uint(REGION_HEADER_BYTES + before);
        let all = I::binary(BinaryOp::Add, T::I64, r("allocbytes"), extra);
        text.assign(format!("allocall{dest}"), all);
        let args = vec![(T::I64, O::int(1)), (T::I64, r("allocall"))];
        let raw = if texts { "allocraw" } else { "allocbase" };
        text.assign(format!("{raw}{dest}"), I::call(T::Ptr, "calloc", args));
        let failed = I::icmp(ICmpCond::Eq, T::Ptr, r(raw), O::null());
        text.assign(format!("allocnull{dest}"), failed);
        traps::emit_trap(
            text,
            site.block_id,
            site.state,
            &r("allocnull"),
            format!("allocreserved{dest}"),
            bn_diag::DiagId::ALLOCATION_TOO_LARGE,
            vec![("detail", memory_fact("allocation.not_reserved"))],
        );
        if texts {
            region_runtime::emit_new(
                text,
                site.state,
                &format!("alloc{dest}"),
                (&r(raw), &format!("allocbase{dest}")),
                &r("alloclen"),
            );
        }
        let elements = I::gep(T::I8, r("allocbase"), vec![(T::I64, header)]);
        text.assign(format!("allocptr{dest}"), elements);
        emit_fat(
            text,
            format!("allocfat{dest}"),
            format!("v{dest}"),
            r("allocptr"),
            length,
        );
        return;
    }
    let bytes = object_bytes.max(u64::from(OBJECT_HEADER_BYTES) + 4);
    let args = vec![(T::I64, O::int(1)), (T::I64, O::uint(bytes))];
    text.assign(format!("v{dest}"), I::call(T::Ptr, "calloc", args));
    let r = |prefix: &str| O::reg(format!("{prefix}{dest}"));
    text.assign(
        format!("allocnull{dest}"),
        I::icmp(ICmpCond::Eq, T::Ptr, O::reg(format!("v{dest}")), O::null()),
    );
    traps::emit_trap(
        text,
        site.block_id,
        site.state,
        &r("allocnull"),
        format!("allocreserved{dest}"),
        bn_diag::DiagId::ALLOCATION_TOO_LARGE,
        vec![("detail", memory_fact("allocation.not_reserved"))],
    );
}

/// A catalog text of the `memory` domain as a trap fact.
fn memory_fact(key: &str) -> Fact {
    Fact::Text(bn_catalog::text("memory", key).into())
}

/// The size rule of `NEW T[n]` (`bn_core_memory::region_length`, shared with `bni`)
/// before the allocation: the runtime records the failure and the site
/// reports it. `count` is an `i128`.
fn emit_region_size_checks(
    text: &mut crate::ir::LlvmModule,
    site: &mut crate::native_args::CallSite<'_>,
    dest: u32,
    count: &O,
    elem_bytes: u64,
) {
    let low = format!("alloccountlo{dest}");
    text.assign(&low, I::cast(CastOp::Trunc, T::I128, count.clone(), T::I64));
    let upper = format!("alloccounthi128_{dest}");
    let shift = I::binary(BinaryOp::LShr, T::I128, count.clone(), O::int128(64));
    text.assign(&upper, shift);
    let high = format!("alloccounthi{dest}");
    text.assign(
        &high,
        I::cast(CastOp::Trunc, T::I128, O::reg(&upper), T::I64),
    );
    let call =
        crate::runtime_abi::REGION_LENGTH.call([O::reg(&low), O::reg(&high), O::uint(elem_bytes)]);
    let status = format!("allocrule{dest}");
    text.assign(&status, call);
    let failed = format!("allocrulefailed{dest}");
    text.assign(
        &failed,
        I::icmp(ICmpCond::Ne, T::I32, O::reg(&status), O::int(0)),
    );
    traps::emit_failure_trap(
        text,
        site.block_id,
        site.state,
        &O::reg(&failed),
        format!("allocruleok{dest}"),
        &[
            bn_diag::DiagId::ALLOCATION_SIZE_INVALID,
            bn_diag::DiagId::ALLOCATION_TOO_LARGE,
        ],
    );
}

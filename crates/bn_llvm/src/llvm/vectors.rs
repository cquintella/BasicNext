// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

// Vectors, objects, and members: allocation, indexing with bounds checks,
// member access, and release of vectors and objects (`IS` tests: is_emission.rs).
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
use crate::layout::{AlternativeLayout, handle_result_ty, vector_ty};
#[path = "nested_vectors.rs"]
mod nested_vectors;
pub(crate) use nested_vectors::{NEST_ELEMENTS_FIELD, Nest, emit_vector_length, nest};
#[path = "is_emission.rs"]
mod is_emission;
pub(crate) use is_emission::emit_is;

/// The register of a value (`%v<id>`).
use crate::names::value_reg as v;

const MEMSET: &str = "llvm.memset.p0.i64";

pub(crate) fn free(text: &mut crate::ir::LlvmModule, pointer: O) {
    text.emit(I::call(T::Void, "free", vec![(T::Ptr, pointer)]));
}

pub(crate) fn memcpy(text: &mut crate::ir::LlvmModule, target: O, source: O, bytes: O) {
    let args = vec![
        (T::Ptr, target),
        (T::Ptr, source),
        (T::I64, bytes),
        (T::I1, O::bool(false)),
    ];
    text.emit(I::call(T::Void, "llvm.memcpy.p0.p0.i64", args));
}

/// `%{name}0 = { ptr, i32 }` holding `pointer`, then `%{name}` with `length`
/// (`name0` is spelled `{name}0` or `{name}0_` per caller).
pub(crate) fn emit_fat(
    text: &mut crate::ir::LlvmModule,
    first: String,
    name: String,
    pointer: O,
    length: O,
) {
    let fat = vector_ty();
    text.assign(
        &first,
        I::insert(fat.clone(), O::undef(), T::Ptr, pointer, 0),
    );
    text.assign(name, I::insert(fat, O::reg(first), T::I32, length, 1));
}

pub(crate) fn emit_vector(
    text: &mut crate::ir::LlvmModule,
    module: &Module,
    destination: ValueId,
    elements: &[ValueId],
    ty: &Type,
    analysis: &LoweringAnalysis<'_>,
) {
    let Type::Vector {
        element,
        dimensions,
    } = ty
    else {
        unreachable!("validated vector type");
    };
    let stored_type = if dimensions.len() == 1 {
        element.as_ref().clone()
    } else {
        Type::Vector {
            element: element.clone(),
            dimensions: dimensions[1..].to_vec(),
        }
    };
    let elem = llvm_type(&stored_type).expect("validated vector element");
    let len = u32::try_from(dimensions[0]).unwrap_or(0);
    let array = T::Array(len as usize, Box::new(elem.clone()));
    let dest = destination.0;
    let data = O::reg(format!("vecdata{dest}"));
    let at = |index: u64| vec![(T::I32, O::int(0)), (T::I32, O::uint(index))];
    for (index, element_id) in elements.iter().enumerate() {
        let slot = format!("vecslot{dest}_{index}");
        let gep = I::gep(array.clone(), data.clone(), at(index as u64));
        text.assign(&slot, gep);
        let source_ty = analysis
            .values
            .get(element_id)
            .expect("validated vector element value");
        if let Some(owner) = struct_owner(module, &stored_type) {
            struct_elements::emit_literal_element(text, &owner, O::reg(slot), v(*element_id));
            continue;
        }
        let operand = coerce_to_type(text, module, *element_id, source_ty, &stored_type);
        text.emit(I::store(elem.clone(), operand, O::reg(slot)));
    }
    text.assign(format!("vecptr{dest}"), I::gep(array, data, at(0)));
    let pointer = O::reg(format!("vecptr{dest}"));
    emit_fat(
        text,
        format!("vecfat{dest}"),
        format!("v{dest}"),
        pointer,
        O::uint(u64::from(len)),
    );
}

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

pub(crate) fn emit_store_object_class(
    text: &mut crate::ir::LlvmModule,
    object: ValueId,
    class_global: &str,
) {
    text.emit(I::store(T::Ptr, O::global(class_global), v(object)));
}

/// Stores `value` into the field at `field_offset` of `object`. Under
/// Deep-copies a vector value into `dest_ptr`, releasing the previous buffer held in `dest_ptr`.
pub(crate) fn emit_vector_field_store(
    text: &mut crate::ir::LlvmModule,
    module: &Module,
    dest_ptr: O,
    source_val: O,
    field_ty: &Type,
    defer_previous_free: bool,
    state: &mut EmissionState,
) {
    let tag = state.continuation_count;
    state.continuation_count += 1;
    let structs = struct_elements::elements(module, field_ty);
    if let Some((storage, _)) = struct_elements::storage_of(module, field_ty)
        .filter(|_| structs.is_some() || nest(field_ty).is_some())
    {
        let size_ptr = format!("vcopy_nsizeptr_{tag}");
        text.assign(
            &size_ptr,
            I::gep(storage, O::null(), vec![(T::I32, O::int(1))]),
        );
        text.assign(
            format!("vcopy_bytes_{tag}"),
            I::cast(CastOp::PtrToInt, T::Ptr, O::reg(&size_ptr), T::I64),
        );
        text.declare_external(crate::ir::abi::ExternalSignature {
            name: crate::runtime_abi::ALLOC_CHECKED.name.to_string(),
            ret: T::Ptr,
            params: vec![T::I64],
            variadic: false,
        });
        text.declare_external(crate::ir::abi::ExternalSignature {
            name: "bn_rt_vector_nest".to_string(),
            ret: T::Void,
            params: vec![T::Ptr, T::Ptr, T::Ptr, T::Ptr, T::I32, T::I64],
            variadic: false,
        });
        text.assign(
            format!("vcopy_buf_{tag}"),
            I::call(
                T::Ptr,
                crate::runtime_abi::ALLOC_CHECKED.name,
                vec![(T::I64, O::reg(format!("vcopy_bytes_{tag}")))],
            ),
        );
        text.assign(
            format!("vcopy_src_{tag}"),
            I::extract(vector_ty(), source_val.clone(), 0),
        );
        text.assign(
            format!("vcopy_len_{tag}"),
            I::extract(vector_ty(), source_val, 1),
        );
        let buffer = O::reg(format!("vcopy_buf_{tag}"));
        let source = O::reg(format!("vcopy_src_{tag}"));
        if let Some(structs) = &structs {
            structs.emit_new(text, &buffer);
        }
        emit_copy_elements(text, module, field_ty, buffer, source);
        text.assign(
            format!("vcopy_old_{tag}"),
            I::load(vector_ty(), dest_ptr.clone()),
        );
        let old = I::extract(vector_ty(), O::reg(format!("vcopy_old_{tag}")), 0);
        text.assign(format!("vcopy_oldptr_{tag}"), old);
        if !defer_previous_free {
            free_vector(
                text,
                module,
                field_ty,
                &format!("vcopy_old_{tag}"),
                O::reg(format!("vcopy_oldptr_{tag}")),
            );
        }
        emit_fat(
            text,
            format!("vcopy_fat0_{tag}"),
            format!("vcopy_fat_{tag}"),
            O::reg(format!("vcopy_buf_{tag}")),
            O::reg(format!("vcopy_len_{tag}")),
        );
        text.emit(I::store(
            vector_ty(),
            O::reg(format!("vcopy_fat_{tag}")),
            dest_ptr,
        ));
        return;
    }
    let Type::Vector { element, .. } = field_ty else {
        unreachable!(
            "{}",
            bn_catalog::text("llvm", "msg.vector_field_store_on_non_vector_type")
        )
    };
    let element_llvm = llvm_type(element).expect("validated vector field element");
    let fat = source_val;
    text.assign(
        format!("vcopy_src_{tag}"),
        I::extract(vector_ty(), fat.clone(), 0),
    );
    text.assign(format!("vcopy_len_{tag}"), I::extract(vector_ty(), fat, 1));
    let wide = I::cast(
        CastOp::ZExt,
        T::I32,
        O::reg(format!("vcopy_len_{tag}")),
        T::I64,
    );
    text.assign(format!("vcopy_len64_{tag}"), wide);
    let element_bytes: u64 = match element_llvm {
        T::I1 | T::I8 => 1,
        T::I16 => 2,
        T::I32 | T::Float => 4,
        T::I64 | T::Double | T::Ptr => 8,
        _ => unreachable!("validated scalar vector field element"),
    };
    let bytes = I::binary(
        BinaryOp::Mul,
        T::I64,
        O::reg(format!("vcopy_len64_{tag}")),
        O::uint(element_bytes),
    );
    text.assign(format!("vcopy_bytes_{tag}"), bytes);
    let copy = I::call(
        T::Ptr,
        "malloc",
        vec![(T::I64, O::reg(format!("vcopy_bytes_{tag}")))],
    );
    text.assign(format!("vcopy_buf_{tag}"), copy);
    memcpy(
        text,
        O::reg(format!("vcopy_buf_{tag}")),
        O::reg(format!("vcopy_src_{tag}")),
        O::reg(format!("vcopy_bytes_{tag}")),
    );
    text.assign(
        format!("vcopy_old_{tag}"),
        I::load(vector_ty(), dest_ptr.clone()),
    );
    let old = I::extract(vector_ty(), O::reg(format!("vcopy_old_{tag}")), 0);
    text.assign(format!("vcopy_oldptr_{tag}"), old);
    if !defer_previous_free {
        free(text, O::reg(format!("vcopy_oldptr_{tag}")));
    }
    emit_fat(
        text,
        format!("vcopy_fat0_{tag}"),
        format!("vcopy_fat_{tag}"),
        O::reg(format!("vcopy_buf_{tag}")),
        O::reg(format!("vcopy_len_{tag}")),
    );
    text.emit(I::store(
        vector_ty(),
        O::reg(format!("vcopy_fat_{tag}")),
        dest_ptr,
    ));
}

/// Stages a STRUCT replacement before transferring the old storage to the IR.
pub(crate) fn emit_struct_replacement(
    text: &mut crate::ir::LlvmModule,
    module: &Module,
    owner: &str,
    destination: O,
    source: O,
    previous: Option<ValueId>,
    state: &mut EmissionState,
) {
    let bytes = class_instance_bytes(module, owner);
    let size = usize::try_from(bytes).expect("validated STRUCT size fits usize");
    let tag = state.continuation_count;
    state.continuation_count += 1;
    let staging = format!("structreplace{tag}");
    text.entry_alloca(&staging, T::Array(size, Box::new(T::I8)));
    let copy = arc_runtime::struct_copy_storage_witness_name(owner);
    text.emit(I::call(
        T::Void,
        &copy,
        vec![(T::Ptr, O::reg(&staging)), (T::Ptr, source)],
    ));
    if let Some(previous) = previous {
        let snapshot = format!("v{}", previous.0);
        text.entry_alloca(&snapshot, T::Array(size, Box::new(T::I8)));
        text.emit(I::call(
            T::Void,
            crate::runtime_abi::memmove().name,
            vec![
                (T::Ptr, O::reg(snapshot)),
                (T::Ptr, destination.clone()),
                (T::I64, O::uint(bytes)),
                (T::I1, O::bool(false)),
            ],
        ));
    } else {
        let dispose = arc_runtime::struct_destroy_storage_witness_name(owner);
        text.emit(I::call(
            T::Void,
            &dispose,
            vec![(T::Ptr, destination.clone())],
        ));
    }
    text.emit(I::call(
        T::Void,
        crate::runtime_abi::memmove().name,
        vec![
            (T::Ptr, destination),
            (T::Ptr, O::reg(staging)),
            (T::I64, O::uint(bytes)),
            (T::I1, O::bool(false)),
        ],
    ));
}

/// Stores a value in a member, returning its previous content when requested.
#[allow(clippy::too_many_arguments)]
pub(crate) fn emit_set_member(
    text: &mut crate::ir::LlvmModule,
    module: &Module,
    object: ValueId,
    field_offset: u32,
    value: ValueId,
    value_ty: &Type,
    field_ty: &Type,
    previous: Option<ValueId>,
    weak: bool,
    state: &mut EmissionState,
) {
    let llvm_ty = llvm_type(field_ty).expect("validated member type");
    let mut value_op = coerce_to_type(text, module, value, value_ty, field_ty);
    let member_name = crate::fresh(state, "setmbrptr");
    let member = O::reg(&member_name);
    let offset = vec![(T::I32, O::uint(u64::from(field_offset)))];
    text.assign(member_name, I::gep(T::I8, v(object), offset));
    if let Some(owner) = struct_owner(module, field_ty) {
        emit_struct_replacement(text, module, &owner, member, value_op, previous, state);
        return;
    }
    if let Some(previous) = previous {
        text.assign(
            format!("v{}", previous.0),
            I::load(llvm_ty.clone(), member.clone()),
        );
    }
    if crate::alternative_vectors::has_field_storage(module, field_ty) {
        crate::alternative_vectors::store(
            text,
            module,
            member,
            value_op,
            field_ty,
            previous.is_some(),
        );
        return;
    }
    if matches!(field_ty, Type::Vector { .. }) {
        let defer = previous.is_some();
        emit_vector_field_store(text, module, member, value_op, field_ty, defer, state);
        return;
    }
    if weak {
        value_op = arc_ops::weak_store_operand(text, &value_op, state);
    }
    text.emit(I::store(llvm_ty, value_op, member));
}

pub(crate) fn emit_member(
    text: &mut crate::ir::LlvmModule,
    module: &Module,
    block_id: BlockId,
    destination: ValueId,
    object: ValueId,
    field_offset: u32,
    field_ty: &Type,
    weak: bool,
    state: &mut EmissionState,
) {
    let llvm_ty = llvm_type(field_ty).expect("validated member type");
    let dest = destination.0;
    let null = I::icmp(ICmpCond::Eq, T::Ptr, v(object), O::null());
    text.assign(format!("membernull{dest}"), null);
    let live = take_continuation(block_id, state);
    emit_trap(
        text,
        block_id,
        state,
        &O::reg(format!("membernull{dest}")),
        live,
        bn_diag::DiagId::USE_AFTER_RELEASE,
        vec![("detail", Fact::Text("binding was released".into()))],
    );
    let member = O::reg(format!("mbrptr{dest}"));
    let offset = vec![(T::I32, O::uint(u64::from(field_offset)))];
    text.assign(format!("mbrptr{dest}"), I::gep(T::I8, v(object), offset));
    if weak {
        // A weak field stores the core id (see `weak_ref::weak_read`).
        text.assign(format!("weakfield{dest}"), I::load(T::Ptr, member));
        crate::weak_ref::weak_read(
            text,
            &format!("v{dest}"),
            &O::reg(format!("weakfield{dest}")),
        );
    } else if is_struct_type(module, field_ty) {
        text.assign(
            format!("v{dest}"),
            I::gep(T::I8, member, vec![(T::I32, O::int(0))]),
        );
    } else {
        text.assign(format!("v{dest}"), I::load(llvm_ty, member));
    }
}

/// Frees the heap buffer of a vector field taken during class field release.
pub(crate) fn emit_free_vector_buffer(
    text: &mut crate::ir::LlvmModule,
    module: &Module,
    value: ValueId,
    ty: &Type,
) {
    let n = value.0;
    text.assign(format!("delptr{n}"), I::extract(vector_ty(), v(value), 0));
    free_vector(
        text,
        module,
        ty,
        &format!("del{n}"),
        O::reg(format!("delptr{n}")),
    );
}

/// Frees `buffer`, the heap storage of a vector of type `ty`, with the vectors
/// inside its elements. `tag` names the registers and must be fresh.
pub(crate) fn free_vector(
    text: &mut crate::ir::LlvmModule,
    module: &Module,
    ty: &Type,
    tag: &str,
    buffer: O,
) {
    let (registers, call) = free_steps(module, ty, tag, buffer);
    for (register, value) in registers {
        text.assign(register, value);
    }
    text.emit(call);
}

/// The instructions of [`free_vector`]: the registers to assign and the call.
pub(crate) fn free_steps(
    module: &Module,
    ty: &Type,
    tag: &str,
    buffer: O,
) -> (Vec<(String, I)>, I) {
    match struct_elements::elements(module, ty) {
        Some(elements) => elements.free(tag, buffer),
        None => (Vec::new(), I::call(T::Void, "free", vec![(T::Ptr, buffer)])),
    }
}

pub(crate) fn emit_vector_index(
    text: &mut crate::ir::LlvmModule,
    block_id: BlockId,
    destination: ValueId,
    object: O,
    index: ValueId,
    index_ty: &Type,
    ty: &Type,
    context: &'static str,
    state: &mut EmissionState,
) {
    let elem_ty = llvm_type(ty).expect("validated index element");
    let dest = destination.0;
    let r = |name: &str| O::reg(format!("vec{name}{dest}"));
    let ok = take_continuation(block_id, state);
    let index = lower_index(text, index, index_ty);
    text.assign(
        format!("vecptr{dest}"),
        I::extract(vector_ty(), object.clone(), 0),
    );
    text.assign(format!("veclen{dest}"), I::extract(vector_ty(), object, 1));
    if context == "region" {
        emit_null_region_check(text, block_id, state, &r("ptr"));
    }
    emit_index_check(text, block_id, state, &index, &r("len"), ok, context);
    let slot = I::gep(elem_ty.clone(), r("ptr"), vec![(T::I32, index.at)]);
    text.assign(format!("vecslot{dest}"), slot);
    text.assign(format!("v{dest}"), I::load(elem_ty, r("slot")));
    state.needs_numeric_overflow_trap = true;
}

pub(crate) fn emit_optional_float_default(text: &mut crate::ir::LlvmModule, destination: ValueId) {
    let dest = destination.0;
    let optional = T::struct_of([T::I1, T::Double]);
    let flag = I::insert(optional.clone(), O::undef(), T::I1, O::bool(false), 0);
    text.assign(format!("na{dest}"), flag);
    let na = O::reg(format!("na{dest}"));
    let value = I::insert(optional, na, T::Double, O::float(0.0), 1);
    text.assign(format!("v{dest}"), value);
}

pub(crate) fn extract_optional_float(
    text: &mut crate::ir::LlvmModule,
    destination: ValueId,
    value: ValueId,
) {
    let optional = T::struct_of([T::I1, T::Double]);
    text.assign(
        format!("v{}", destination.0),
        I::extract(optional, v(value), 1),
    );
}

/// Whether `ty` is a dynamically sized vector (`bn_types::RUNTIME_DIMENSION` dimension).
pub(crate) fn is_dynamic_vector(ty: &Type) -> bool {
    matches!(ty, Type::Vector { dimensions, .. } if dimensions.contains(&bn_types::RUNTIME_DIMENSION))
}

/// The storage of a fixed vector and its outermost count: `[count x element]`
/// for one dimension, the block of [`nested_vectors`] for more.
pub(crate) fn fixed_vector_array(ty: &Type) -> Option<(T, u64)> {
    let Type::Vector {
        element,
        dimensions,
    } = ty
    else {
        return None;
    };
    let [count] = dimensions.as_slice() else {
        return nest(ty).map(|nest| (nest.storage(), nest.count()));
    };
    let length = usize::try_from(*count)
        .ok()
        .filter(|_| *count != bn_types::RUNTIME_DIMENSION)?;
    Some((T::Array(length, Box::new(llvm_type(element)?)), *count))
}

/// Copies the elements of the fixed vector `ty` from `source` to the
/// storage `target`.
pub(crate) fn emit_copy_elements(
    text: &mut crate::ir::LlvmModule,
    module: &Module,
    ty: &Type,
    target: O,
    source: O,
) {
    if let Some(elements) = struct_elements::elements(module, ty) {
        elements.emit_copy(text, &target, source);
        return;
    }
    if let Some(nest) = nest(ty) {
        nest.emit_copy(text, &target, source);
        return;
    }
    let Some((array, _)) = fixed_vector_array(ty) else {
        return;
    };
    emit_move(text, &array, target, source);
}

/// Copies the elements of the vector that starts at `source` over those of the
/// element at `target` of a vector of more dimensions: its rows stay.
pub(crate) fn emit_store_elements(
    text: &mut crate::ir::LlvmModule,
    module: &Module,
    ty: &Type,
    target: O,
    source: O,
) {
    match (nest(ty), struct_elements::elements(module, ty)) {
        (Some(nest), Some(elements)) => elements.emit_store(text, &nest, target, source),
        (Some(nest), None) => nest.emit_store(text, target, source),
        (None, _) => emit_copy_elements(text, module, ty, target, source),
    }
}

/// The size of one `block`, which the target decides.
pub(crate) fn emit_size(text: &mut crate::ir::LlvmModule, block: &T) -> O {
    let tag = text.fresh_tag();
    let size = I::gep(block.clone(), O::null(), vec![(T::I32, O::int(1))]);
    text.assign(format!("vsize{tag}"), size);
    let size = O::reg(format!("vsize{tag}"));
    text.assign(
        format!("vbytes{tag}"),
        I::cast(CastOp::PtrToInt, T::Ptr, size, T::I64),
    );
    O::reg(format!("vbytes{tag}"))
}

/// Moves the bytes of one `block`.
pub(crate) fn emit_move(text: &mut crate::ir::LlvmModule, block: &T, target: O, source: O) {
    let bytes = emit_size(text, block);
    emit_move_bytes(text, target, source, bytes);
}

pub(crate) fn emit_move_bytes(text: &mut crate::ir::LlvmModule, target: O, source: O, bytes: O) {
    let args = vec![
        (T::Ptr, target),
        (T::Ptr, source),
        (T::I64, bytes),
        (T::I1, O::bool(false)),
    ];
    text.emit(I::call(T::Void, crate::runtime_abi::memmove().name, args));
}

/// Zeroes the bytes of the `block` at `target`. A type of the program decides
/// how large a block is, and LLVM takes minutes over a `store` of a large one.
pub(crate) fn emit_zero(text: &mut crate::ir::LlvmModule, block: &T, target: O) {
    let bytes = emit_size(text, block);
    text.declare_external(crate::ir::abi::ExternalSignature {
        name: MEMSET.to_owned(),
        ret: T::Void,
        params: vec![T::Ptr, T::I8, T::I64, T::I1],
        variadic: false,
    });
    let args = vec![
        (T::Ptr, target),
        (T::I8, O::int(0)),
        (T::I64, bytes),
        (T::I1, O::bool(false)),
    ];
    text.emit(I::call(T::Void, MEMSET, args));
}

/// The elements a vector slot owns: a fixed vector is a value (`0.7.md`,
/// "value / copy semantics"), so a slot never points at another binding's
/// elements. `vprev` keeps a replaced content alive for its release when
/// the elements hold references.
pub(crate) fn emit_vector_storage(
    text: &mut crate::ir::LlvmModule,
    module: &Module,
    slot: usize,
    ty: &Type,
    references: bool,
    state: &mut EmissionState,
) {
    let (name, kept) = (format!("vstore{slot}"), format!("vprev{slot}"));
    if crate::alternative_vectors::has_member(ty) {
        crate::alternative_vectors::reserve(text, module, ty, &name, state);
        if references {
            crate::alternative_vectors::reserve(text, module, ty, &kept, state);
        }
        text.emit(I::store(
            general_alternative::layout(),
            O::zero_initializer(),
            O::reg(format!("s{slot}")),
        ));
        return;
    }
    let Some((array, count)) = fixed_vector_array(ty) else {
        return;
    };
    let storage = O::reg(&name);
    if struct_elements::reserve(text, module, &name, ty, state) {
        if references {
            struct_elements::reserve(text, module, &kept, ty, state);
        }
    } else {
        text.entry_alloca(name, array.clone());
        struct_elements::emit_new(text, module, ty, &storage);
        if references {
            text.entry_alloca(kept, array);
        }
    }
    emit_fat(
        text,
        format!("vinit{slot}"),
        format!("vinitlen{slot}"),
        storage,
        O::uint(count),
    );
    let fat = O::reg(format!("vinitlen{slot}"));
    text.emit(I::store(vector_ty(), fat, O::reg(format!("s{slot}"))));
}

/// Before a store replaces a vector whose elements hold references: moves
/// the old elements from `storage` to `previous` and points `binding` there,
/// so the `previous` load the IR releases reads the old content.
pub(crate) fn emit_vector_keep_previous(
    text: &mut crate::ir::LlvmModule,
    module: &Module,
    (storage, previous, binding): (&O, &O, &O),
    ty: &Type,
) {
    if crate::alternative_vectors::has_member(ty) {
        let tag = text.fresh_tag();
        let layout = general_alternative::layout();
        let old = format!("vpold{tag}");
        text.assign(&old, I::load(layout.clone(), binding.clone()));
        let moved = format!("vpfat{tag}");
        emit_vector_relocate(text, module, &O::reg(old), ty, previous, &moved);
        text.emit(I::store(layout, O::reg(moved), binding.clone()));
        return;
    }
    if fixed_vector_array(ty).is_some() {
        emit_copy_elements(text, module, ty, previous.clone(), storage.clone());
        let tag = text.fresh_tag();
        text.assign(format!("vpold{tag}"), I::load(vector_ty(), binding.clone()));
        let old = O::reg(format!("vpold{tag}"));
        let moved = I::insert(vector_ty(), old, T::Ptr, previous.clone(), 0);
        text.assign(format!("vpfat{tag}"), moved);
        let fat = O::reg(format!("vpfat{tag}"));
        text.emit(I::store(vector_ty(), fat, binding.clone()));
    }
}

/// Copies a vector or the active vector member of an alternative into its binding.
pub(crate) fn emit_binding_copy(
    text: &mut crate::ir::LlvmModule,
    module: &Module,
    storage: &O,
    value: &O,
    ty: &Type,
) -> Option<O> {
    if !matches!(ty, Type::Alternative(_)) {
        return emit_vector_copy(text, module, storage, value, ty);
    }
    let out = format!("vcbinding{}", text.fresh_tag());
    emit_vector_relocate(text, module, value, ty, storage, &out)?;
    Some(O::reg(out))
}

/// Copies the elements of `value` (a `{ ptr, i32 }`) into `storage`; the
/// result points there.
pub(crate) fn emit_vector_copy(
    text: &mut crate::ir::LlvmModule,
    module: &Module,
    storage: &crate::ir::LlvmOperand,
    value: &crate::ir::LlvmOperand,
    ty: &Type,
) -> Option<crate::ir::LlvmOperand> {
    fixed_vector_array(ty)?;
    let tag = text.fresh_tag();
    text.assign(
        format!("vcsrc{tag}"),
        I::extract(vector_ty(), value.clone(), 0),
    );
    let source = O::reg(format!("vcsrc{tag}"));
    emit_copy_elements(text, module, ty, storage.clone(), source);
    let moved = I::insert(vector_ty(), value.clone(), T::Ptr, storage.clone(), 0);
    text.assign(format!("vcfat{tag}"), moved);
    Some(O::reg(format!("vcfat{tag}")))
}

/// Whether a `Default` of `ty` with `dimensions` is a fixed vector of two or
/// more dimensions with scalar or reference elements.
pub(crate) fn nested_default(ty: &Type, dimensions: &[usize], dynamic: &[ValueId]) -> bool {
    dynamic.is_empty() && nest(ty).is_some_and(|nest| nest.has_default(dimensions))
}

/// Whether a value of `ty` carries a vector of two or more dimensions, whose
/// copies call `bn_rt_vector_nest`.
pub(crate) fn carries_nested_vector(ty: &Type) -> bool {
    nest(ty).is_some()
        || crate::alternative_vectors::members(ty).any(|vector| nest(vector).is_some())
}

/// Whether a vector payload needs fixed storage.
pub(crate) fn has_fixed_storage(ty: &Type) -> bool {
    fixed_vector_array(ty).is_some() || crate::alternative_vectors::has_member(ty)
}

/// Moves a returned vector (of `ty`) out of storage about to die into
/// `buffer`, as register `out`: never a pointer into the callee's frame. A
/// general alternative moves only when it holds its vector member; the
/// `select` keeps the copy's source readable otherwise.
pub(crate) fn emit_vector_relocate(
    text: &mut crate::ir::LlvmModule,
    module: &Module,
    value: &O,
    ty: &Type,
    buffer: &O,
    out: &str,
) -> Option<()> {
    if crate::alternative_vectors::has_member(ty) {
        crate::alternative_vectors::relocate(text, module, ty, value, buffer, out);
        return Some(());
    }
    let moved = emit_vector_copy(text, module, buffer, value, ty)?;
    let fat = I::insert(vector_ty(), moved, T::Ptr, buffer.clone(), 0);
    text.assign(out, fat);
    Some(())
}

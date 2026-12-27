//! A STRUCT or fixed-vector result is written by the callee straight into
//! storage of its caller: the caller passes the address as a hidden first
//! argument (`%bn.ret`), the callee copies its result there once and returns
//! that address (a STRUCT) or a vector header over it. No heap block and no
//! thread-local buffer carry the result, and every call path (direct,
//! virtual, class table, interface, FUNCTION value) passes the storage the
//! same way, so two results in one expression never share it.

use bn_ir::{Function, FunctionKind, Module, Type, ValueId};

use crate::LoweringAnalysis;
use crate::ir::{InstSink as _, LlvmInst as I, LlvmOperand as O, LlvmType as T};

use super::arc_runtime;
use super::layout::struct_owner;
use super::vectors;

/// The name of the hidden parameter that carries the caller's storage.
pub(crate) const RETURN_STORAGE_PARAM: &str = "bn.ret";

/// How a result leaves its function.
pub(crate) enum ReturnStorage {
    /// A STRUCT of this owner, copied into the caller's STRUCT storage.
    Struct(String),
    /// An alternative with a STRUCT member and its ordinary ABI value.
    AlternativeStruct(String),
    /// A fixed vector (or a general alternative carrying one), copied into
    /// the caller's vector storage.
    Vector,
}

/// How a value of `ty` returned by a BN function body reaches its caller,
/// or `None` when it is returned in registers.
pub(crate) fn storage_for_type(module: &Module, ty: &Type) -> Option<ReturnStorage> {
    if let Some(owner) = struct_owner(module, ty) {
        return Some(ReturnStorage::Struct(owner));
    }
    if let Some((_, owner)) = crate::alternative_structs::member(module, ty) {
        return Some(ReturnStorage::AlternativeStruct(owner));
    }
    vectors::has_fixed_storage(ty).then_some(ReturnStorage::Vector)
}

/// How `function` returns its result; `Start` keeps its own convention.
pub(crate) fn storage_of(module: &Module, function: &Function) -> Option<ReturnStorage> {
    if function.kind == FunctionKind::Entry {
        return None;
    }
    storage_for_type(module, &function.return_type)
}

/// The register of the caller's STRUCT storage for the call `destination`.
pub(crate) fn struct_result_slot(destination: ValueId) -> String {
    format!("structret{}", destination.0)
}

/// The register that holds the caller's STRUCT storage once a result lives
/// in it (null before the first call), destroyed at the return.
pub(crate) fn struct_result_owned(destination: ValueId) -> String {
    format!("structowned{}", destination.0)
}

/// The hidden argument of a call to a function that returns through
/// `storage`. For a STRUCT, the previous result of this call (a loop makes
/// one per turn, already copied into its binding) is destroyed and its
/// storage zeroed first: the callee overwrites it, and a callee that stops
/// without writing leaves nothing to destroy twice.
pub(crate) fn caller_storage_argument(
    text: &mut crate::ir::LlvmModule,
    module: &Module,
    destination: ValueId,
    storage: &ReturnStorage,
) -> (T, O) {
    match storage {
        ReturnStorage::Struct(owner) | ReturnStorage::AlternativeStruct(owner) => {
            let slot = O::reg(struct_result_slot(destination));
            let held = O::reg(struct_result_owned(destination));
            let previous = format!("structprev{}_{}", destination.0, text.fresh_tag());
            text.assign(&previous, I::load(T::Ptr, held.clone()));
            let destroy = arc_runtime::struct_destroy_storage_witness_name(owner);
            text.emit(I::call(T::Void, &destroy, vec![(T::Ptr, O::reg(previous))]));
            let storage = struct_storage_type(module, owner);
            crate::vectors::emit_zero(text, &storage, slot.clone());
            text.emit(I::store(T::Ptr, slot.clone(), held));
            (T::Ptr, slot)
        }
        ReturnStorage::Vector => (T::Ptr, O::reg(format!("vret{}", destination.0))),
    }
}

/// The destinations of `function` whose STRUCT result lives in caller
/// storage, in id order.
pub(crate) fn struct_result_destinations<'a>(
    analysis: &'a LoweringAnalysis<'_>,
) -> Vec<(ValueId, String, &'a Type)> {
    let mut destinations = analysis
        .caller_struct_results
        .iter()
        .filter_map(|value| {
            let ty = analysis.values.get(value)?;
            crate::alternative_structs::storage_owner(analysis.module, ty)
                .map(|owner| (*value, owner, ty))
        })
        .collect::<Vec<_>>();
    destinations.sort_by_key(|(value, _, _)| value.0);
    destinations
}

/// The LLVM type of the storage of a STRUCT of `owner`.
pub(crate) fn struct_storage_type(module: &Module, owner: &str) -> T {
    let bytes = super::layout::class_instance_bytes(module, owner);
    T::Array(
        usize::try_from(bytes).unwrap_or(usize::MAX),
        Box::new(T::I8),
    )
}

/// The STRUCT buffer comes first. Each vector member, if present, has separate storage.
pub(crate) fn struct_result_layout(module: &Module, ty: &Type, owner: &str) -> T {
    let storage = struct_storage_type(module, owner);
    if crate::alternative_vectors::has_member(ty) {
        T::struct_of([
            storage,
            crate::alternative_vectors::frame_layout(module, ty),
        ])
    } else {
        storage
    }
}

pub(crate) fn result_vector_buffer(
    text: &mut crate::ir::LlvmModule,
    module: &Module,
    ty: &Type,
    owner: &str,
    storage: O,
) -> O {
    let name = format!("structretvec{}", text.fresh_tag());
    let layout = struct_result_layout(module, ty, owner);
    text.assign(
        &name,
        I::gep(
            layout,
            storage,
            vec![(T::I32, O::int(0)), (T::I32, O::int(1))],
        ),
    );
    O::reg(name)
}

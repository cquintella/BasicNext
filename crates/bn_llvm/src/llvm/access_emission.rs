#![allow(clippy::wildcard_imports, clippy::too_many_lines)]
use super::*;
use crate::ir::{CastOp, ICmpCond, InstSink as _, LlvmInst as I, LlvmOperand as O, LlvmType as T};
use crate::layout::handle_result_ty;

/// The register of a value (`%v<id>`).
use crate::names::value_reg as v;

#[allow(clippy::too_many_arguments)]
pub(crate) fn lower_access_emission(
    text: &mut crate::ir::LlvmModule,
    module: &Module,
    _function: &Function,
    block_id: BlockId,
    instruction: &Instruction,
    analysis: &LoweringAnalysis<'_>,
    symbols: &HashMap<SymbolId, usize>,
    block_state: &mut BlockState,
    state: &mut EmissionState,
) -> bool {
    match instruction {
        Instruction::Member {
            destination,
            object,
            member,
            ty,
            ..
        } => {
            let bn_ir::MemberRef { field, name, owner } = &**member;
            block_state.constants.remove(destination);
            if owner == "Error"
                && matches!(name.as_str(), "Message" | "Operation" | "Cause" | "Domain")
            {
                let aggregate = analysis
                    .values
                    .get(object)
                    .and_then(llvm_type)
                    .expect("validated error aggregate");
                // The pointer is an error record (or a plain message); the
                // runtime reads the field (bn_rt error_abi).
                let field = match name.as_str() {
                    "Message" => 0,
                    "Operation" => 1,
                    "Domain" => 3,
                    _ => 2,
                };
                let dest = destination.0;
                let record = I::extract(aggregate, v(*object), 1);
                text.assign(format!("errorptr{dest}"), record);
                let args = vec![
                    (T::Ptr, O::reg(format!("errorptr{dest}"))),
                    (T::I32, O::int(field)),
                ];
                text.assign(
                    format!("v{dest}"),
                    I::call(T::Ptr, "bn_rt_error_field", args),
                );
            } else if owner == "Error" && name == "Code" {
                let dest = destination.0;
                let aggregate = analysis
                    .values
                    .get(object)
                    .and_then(llvm_type)
                    .expect("validated error aggregate");
                let code = O::reg(format!("errorcode{dest}"));
                if aggregate == crate::layout::handle_result_ty() {
                    let field = I::extract(handle_result_ty(), v(*object), 2);
                    text.assign(format!("errorcode{dest}"), field);
                } else {
                    // No code field: the runtime record carries the code.
                    let record = I::extract(aggregate, v(*object), 1);
                    text.assign(format!("errorrecord{dest}"), record);
                    let args = vec![(T::Ptr, O::reg(format!("errorrecord{dest}")))];
                    text.assign(
                        format!("errorcode{dest}"),
                        I::call(T::I64, "bn_rt_error_code", args),
                    );
                }
                text.assign(
                    format!("v{dest}"),
                    I::cast(CastOp::Trunc, T::I64, code, T::I32),
                );
            } else if owner == "HOST.Exec.Result"
                && matches!(name.as_str(), "ReturnCode" | "Stdout" | "Stderr")
            {
                let suffix = match name.as_str() {
                    "ReturnCode" => "return_code",
                    "Stdout" => "stdout",
                    "Stderr" => "stderr",
                    _ => unreachable!(),
                };
                let dest = destination.0;
                let handle = if matches!(analysis.values.get(object), Some(Type::Alternative(_))) {
                    I::extract(handle_result_ty(), v(*object), 2)
                } else {
                    I::cast(CastOp::PtrToInt, T::Ptr, v(*object), T::I64)
                };
                text.assign(format!("execmemberhandle{dest}"), handle);
                let ret = if suffix == "return_code" {
                    T::I64
                } else {
                    T::Ptr
                };
                let args = vec![(T::I64, O::reg(format!("execmemberhandle{dest}")))];
                let symbol = format!("bn_rt_exec_result_{suffix}");
                text.assign(format!("v{dest}"), I::call(ret, &symbol, args));
            } else {
                let field = field.as_ref().expect("validated member field reference");
                let offset = field_byte_offset(module, field).expect("validated member field slot");
                let weak = module.field_is_weak(field);
                emit_member(
                    text,
                    module,
                    block_id,
                    *destination,
                    *object,
                    offset,
                    ty,
                    weak,
                    state,
                );
            }
        }
        Instruction::SetIndex {
            symbol,
            indices,
            value,
            previous,
            ty,
            ..
        } if crate::vectors::is_dynamic_vector(ty) => {
            let mut row = format!("dynstore{}", text.fresh_tag());
            let slot = O::reg(format!("s{}", symbols[symbol]));
            let held = analysis.symbols.get(symbol);
            let place = crate::indexed_store::vector_place(text, held, indices.len(), ty, slot);
            text.assign(&row, I::load(crate::layout::vector_ty(), place));
            for index in indices {
                let index_ty = analysis.values.get(index).expect("validated index type");
                let next = state.fresh_value();
                let from = O::reg(row);
                // The type of the row: any vector is the same pair.
                emit_vector_index(
                    text, block_id, next, from, *index, index_ty, ty, "vector", state,
                );
                row = format!("v{}", next.0);
            }
            crate::dynamic_shapes::lower_store(
                text,
                module,
                block_id,
                &O::reg(row),
                &O::reg(format!("v{}", value.0)),
                ty,
                previous.filter(|_| crate::arc_ops::holds_references(module, ty)),
                state,
            );
        }
        Instruction::SetIndex {
            symbol,
            indices,
            value,
            previous,
            ty,
            ..
        } => {
            let value_ty = analysis
                .values
                .get(value)
                .expect("validated setindex value type");
            if indices.len() == 1 {
                let index = indices[0];
                let index_ty = analysis
                    .values
                    .get(&index)
                    .expect("validated setindex index type");
                let slot_ty = analysis.symbols.get(symbol);
                emit_pointer_set_index(
                    text,
                    module,
                    block_id,
                    symbols[symbol],
                    slot_ty,
                    index,
                    index_ty,
                    *value,
                    value_ty,
                    ty,
                    *previous,
                    if slot_ty.is_some_and(|slot| {
                        is_native_pointer(slot)
                            || is_region_alternative(slot)
                            || crate::layout::general_region_member(slot, ty).is_some()
                    }) {
                        "region"
                    } else {
                        "vector"
                    },
                    state,
                );
            } else {
                let slot = O::reg(format!("s{}", symbols[symbol]));
                let held = analysis.symbols.get(symbol);
                let place = crate::indexed_store::vector_place(text, held, indices.len(), ty, slot);
                emit_vector_set_indices(
                    text, module, block_id, place, indices, *value, value_ty, ty, *previous,
                    analysis, state,
                );
            }
        }
        Instruction::Index {
            destination,
            object,
            index,
            ty,
            ..
        } if analysis.values.get(object).is_some_and(|held| {
            is_native_vector(held)
                || is_native_pointer(held)
                || is_region_alternative(held)
                || crate::layout::general_region_member(held, ty).is_some()
        }) =>
        {
            block_state.constants.remove(destination);
            let index_ty = analysis
                .values
                .get(index)
                .expect("validated vector index type");
            let object_ty = analysis
                .values
                .get(object)
                .expect("validated indexed object type");
            let held = O::reg(format!("v{}", object.0));
            let (fat_pointer, context) =
                if let Some(member) = crate::layout::general_region_member(object_ty, ty) {
                    let name = format!("genidx{}", destination.0);
                    crate::general_alternative::extract_region(text, &name, &held, member);
                    (O::reg(name), "region")
                } else if is_native_pointer(object_ty) || is_region_alternative(object_ty) {
                    (held, "region")
                } else {
                    (held, "vector")
                };
            emit_vector_index(
                text,
                block_id,
                *destination,
                fat_pointer,
                *index,
                index_ty,
                ty,
                context,
                state,
            );
        }
        Instruction::Index {
            destination,
            object,
            index,
            ..
        } if analysis.values.get(object) == Some(&Type::String) => {
            block_state.constants.remove(destination);
            let dest = destination.0;
            let index_ty = analysis.values.get(index).expect("validated index type");
            let idx = lower_index(text, *index, index_ty);
            if idx.wide {
                // `bn_rt` takes an `i32`: a wider index is checked whole first.
                let length = I::call(T::I32, "bn_rt_str_len", vec![(T::Ptr, v(*object))]);
                text.assign(format!("strindexlen{dest}"), length);
                let ok = take_continuation(block_id, state);
                let length = O::reg(format!("strindexlen{dest}"));
                emit_index_check(text, block_id, state, &idx, &length, ok, "string");
            }
            // `bn_rt` checks the index against the character count and, when
            // it is outside, prints this site's diagnostic with both facts.
            let (trap, _) = trap_symbol(
                state,
                bn_diag::DiagId::INDEX_OUT_OF_BOUNDS,
                vec![
                    // No operand is read: `bn_rt` fills both facts itself.
                    ("index", Fact::Runtime("{}", O::int(0))),
                    ("bound", Fact::Runtime("{}", O::int(0))),
                    ("context", Fact::Text("string".into())),
                    ("cause", Fact::Text(bn_diag::index_bounds_cause().into())),
                    ("help", Fact::Text(bn_diag::index_bounds_help().into())),
                ],
            );
            let r = |name: &str| O::reg(format!("strindex{name}{dest}"));
            let args = vec![
                (T::Ptr, v(*object)),
                (T::I32, idx.at),
                (T::Ptr, O::global(trap)),
            ];
            let packed = I::call(T::I64, "bn_rt_str_index_utf8", args);
            text.assign(format!("strindexpacked{dest}"), packed);
            text.assign(
                format!("strindexnone{dest}"),
                I::icmp(ICmpCond::Eq, T::I64, r("packed"), O::int(-1)),
            );
            let ok = take_continuation(block_id, state);
            traps::emit_reported_trap(text, state, &r("none"), ok);
            text.assign(
                format!("v{dest}"),
                I::call(T::Ptr, "bn_rt_str_from_packed", vec![(T::I64, r("packed"))]),
            );
        }
        Instruction::Index {
            destination,
            object,
            index,
            ..
        } if analysis.values.get(object) == Some(&Type::HostArgs) => {
            block_state.constants.remove(destination);
            let index_type = analysis.values.get(index).expect("validated index type");
            let index = lower_index(text, *index, index_type);
            let ok = take_continuation(block_id, state);
            let context = bn_diag::trap_texts::HOST_ARGS_CONTEXT;
            let tag = text.fresh_tag();
            let arg_count_reg = format!("host_argc{tag}");
            text.assign(
                arg_count_reg.clone(),
                I::load(T::I32, O::global(super::preamble::HOST_ARGC_GLOBAL)),
            );
            emit_index_check(
                text,
                block_id,
                state,
                &index,
                &O::reg(arg_count_reg),
                ok,
                context,
            );
            let dest = destination.0;
            let arg_vector_reg = format!("host_argv{tag}");
            text.assign(
                arg_vector_reg.clone(),
                I::load(T::Ptr, O::global(super::preamble::HOST_ARGV_GLOBAL)),
            );
            let at = vec![(T::I32, index.at)];
            text.assign(
                format!("argptr{dest}"),
                I::gep(T::Ptr, O::reg(arg_vector_reg), at),
            );
            text.assign(
                format!("argraw{dest}"),
                I::load(T::Ptr, O::reg(format!("argptr{dest}"))),
            );
            text.assign(
                format!("v{dest}"),
                I::call(
                    T::Ptr,
                    "bn_rt_cstr_copy",
                    vec![(T::Ptr, O::reg(format!("argraw{dest}")))],
                ),
            );
        }
        _ => return false,
    }
    true
}

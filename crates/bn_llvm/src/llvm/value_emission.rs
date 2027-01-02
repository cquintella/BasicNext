#![allow(clippy::wildcard_imports, clippy::too_many_lines)]
use super::*;
use crate::ir::{CastOp, ICmpCond, InstSink as _, LlvmInst as I, LlvmOperand as O, LlvmType as T};

/// The register of a value (`%v<id>`).
use crate::names::value_reg as v;

#[allow(clippy::too_many_arguments)]
pub(crate) fn lower_value_emission(
    text: &mut crate::ir::LlvmModule,
    module: &Module,
    function: &Function,
    block_id: BlockId,
    instruction: &Instruction,
    analysis: &LoweringAnalysis<'_>,
    _symbols: &HashMap<SymbolId, usize>,
    block_state: &mut BlockState,
    state: &mut EmissionState,
) -> bool {
    match instruction {
        Instruction::Input {
            destination,
            prompt,
            ty,
            ..
        } => {
            block_state.constants.remove(destination);
            if let Some(prompt) = prompt {
                let args = vec![(T::Ptr, O::global(".bn_fmt_str")), (T::Ptr, v(*prompt))];
                text.emit(I::call_variadic(T::I32, vec![T::Ptr], "printf", args));
            }
            let func_name = if *ty == Type::String {
                "bn_input_str"
            } else {
                "bn_input"
            };
            let read = I::call(T::Ptr, func_name, vec![(T::Ptr, O::null())]);
            text.assign(format!("v{}", destination.0), read);
            // A failed read is not the end of input: stop at this INPUT with the
            // INPUT_ERROR the runtime recorded, as `bni` does.
            crate::checked_status::emit_checked_i32(
                text,
                block_id,
                *destination,
                crate::runtime_abi::STR_INPUT_FAILED.call([]),
                &format!("inputfailed{}", destination.0),
                ICmpCond::Ne,
                &[bn_diag::DiagId::INPUT_ERROR],
                state,
            );
        }
        Instruction::Length {
            destination,
            vector,
            ..
        } if analysis.values.get(vector) == Some(&Type::HostArgs) => {
            block_state.constants.remove(destination);
            let count = I::load(T::I32, O::global(super::preamble::HOST_ARGC_GLOBAL));
            text.assign(format!("v{}", destination.0), count);
        }
        Instruction::Length {
            destination,
            vector,
            ..
        } if analysis.values.get(vector) == Some(&Type::String) => {
            block_state.constants.remove(destination);
            let length = I::call(T::I32, "bn_rt_str_len", vec![(T::Ptr, v(*vector))]);
            text.assign(format!("v{}", destination.0), length);
        }
        Instruction::SizeOf {
            destination, value, ..
        } => {
            block_state.constants.remove(destination);
            let continuation = take_continuation(block_id, state);
            let dest = destination.0;
            let bytes = O::reg(format!("sizeofbytes{dest}"));
            text.assign(
                format!("sizeofptr{dest}"),
                I::gep(
                    T::I8,
                    v(*value),
                    vec![(T::I64, O::int(crate::layout::STRING_LEN_FROM_PAYLOAD))],
                ),
            );
            text.assign(
                format!("sizeofbytes{dest}"),
                I::load(T::I64, O::reg(format!("sizeofptr{dest}"))),
            );
            let limit = O::int(i64::from(i32::MAX));
            let big = I::icmp(ICmpCond::Ugt, T::I64, bytes.clone(), limit);
            text.assign(format!("sizeofbig{dest}"), big);
            emit_trap(
                text,
                block_id,
                state,
                &O::reg(format!("sizeofbig{dest}")),
                continuation,
                bn_diag::DiagId::NUMERIC_OVERFLOW,
                vec![(
                    "operation",
                    Fact::Text(bn_diag::trap_texts::CONVERTING_TO_INTEGER.into()),
                )],
            );
            text.assign(
                format!("v{dest}"),
                I::cast(CastOp::Trunc, T::I64, bytes, T::I32),
            );
        }
        Instruction::Length {
            destination,
            vector,
            unit,
            ..
        } if matches!(
            analysis.values.get(vector),
            Some(Type::Vector { .. } | Type::Pointer { .. })
        ) =>
        {
            block_state.constants.remove(destination);
            emit_vector_length(text, *destination, *vector, *unit, analysis);
        }
        Instruction::Vector {
            destination,
            values: elements,
            ty,
            ..
        } => {
            block_state.constants.remove(destination);
            if let Type::Vector { dimensions, .. } = ty
                && bn_types::has_runtime_dimension(&dimensions[1..])
            {
                let rank = dimensions.len() - 1;
                crate::dynamic_shapes::emit_same_rows(text, block_id, elements, rank, state);
            }
            emit_vector(text, module, function, *destination, elements, ty, analysis);
        }
        Instruction::Allocate {
            destination,
            type_name,
            arguments,
            ..
        } if type_name == "Error" => {
            block_state.constants.remove(destination);
            let [domain, code, operation, message, cause] = arguments.as_ref() else {
                return false;
            };
            let dest = destination.0;
            let r = |field| O::reg(format!("newerr{field}{dest}"));
            let record = crate::runtime_abi::ERROR_NEW.call([
                v(*domain),
                v(*code),
                v(*operation),
                v(*message),
                v(*cause),
            ]);
            text.assign(format!("newerrptr{dest}"), record);
            text.assign(
                format!("newerrbad{dest}"),
                I::icmp(ICmpCond::Eq, T::Ptr, r("ptr"), O::null()),
            );
            let continuation = take_continuation(block_id, state);
            emit_trap(
                text,
                block_id,
                state,
                &r("bad"),
                continuation,
                bn_diag::DiagId::INVALID_ERROR_ARGUMENT,
                vec![(
                    "detail",
                    Fact::Text(bn_catalog::text("frontend", "msg.error_arguments").into()),
                )],
            );
            let layout = crate::layout::handle_result_ty();
            text.assign(
                format!("newerrflag{dest}"),
                I::insert(layout.clone(), O::undef(), T::I1, O::bool(true), 0),
            );
            text.assign(
                format!("newerrfields{dest}"),
                I::insert(layout.clone(), r("flag"), T::Ptr, r("ptr"), 1),
            );
            text.assign(
                format!("newerrcode{dest}"),
                I::cast(CastOp::SExt, T::I32, v(*code), T::I64),
            );
            text.assign(
                format!("v{dest}"),
                I::insert(layout, r("fields"), T::I64, r("code"), 2),
            );
        }
        Instruction::Allocate {
            destination,
            type_name,
            arguments,
            ty,
            ..
        } => {
            block_state.constants.remove(destination);
            let object_bytes = class_instance_bytes(module, type_name);
            let mut site = crate::native_args::CallSite { block_id, state };
            emit_allocate(
                text,
                &mut site,
                module,
                *destination,
                arguments,
                ty,
                analysis,
                object_bytes,
            );
            // A `FS.File` is a runtime handle, not an object: no class
            // header, no ARC ownership.
            let file_handle = matches!(ty, Type::Named(name) if name == "FS.File");
            if !matches!(ty, Type::Pointer { .. })
                && !crate::type_names::is_integer_handle_type(module, ty)
                && !file_handle
            {
                let class_global = format!("@.bn_cls_{}", sanitize_symbol(type_name));
                emit_store_object_class(text, *destination, &class_global);
            }
            // The ARC core counts the new object or region from one strong
            // reference, the one `NEW` yields; its id goes to the header.
            if is_region_type(ty) {
                let label = match ty {
                    Type::Pointer { element, .. } => {
                        crate::type_names::region_element_label(element)
                    }
                    _ => "POINTER".to_string(),
                };
                let class_sym = format!(".bn_cls_{}", sanitize_symbol(&label));
                arc_ops::register(
                    text,
                    *destination,
                    Some(&class_sym),
                    &O::reg(format!("allocbase{}", destination.0)),
                    state,
                );
            } else if is_class_type(module, ty)
                && !crate::type_names::is_integer_handle_type(module, ty)
                && !file_handle
            {
                arc_ops::register(
                    text,
                    *destination,
                    Some(&format!(".bn_cls_{}", sanitize_symbol(type_name))),
                    &O::reg(format!("v{}", destination.0)),
                    state,
                );
            }
        }
        _ => return false,
    }
    true
}

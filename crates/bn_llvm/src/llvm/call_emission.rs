#![allow(clippy::wildcard_imports, clippy::too_many_lines)]
use super::*;
use crate::ir::{ICmpCond, InstSink as _, LlvmInst as I, LlvmOperand as O, LlvmType as T};
use runtime_abi::*;
use traps::Fact;

#[allow(clippy::too_many_arguments)]
#[allow(clippy::unnecessary_wraps)]
pub(crate) fn lower_call_instruction(
    text: &mut crate::ir::LlvmModule,
    module: &Module,
    _function: &Function,
    block_id: BlockId,
    instruction: &Instruction,
    analysis: &LoweringAnalysis<'_>,
    _symbols: &HashMap<SymbolId, usize>,
    _block_state: &mut BlockState,
    state: &mut EmissionState,
) -> Result<(), String> {
    let Instruction::Call {
        destination,
        callee,
        arguments,
        ..
    } = instruction
    else {
        unreachable!("call emitter received another instruction");
    };
    let v = |id: ValueId| O::reg(format!("v{}", id.0));
    if !analysis.functions.contains_key(callee)
        && matches!(analysis.values.get(callee), Some(Type::Function { .. }))
    {
        // A FUNCTION value may name a library member written in BN: program
        // code names this call as the place a stop inside it is reported
        // (error.md; BDFL decision, 2026-11-26).
        let may_enter_library = !state.library_body && analysis.module.has_library_body();
        let previous = may_enter_library.then(|| crate::traps::enter_library_call(text, state));
        lower_indirect_call(text, *destination, *callee, arguments, analysis);
        if let Some(previous) = previous {
            crate::traps::leave_library_call(text, &previous);
        }
        return Ok(());
    }
    if let Some(binding) = analysis.native_binding(*callee) {
        let is_constructor = analysis
            .functions
            .get(callee)
            .is_some_and(|name| native_call::is_constructor_call(name));
        if is_constructor {
            return Ok(());
        }
        let mut site = native_args::CallSite { block_id, state };
        native_call::lower_native_call(text, &mut site, *destination, binding, arguments, analysis);
        return Ok(());
    }
    match analysis
        .functions
        .get(callee)
        .copied()
        .expect("validated callee")
    {
        bn_ir::names::REQUIRE_LIVE => {
            let failed = format!("deadvalue{}", destination.0);
            text.assign(
                &failed,
                I::icmp(ICmpCond::Eq, T::I1, v(arguments[0]), O::bool(false)),
            );
            let continuation = crate::names::take_continuation(block_id, state);
            traps::emit_trap(
                text,
                block_id,
                state,
                &O::reg(failed),
                continuation,
                bn_diag::DiagId::USE_AFTER_RELEASE,
                vec![(
                    "detail",
                    Fact::Text(bn_catalog::text("frontend", "msg.value_consumed").into()),
                )],
            );
        }
        bn_ir::names::FOR_CONDITION => {
            lower_for_condition(text, block_id, *destination, arguments, analysis, state);
        }
        bn_ir::names::FOR_FITS => {
            lower_for_fits(text, *destination, arguments, analysis);
        }
        name if is_bn_rt_host_call(name) => {
            lower_bn_rt_call(
                text,
                block_id,
                *destination,
                name,
                arguments,
                analysis,
                state,
            );
        }
        "TimeZone.Parse" => {
            let index = vec![(T::I64, O::int(0))];
            text.assign(
                format!("v{}", destination.0),
                I::gep(T::I8, v(arguments[0]), index),
            );
        }
        "Date.Parse" => {
            let trap = O::global(
                traps::trap_symbol(
                    state,
                    bn_diag::DiagId::INVALID_DATE,
                    vec![(
                        "message",
                        Fact::Text(bn_catalog::text("llvm", "msg.date_must_be_yyyy_mm_dd").into()),
                    )],
                )
                .0,
            );
            text.assign(
                format!("v{}", destination.0),
                TEMPORAL_DATE_PARSE.call([v(arguments[0]), trap]),
            );
        }
        "Time.Parse" => {
            let trap = O::global(
                traps::trap_symbol(
                    state,
                    bn_diag::DiagId::INVALID_TIME,
                    vec![(
                        "message",
                        Fact::Text(
                            bn_catalog::text("llvm", "msg.time_must_be_hh_mm_ss_mmm").into(),
                        ),
                    )],
                )
                .0,
            );
            text.assign(
                format!("v{}", destination.0),
                TEMPORAL_TIME_PARSE.call([v(arguments[0]), trap]),
            );
        }
        "Timestamp.Parse" => {
            let trap = O::global(
                traps::trap_symbol(
                    state,
                    bn_diag::DiagId::PARSE_ERROR,
                    vec![(
                        "message",
                        Fact::Text(
                            bn_catalog::text("llvm", "msg.invalid_rfc_3339_timestamp").into(),
                        ),
                    )],
                )
                .0,
            );
            text.assign(
                format!("v{}", destination.0),
                TEMPORAL_TIMESTAMP_PARSE.call([v(arguments[0]), trap]),
            );
        }
        "Timestamp.Format" => {
            let arg_ty = analysis.values.get(&arguments[0]).unwrap_or_else(|| {
                panic!(
                    "{}",
                    bn_catalog::text("llvm", "msg.validated_timestamp_argument")
                )
            });
            let value = helpers::extend_to_i64(text, arguments[0], arg_ty);
            let trap = O::global(
                traps::trap_symbol(
                    state,
                    bn_diag::DiagId::FORMAT_OUT_OF_RANGE,
                    vec![(
                        "message",
                        Fact::Text(bn_core_text::civil::RANGE_ERROR.into()),
                    )],
                )
                .0,
            );
            text.assign(
                format!("v{}", destination.0),
                TEMPORAL_TIMESTAMP_FORMAT.call([value, trap]),
            );
        }
        "TimeZone.Offset" => {
            let arg_ty = analysis.values.get(&arguments[1]).unwrap_or_else(|| {
                panic!(
                    "{}",
                    bn_catalog::text("llvm", "msg.validated_timestamp_argument")
                )
            });
            let ts = helpers::extend_to_i64(text, arguments[1], arg_ty);
            let trap = O::global(
                traps::trap_symbol(
                    state,
                    bn_diag::DiagId::INVALID_TIMEZONE,
                    vec![(
                        "message",
                        Fact::Text(bn_catalog::text("temporal", "msg.invalid_timezone_2").into()),
                    )],
                )
                .0,
            );
            text.assign(
                format!("v{}", destination.0),
                TEMPORAL_TIMEZONE_OFFSET.call([v(arguments[0]), ts, trap]),
            );
        }
        "TimeZone.IsDST" => {
            let arg_ty = analysis.values.get(&arguments[1]).unwrap_or_else(|| {
                panic!(
                    "{}",
                    bn_catalog::text("llvm", "msg.validated_timestamp_argument")
                )
            });
            let ts = helpers::extend_to_i64(text, arguments[1], arg_ty);
            let trap = O::global(
                traps::trap_symbol(
                    state,
                    bn_diag::DiagId::INVALID_TIMEZONE,
                    vec![(
                        "message",
                        Fact::Text(bn_catalog::text("temporal", "msg.invalid_timezone_2").into()),
                    )],
                )
                .0,
            );
            let call_res = format!("dst_res{}", destination.0);
            text.assign(
                call_res.clone(),
                TEMPORAL_TIMEZONE_IS_DST.call([v(arguments[0]), ts, trap]),
            );
            text.assign(
                format!("v{}", destination.0),
                I::icmp(ICmpCond::Ne, T::I32, O::reg(call_res), O::int(0)),
            );
        }
        "Timestamp.AtZone" => {
            let arg_ty = analysis.values.get(&arguments[0]).unwrap_or_else(|| {
                panic!(
                    "{}",
                    bn_catalog::text("llvm", "msg.validated_timestamp_argument")
                )
            });
            let ts = helpers::extend_to_i64(text, arguments[0], arg_ty);
            let trap = O::global(
                traps::trap_symbol(
                    state,
                    bn_diag::DiagId::INVALID_TIMEZONE,
                    vec![(
                        "message",
                        Fact::Text(bn_catalog::text("temporal", "msg.invalid_timezone_2").into()),
                    )],
                )
                .0,
            );
            text.assign(
                format!("v{}", destination.0),
                TEMPORAL_TIMESTAMP_AT_ZONE.call([ts, v(arguments[1]), trap]),
            );
        }
        "Timestamp.FromLocal" => {
            let trap = O::global(
                traps::trap_symbol(
                    state,
                    bn_diag::DiagId::INVALID_TIMEZONE,
                    vec![(
                        "message",
                        Fact::Text(bn_catalog::text("temporal", "msg.invalid_timezone_2").into()),
                    )],
                )
                .0,
            );
            text.assign(
                format!("v{}", destination.0),
                TEMPORAL_TIMESTAMP_FROM_LOCAL.call([
                    v(arguments[0]),
                    v(arguments[1]),
                    v(arguments[2]),
                    trap,
                ]),
            );
        }
        "VAL" => {
            text.declare_external(crate::ir::ExternalSignature {
                name: crate::runtime_abi::STR_VAL.name.to_string(),
                ret: T::Double,
                params: vec![T::Ptr],
                variadic: false,
            });
            text.assign(
                format!("v{}", destination.0),
                crate::runtime_abi::STR_VAL.call([v(arguments[0])]),
            );
        }
        "ASC" => {
            let dest = destination.0;
            let r = |name: &str| O::reg(format!("asc{name}{dest}"));
            let args = vec![(T::Ptr, v(arguments[0]))];
            text.assign(
                format!("asccode{dest}"),
                I::call(T::I64, "bn_rt_str_asc", args),
            );
            text.assign(
                format!("ascerror{dest}"),
                I::icmp(ICmpCond::Slt, T::I64, r("code"), O::int(0)),
            );
            let message = crate::layout::string_payload(".bn_asc_error");
            text.assign(
                format!("ascmessage{dest}"),
                I::select(r("error"), T::Ptr, message, O::null()),
            );
            let failure = O::int(i64::from(bn_core_text::builtin::EMPTY_STRING));
            text.assign(
                format!("ascpayload{dest}"),
                I::select(r("error"), T::I64, failure, r("code")),
            );
            let operation = crate::layout::string_payload(".bn_asc_operation");
            emit_wrapped_error(text, "asc", dest, r("message"), operation);
        }
        "CHAR" => {
            let dest = destination.0;
            let argument = arguments[0];
            let ty = analysis
                .values
                .get(&argument)
                .expect("validated CHAR argument");
            let code = extend_to_i64(text, argument, ty);
            let r = |name: &str| O::reg(format!("char{name}{dest}"));
            let call = I::call(T::Ptr, "bn_rt_str_from_char", vec![(T::I64, code)]);
            text.assign(format!("charptr{dest}"), call);
            text.assign(
                format!("charerror{dest}"),
                I::icmp(ICmpCond::Eq, T::Ptr, r("ptr"), O::null()),
            );
            let message = crate::layout::string_payload(".bn_char_error");
            text.assign(
                format!("charvalue{dest}"),
                I::select(r("error"), T::Ptr, message, r("ptr")),
            );
            let failure = O::int(i64::from(bn_core_text::builtin::INVALID_SCALAR));
            text.assign(
                format!("charpayload{dest}"),
                I::select(r("error"), T::I64, failure, O::int(0)),
            );
            let operation = crate::layout::string_payload(".bn_char_operation");
            emit_wrapped_error(text, "char", dest, r("value"), operation);
        }
        name if module
            .functions
            .iter()
            .any(|function| function.name == name.strip_prefix("@super:").unwrap_or(name))
            || crate::analysis_calls::interface_call_targets(module, name).is_some() =>
        {
            crate::traps::emit_stack_check(
                text,
                block_id,
                name.strip_prefix("@super:").unwrap_or(name),
                state,
            );
            // A call from program code into a library member written in BN
            // names the program's call as the place a stop inside it is
            // reported (error.md; BDFL decision, 2026-11-26).
            // A call through an interface or a class enters the library when
            // any class the receiver may have runs a library body for it.
            let target = name.strip_prefix("@super:").unwrap_or(name);
            let mut targets = vec![target];
            if let Some((owner, method)) = target.rsplit_once('.') {
                targets.extend(
                    bn_ir::dispatch::dispatch_targets(module, owner, method)
                        .into_iter()
                        .map(|(_, function)| function),
                );
            }
            let enters_library = !state.library_body
                && module.functions.iter().any(|function| {
                    targets.contains(&function.name.as_str()) && module.is_library_body(function)
                });
            let previous = enters_library.then(|| crate::traps::enter_library_call(text, state));
            lower_user_call(
                text,
                module,
                block_id,
                *destination,
                name,
                arguments,
                analysis,
                state,
            );
            if let Some(previous) = previous {
                crate::traps::leave_library_call(text, &previous);
            }
        }
        "HOST.Random.Seed" => {
            let seed = extend_to_i64(
                text,
                *arguments.first().expect("validated seed argument"),
                analysis
                    .values
                    .get(arguments.first().expect("validated seed argument"))
                    .expect("validated seed type"),
            );
            emit_checked_i32_eq_zero(
                text,
                block_id,
                *destination,
                I::call(T::I32, "bn_rt_random_seed", vec![(T::I64, seed)]),
                &[bn_diag::DiagId::EXECUTION_POLICY_DENIED],
                state,
            );
        }
        "HOST.Random.Random" => {
            let call = I::call(T::Double, "bn_rt_random_next", vec![]);
            text.assign(format!("v{}", destination.0), call);
        }
        _ => unreachable!("validated call target"),
    }
    Ok(())
}

/// Packs `%<prefix>error`, `message` wrapped as an error record of
/// `operation`, and `%<prefix>payload` into the `{ i1, ptr, i64 }` of a
/// `T OR Error` result.
fn emit_wrapped_error(
    text: &mut crate::ir::LlvmModule,
    prefix: &str,
    dest: u32,
    message: O,
    operation: O,
) {
    let r = |name: &str| O::reg(format!("{prefix}{name}{dest}"));
    let union = T::struct_of([T::I1, T::Ptr, T::I64]);
    let head = I::insert(union.clone(), O::undef(), T::I1, r("error"), 0);
    text.assign(format!("{prefix}agg0{dest}"), head);
    let args = vec![(T::I1, r("error")), (T::Ptr, message), (T::Ptr, operation)];
    text.assign(
        format!("{prefix}agg1wrap{dest}"),
        I::call(T::Ptr, "bn_rt_error_wrap", args),
    );
    let wrapped = I::insert(union.clone(), r("agg0"), T::Ptr, r("agg1wrap"), 1);
    text.assign(format!("{prefix}agg1{dest}"), wrapped);
    let payload = I::insert(union, r("agg1"), T::I64, r("payload"), 2);
    text.assign(format!("v{dest}"), payload);
}

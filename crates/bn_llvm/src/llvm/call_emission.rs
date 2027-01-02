#![allow(clippy::wildcard_imports, clippy::too_many_lines)]
use super::*;
use crate::ir::{ICmpCond, InstSink as _, LlvmInst as I, LlvmOperand as O, LlvmType as T};
use runtime_abi::*;
use traps::{Fact, LibraryTarget};

/// What an operation with a time zone can report.
const ZONE_FAILURES: &[DiagId] = &[DiagId::INVALID_TIMEZONE, DiagId::FORMAT_OUT_OF_RANGE];

/// Writes `%<destination> = call`, a temporal operation of `bn_rt`. Every value
/// it returns is a valid result, so the site asks whether it recorded a failure.
fn emit_temporal(
    text: &mut crate::ir::LlvmModule,
    block_id: BlockId,
    state: &mut EmissionState,
    destination: &str,
    call: I,
    failures: &[DiagId],
) {
    text.assign(destination, call);
    let status = format!("{destination}_status");
    let failed = format!("{destination}_failed");
    text.assign(&status, FAILED.call([]));
    text.assign(
        &failed,
        I::icmp(ICmpCond::Ne, T::I32, O::reg(status), O::int(0)),
    );
    let ok = take_continuation(block_id, state);
    traps::emit_failure_trap(text, block_id, state, &O::reg(failed), ok, failures);
}

/// The library members a call of `target` may run, by the class of its
/// receiver; `exact` when the call names its function.
fn library_targets(module: &Module, target: &str, exact: bool) -> Vec<LibraryTarget> {
    let body = |name: &str| {
        let function = module
            .functions
            .iter()
            .find(|function| function.name == name)?;
        module.library_body_name(function)
    };
    let dispatched = (target.rsplit_once('.').filter(|_| !exact))
        .map(|(owner, method)| bn_ir::dispatch::dispatch_targets(module, owner, method))
        .unwrap_or_default();
    let by_class = dispatched.into_iter().filter_map(|(class, function)| {
        Some(LibraryTarget {
            name: body(function)?,
            selected_by: O::global(format!(".bn_cls_{}", crate::names::sanitize_symbol(class))),
        })
    });
    let named = body(target).map(|name| LibraryTarget {
        name,
        selected_by: O::null(),
    });
    named.into_iter().chain(by_class).collect()
}

/// The constants of `function` used as `FUNCTION` values, with the function each
/// names. The callee of a direct call or submit is a named target, not a stored
/// value.
pub(crate) fn function_values(function: &Function) -> Vec<(ValueId, &str)> {
    let mut used = HashSet::new();
    let instructions = || function.blocks.iter().flat_map(|block| &block.instructions);
    for instruction in instructions() {
        match instruction {
            Instruction::Call { arguments, .. } => used.extend(arguments.iter().copied()),
            Instruction::DispatchSubmit { arguments, .. } => {
                used.extend(arguments.iter().copied());
            }
            _ => used.extend(bn_ir::instruction_uses(instruction)),
        }
    }
    for block in &function.blocks {
        if let bn_ir::Terminator::Return { value: Some(value) } = block.terminator {
            used.insert(value);
        }
    }
    instructions()
        .filter_map(|instruction| match instruction {
            Instruction::Constant {
                destination,
                value: Constant::Function(name),
                ..
            } if used.contains(destination) => Some((*destination, name.as_str())),
            _ => None,
        })
        .collect()
}

/// The library members written in BN the program uses as FUNCTION values.
fn library_function_values(module: &Module) -> Vec<LibraryTarget> {
    let names: HashSet<&str> = (module.functions.iter())
        .flat_map(function_values)
        .map(|(_, name)| name)
        .collect();
    module
        .functions
        .iter()
        .filter(|function| names.contains(function.name.as_str()))
        .filter_map(|function| {
            Some(LibraryTarget {
                name: module.library_body_name(function)?,
                selected_by: O::global(crate::frame_guard::symbol(&function.name)),
            })
        })
        .collect()
}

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
        let previous = if state.library_body.is_none() && analysis.module.has_library_body() {
            let mut targets = library_function_values(analysis.module);
            if targets.is_empty() {
                None
            } else {
                targets.insert(
                    0,
                    LibraryTarget {
                        name: String::new(),
                        selected_by: O::null(),
                    },
                );
                Some(crate::traps::enter_library_call(
                    text,
                    state,
                    &targets,
                    |_| v(*callee),
                ))
            }
        } else {
            None
        };
        crate::frame_guard::enter_value_call(text, state);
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
            let call = TEMPORAL_DATE_PARSE.call([v(arguments[0])]);
            emit_temporal(
                text,
                block_id,
                state,
                &format!("v{}", destination.0),
                call,
                &[DiagId::INVALID_DATE],
            );
        }
        "Time.Parse" => {
            let call = TEMPORAL_TIME_PARSE.call([v(arguments[0])]);
            emit_temporal(
                text,
                block_id,
                state,
                &format!("v{}", destination.0),
                call,
                &[DiagId::INVALID_TIME],
            );
        }
        "Timestamp.Parse" => {
            let call = TEMPORAL_TIMESTAMP_PARSE.call([v(arguments[0])]);
            emit_temporal(
                text,
                block_id,
                state,
                &format!("v{}", destination.0),
                call,
                &[DiagId::PARSE_ERROR],
            );
        }
        "Timestamp.Format" => {
            let arg_ty = analysis.values.get(&arguments[0]).unwrap_or_else(|| {
                panic!(
                    "{}",
                    bn_catalog::text("llvm", "msg.validated_timestamp_argument")
                )
            });
            let value = crate::coercions::extend_to_i64(text, arguments[0], arg_ty);
            let call = TEMPORAL_TIMESTAMP_FORMAT.call([value]);
            emit_temporal(
                text,
                block_id,
                state,
                &format!("v{}", destination.0),
                call,
                &[DiagId::FORMAT_OUT_OF_RANGE],
            );
        }
        "TimeZone.Offset" => {
            let arg_ty = analysis.values.get(&arguments[1]).unwrap_or_else(|| {
                panic!(
                    "{}",
                    bn_catalog::text("llvm", "msg.validated_timestamp_argument")
                )
            });
            let ts = crate::coercions::extend_to_i64(text, arguments[1], arg_ty);
            let call = TEMPORAL_TIMEZONE_OFFSET.call([v(arguments[0]), ts]);
            emit_temporal(
                text,
                block_id,
                state,
                &format!("v{}", destination.0),
                call,
                ZONE_FAILURES,
            );
        }
        "TimeZone.IsDST" => {
            let arg_ty = analysis.values.get(&arguments[1]).unwrap_or_else(|| {
                panic!(
                    "{}",
                    bn_catalog::text("llvm", "msg.validated_timestamp_argument")
                )
            });
            let ts = crate::coercions::extend_to_i64(text, arguments[1], arg_ty);
            let call_res = format!("dst_res{}", destination.0);
            let call = TEMPORAL_TIMEZONE_IS_DST.call([v(arguments[0]), ts]);
            emit_temporal(text, block_id, state, &call_res, call, ZONE_FAILURES);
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
            let ts = crate::coercions::extend_to_i64(text, arguments[0], arg_ty);
            let call = TEMPORAL_TIMESTAMP_AT_ZONE.call([ts, v(arguments[1])]);
            emit_temporal(
                text,
                block_id,
                state,
                &format!("v{}", destination.0),
                call,
                ZONE_FAILURES,
            );
        }
        "Timestamp.FromLocal" => {
            let call = TEMPORAL_TIMESTAMP_FROM_LOCAL.call([
                v(arguments[0]),
                v(arguments[1]),
                v(arguments[2]),
            ]);
            emit_temporal(
                text,
                block_id,
                state,
                &format!("v{}", destination.0),
                call,
                ZONE_FAILURES,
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
                crate::frame_guard::entered_by(
                    module,
                    name.strip_prefix("@super:").unwrap_or(name),
                    crate::calls::is_dispatched(module, name, arguments, analysis),
                ),
                state,
            );
            // A call from program code into a library member written in BN
            // names the program's call as the place a stop inside it is
            // reported (error.md; BDFL decision, 2026-11-26).
            // A call through an interface or a class enters the library when
            // any class the receiver may have runs a library body for it.
            let target = name.strip_prefix("@super:").unwrap_or(name);
            let targets = if state.library_body.is_some() {
                Vec::new()
            } else {
                library_targets(
                    module,
                    target,
                    !crate::calls::is_dispatched(module, name, arguments, analysis),
                )
            };
            let previous = (!targets.is_empty()).then(|| {
                crate::traps::enter_library_call(text, state, &targets, |text| {
                    let class = format!("siteclass{}", text.fresh_tag());
                    text.assign(&class, I::load(T::Ptr, v(arguments[0])));
                    O::reg(class)
                })
            });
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

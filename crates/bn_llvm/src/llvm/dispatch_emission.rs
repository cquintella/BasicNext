#![allow(clippy::wildcard_imports, clippy::too_many_lines)]
use super::*;
use crate::ir::{
    BinaryOp, CastOp, ICmpCond, InstSink as _, LlvmInst as I, LlvmOperand as O, LlvmType as T,
};
use crate::layout::{callback_error_ty, callback_value_ty, handle_result_ty};

pub(crate) fn lower_dispatch_emission(
    text: &mut crate::ir::LlvmModule,
    block_id: BlockId,
    instruction: &Instruction,
    analysis: &LoweringAnalysis<'_>,
    state: &mut EmissionState,
) -> bool {
    match instruction {
        Instruction::DispatchSubmit {
            destination,
            queue,
            task,
            arguments,
            ..
        } => {
            let d = destination.0;
            let r = |name: &str| O::reg(format!("dispatch{name}{d}"));
            let task_name = analysis
                .functions
                .get(task)
                .copied()
                .expect("validated async task target");
            if let Some(queue) = queue {
                let queue = I::extract(handle_result_ty(), O::reg(format!("v{}", queue.0)), 2);
                text.assign(format!("dispatchqueue{d}"), queue);
            }
            text.entry_alloca(format!("dispatchticket{d}"), T::I64);
            let mut has_handle = false;
            let (arg_ptr, arg_count) = if arguments.is_empty() {
                (O::null(), 0)
            } else {
                let cell = callback_value_ty();
                let block = T::Array(arguments.len(), Box::new(cell));
                text.entry_alloca(format!("dispatchargs{d}"), block.clone());
                text.emit(I::store(block.clone(), O::zero_initializer(), r("args")));
                let zero = vec![(T::I64, O::int(0)), (T::I64, O::int(0))];
                text.assign(
                    format!("dispatchargbase{d}"),
                    I::gep(block.clone(), r("args"), zero),
                );
                for (index, argument) in arguments.iter().enumerate() {
                    let a = |name: &str| O::reg(format!("dispatcharg{name}{d}_{index}"));
                    let argument_ty = analysis.values.get(argument).unwrap_or_else(|| {
                        panic!(
                            "{}",
                            bn_catalog::text("llvm", "msg.validated_dispatch_argument")
                        )
                    });
                    let kind_at = vec![
                        (T::I64, O::int(0)),
                        (T::I64, O::uint(index as u64)),
                        (T::I32, O::int(0)),
                    ];
                    text.assign(
                        format!("dispatcharg{d}_{index}"),
                        I::gep(block.clone(), r("args"), kind_at),
                    );
                    let is_handle = match argument_ty {
                        Type::ImportedNamed { name, .. } | Type::ImportedTypeName { name, .. } => {
                            dispatch_handle_name(name)
                        }
                        Type::Named(name) | Type::TypeName(name) => {
                            dispatch_handle_name(name)
                                || dispatch_handle_name(name.rsplit('.').next().unwrap_or(name))
                        }
                        _ => false,
                    };
                    has_handle |= is_handle;
                    let is_date_time = matches!(argument_ty, Type::Named(name) | Type::TypeName(name) if matches!(name.as_str(), "DATE" | "TIME" | "TIMESTAMP"));
                    let kind = if is_handle {
                        6
                    } else if is_date_time {
                        2
                    } else {
                        match argument_ty {
                            Type::Boolean => 1,
                            Type::Integer(_) | Type::IntegerLiteral(_) => 2,
                            Type::Float(_) | Type::FloatLiteral => 3,
                            Type::String => 4,
                            _ => unreachable!(
                                "{}",
                                bn_catalog::text("llvm", "msg.validated_dispatch_argument")
                            ),
                        }
                    };
                    text.emit(I::store(T::I32, O::int(kind), a("")));
                    let payload_at = vec![
                        (T::I64, O::int(0)),
                        (T::I64, O::uint(index as u64)),
                        (T::I32, O::int(2)),
                    ];
                    let payload = I::gep(block.clone(), r("args"), payload_at);
                    text.assign(format!("dispatchargpayload{d}_{index}"), payload);
                    let own = O::reg(format!("v{}", argument.0));
                    let (ty, value) = if is_handle {
                        let handle = I::extract(handle_result_ty(), own, 2);
                        text.assign(format!("dispatcharghandle{d}_{index}"), handle);
                        (T::I64, a("handle"))
                    } else if is_date_time {
                        if llvm_type(argument_ty) == Some(T::I32) {
                            let wide = I::cast(CastOp::ZExt, T::I32, own, T::I64);
                            text.assign(format!("dispatchargdt{d}_{index}"), wide);
                            (T::I64, a("dt"))
                        } else {
                            (T::I64, own)
                        }
                    } else {
                        match argument_ty {
                            Type::Boolean => {
                                let wide = I::cast(CastOp::ZExt, T::I1, own, T::I64);
                                text.assign(format!("dispatchargbool{d}_{index}"), wide);
                                (T::I64, a("bool"))
                            }
                            Type::Float(_) | Type::FloatLiteral => {
                                let wide = Type::Float(FloatType::Float64);
                                let value = coerce_to_type(
                                    text,
                                    analysis.module,
                                    *argument,
                                    argument_ty,
                                    &wide,
                                );
                                (T::Double, value)
                            }
                            Type::String => (T::Ptr, own),
                            _ => {
                                let wide = Type::Integer(IntegerType::Int64);
                                let value = coerce_to_type(
                                    text,
                                    analysis.module,
                                    *argument,
                                    argument_ty,
                                    &wide,
                                );
                                (T::I64, value)
                            }
                        }
                    };
                    text.emit(I::store(ty, value, a("payload")));
                }
                (r("argbase"), arguments.len())
            };
            // The task runs on its own ARC core, where the ids of this one mean
            // nothing: its context holds the objects they name.
            let (context, drop_context) = if has_handle {
                crate::ir::write_declarations(
                    text,
                    &[&runtime_abi::TASK_SHARE, &runtime_abi::TASK_SHARE_DROP],
                );
                let shared = vec![(T::Ptr, r("argbase")), (T::I32, O::uint(arg_count as u64))];
                text.assign(
                    format!("dispatchshares{d}"),
                    I::call(T::Ptr, runtime_abi::TASK_SHARE.name, shared),
                );
                (r("shares"), O::global(runtime_abi::TASK_SHARE_DROP.name))
            } else {
                (O::null(), O::null())
            };
            let ctx_arg =
                crate::native_call::emit_program_context(text, &format!("abictx{d}"), None);
            let submit = if queue.is_some() {
                let args = vec![
                    ctx_arg,
                    (T::I64, r("queue")),
                    (T::Ptr, O::global(dispatch_trampoline_symbol(task_name))),
                    (T::Ptr, context),
                    (T::Ptr, drop_context),
                    (T::Ptr, arg_ptr),
                    (T::I32, O::uint(arg_count as u64)),
                    (T::Ptr, r("ticket")),
                ];
                text.declare_external(crate::ir::ExternalSignature {
                    name: "bn_dispatch_queue_async".to_string(),
                    ret: T::I32,
                    params: vec![
                        T::Ptr,
                        T::I64,
                        T::Ptr,
                        T::Ptr,
                        T::Ptr,
                        T::Ptr,
                        T::I32,
                        T::Ptr,
                    ],
                    variadic: false,
                });
                I::call(T::I32, "bn_dispatch_queue_async", args)
            } else {
                let args = vec![
                    ctx_arg,
                    (T::Ptr, O::global(dispatch_trampoline_symbol(task_name))),
                    (T::Ptr, context),
                    (T::Ptr, drop_context),
                    (T::Ptr, arg_ptr),
                    (T::I32, O::uint(arg_count as u64)),
                    (T::Ptr, r("ticket")),
                ];
                text.declare_external(crate::ir::ExternalSignature {
                    name: "bn_rt_core_async_submit".to_string(),
                    ret: T::I32,
                    params: vec![T::Ptr, T::Ptr, T::Ptr, T::Ptr, T::Ptr, T::I32, T::Ptr],
                    variadic: false,
                });
                I::call(T::I32, "bn_rt_core_async_submit", args)
            };
            text.assign(format!("dispatchrc{d}"), submit);
            crate::native_call::emit_adopt_report(text, d);
            text.assign(format!("dispatchhandle{d}"), I::load(T::I64, r("ticket")));
            emit_handle_result(
                text,
                *destination,
                &O::reg(format!("dispatchrc{d}")),
                &O::reg(format!("dispatchhandle{d}")),
            );
        }
        Instruction::DispatchAwait {
            destination,
            ticket,
            timeout,
            ty,
            ..
        } => {
            let d = destination.0;
            let r = |name: &str| O::reg(format!("dispatch{name}{d}"));
            let is_core_task = analysis.values.get(ticket).is_some_and(|handle_ty| {
                matches!(handle_ty, Type::Named(name) if name == "Task")
                    || matches!(handle_ty, Type::Alternative(alts) if alts.iter().any(|t| matches!(t, Type::Named(name) if name == "Task")))
            });
            let ticket = I::extract(handle_result_ty(), O::reg(format!("v{}", ticket.0)), 2);
            text.assign(format!("dispatchticket{d}"), ticket);
            let timeout_ty = analysis
                .values
                .get(timeout)
                .expect("validated timeout type");
            let timeout = extend_to_i64(text, *timeout, timeout_ty);
            // C callback value and error layouts. Reserve alignment for the
            // union payload and the error message pointer.
            let result = callback_value_ty();
            let error = callback_error_ty();
            text.entry_alloca(format!("dispatchresult{d}"), result.clone());
            text.entry_alloca(format!("dispatcherror{d}"), error.clone());
            text.emit(I::store(result, O::zero_initializer(), r("result")));
            text.emit(I::store(error, O::zero_initializer(), r("error")));
            let ctx_arg =
                crate::native_call::emit_program_context(text, &format!("abictx{d}"), None);
            let mut args = vec![ctx_arg, (T::I64, r("ticket")), (T::I64, timeout)];
            let await_fn = if is_core_task {
                let expected = bn_types::task_result::expected_tag(ty);
                if expected == bn_types::task_result::DISCARD {
                    args.push((T::Ptr, O::null()));
                    "bn_rt_core_async_await"
                } else {
                    args.push((T::I32, O::int(i64::from(expected))));
                    args.push((T::Ptr, r("result")));
                    "bn_rt_core_async_await_typed"
                }
            } else {
                args.push((T::Ptr, r("result")));
                "bn_dispatch_ticket_await"
            };
            args.push((T::Ptr, r("error")));
            text.declare_external(crate::ir::ExternalSignature {
                name: await_fn.to_string(),
                ret: T::I32,
                params: args.iter().map(|(ty, _)| ty.clone()).collect(),
                variadic: false,
            });
            let call = I::call(T::I32, await_fn, args);
            let alternatives = match ty {
                Type::Alternative(alternatives)
                    if llvm_type(ty) == Some(crate::layout::handle_result_ty()) =>
                {
                    alternatives.as_slice()
                }
                _ => &[],
            };
            let is_handle_result = alternatives.iter().any(|ty| match ty {
                Type::ImportedNamed { name, .. } | Type::ImportedTypeName { name, .. } => {
                    dispatch_handle_name(name)
                }
                Type::Named(name) | Type::TypeName(name) => {
                    dispatch_handle_name(name)
                        || dispatch_handle_name(name.rsplit('.').next().unwrap_or(name))
                }
                _ => false,
            });
            let is_date_time_result = alternatives.iter().any(|ty| {
                matches!(
                    ty,
                    Type::Named(name) | Type::TypeName(name) if matches!(name.as_str(), "DATE" | "TIME" | "TIMESTAMP")
                )
            });
            // The `bn_rt` value kind of the result and the type of its payload.
            let kind = if integer_or_error(alternatives) || is_date_time_result {
                Some((2, T::I64))
            } else if float_or_error(alternatives) {
                Some((3, T::Double))
            } else if string_or_error(alternatives) {
                Some((4, T::Ptr))
            } else if boolean_or_error(alternatives) {
                Some((1, T::I64))
            } else if is_handle_result {
                Some((6, T::I64))
            } else {
                None
            };
            text.assign(format!("dispatchrc{d}"), call);
            crate::native_call::emit_adopt_report(text, d);
            match kind {
                Some((kind, payload)) => {
                    emit_dispatch_result(
                        text,
                        d,
                        &O::reg(format!("dispatchrc{d}")),
                        kind,
                        &payload,
                        block_id,
                        state,
                    );
                }
                None => crate::host_results::emit_void_result(
                    text,
                    *destination,
                    &O::reg(format!("dispatchrc{d}")),
                ),
            }
        }
        _ => return false,
    }
    true
}

/// The `T OR Error` of an `AWAIT`: `%dispatchresult{d}` holds the value of
/// `kind` 8 bytes in. On failure slot 1 is the `Error` the runtime recorded
/// and slot 2 its code, as `emit_status_result` builds them.
fn emit_dispatch_result(
    text: &mut crate::ir::LlvmModule,
    d: u32,
    rc: &O,
    kind: i64,
    payload: &T,
    block_id: BlockId,
    state: &mut EmissionState,
) {
    let r = |name: &str| O::reg(format!("dispatch{name}{d}"));
    let union = handle_result_ty();
    let success = take_continuation(block_id, state);
    let failure = take_continuation(block_id, state);
    let join = take_continuation(block_id, state);
    text.assign(
        format!("dispatchrcok{d}"),
        I::icmp(ICmpCond::Eq, T::I32, rc.clone(), O::int(0)),
    );
    text.emit(I::CondBr {
        cond: r("rcok"),
        true_dest: success.clone(),
        false_dest: failure.clone(),
    });
    state.control_flow.label(text, failure.clone());
    text.emit(I::Br { dest: join.clone() });
    state.control_flow.label(text, success.clone());
    text.assign(format!("dispatchkind{d}"), I::load(T::I32, r("result")));
    text.assign(
        format!("dispatchok{d}"),
        I::icmp(ICmpCond::Eq, T::I32, r("kind"), O::int(kind)),
    );
    let at = vec![(T::I64, O::int(0)), (T::I32, O::int(2))];
    text.assign(
        format!("dispatchpayload{d}"),
        I::gep(callback_value_ty(), r("result"), at),
    );
    text.assign(
        format!("dispatchvalue{d}"),
        I::load(payload.clone(), r("payload")),
    );
    let value = if *payload == T::Double {
        let bits = I::cast(CastOp::BitCast, T::Double, r("value"), T::I64);
        text.assign(format!("dispatchbits{d}"), bits);
        r("bits")
    } else {
        r("value")
    };
    text.emit(I::Br { dest: join.clone() });
    state.control_flow.label(text, join);
    text.assign(
        format!("dispatchgood{d}"),
        I::Phi {
            ty: T::I1,
            incoming: vec![
                (r("ok"), success.clone()),
                (O::bool(false), failure.clone()),
            ],
        },
    );
    let payload_type = if *payload == T::Ptr { T::Ptr } else { T::I64 };
    text.assign(
        format!("dispatchsafevalue{d}"),
        I::Phi {
            ty: payload_type,
            incoming: vec![(value, success), (O::zero_initializer(), failure)],
        },
    );
    let value = r("safevalue");
    let flag = I::binary(BinaryOp::Xor, T::I1, r("good"), O::bool(true));
    text.assign(format!("dispatcherrorflag{d}"), flag);
    let wide = I::cast(CastOp::ZExt, T::I1, r("errorflag"), T::I32);
    text.assign(format!("dispatcherrint{d}"), wide);
    let args = vec![(T::I32, r("errint")), (T::Ptr, O::null())];
    text.assign(
        format!("dispatchfail{d}"),
        I::call(T::Ptr, "bn_rt_error_take", args),
    );
    let args = vec![(T::Ptr, r("fail"))];
    text.assign(
        format!("dispatchcode{d}"),
        I::call(T::I64, "bn_rt_error_code", args),
    );
    let head = I::insert(union.clone(), O::undef(), T::I1, r("errorflag"), 0);
    text.assign(format!("dispatchagg0{d}"), head);
    // A STRING travels in slot 1; the other kinds in slot 2.
    let (wrap, ok_pointer, ok_payload) = if *payload == T::Ptr {
        (O::reg(format!("vwrap{d}")), value, O::int(0))
    } else {
        (r("agg1wrap"), O::null(), value)
    };
    let pointer = I::select(r("errorflag"), T::Ptr, r("fail"), ok_pointer);
    text.assign(wrap.to_string(), pointer);
    text.assign(
        format!("dispatchagg1{d}"),
        I::insert(union.clone(), r("agg0"), T::Ptr, wrap, 1),
    );
    let slot = I::select(r("errorflag"), T::I64, r("code"), ok_payload);
    text.assign(format!("dispatchslot{d}"), slot);
    text.assign(
        format!("v{d}"),
        I::insert(union, r("agg1"), T::I64, r("slot"), 2),
    );
}

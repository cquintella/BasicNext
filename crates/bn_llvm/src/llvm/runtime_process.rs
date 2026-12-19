// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

// Process, clock and console lowering: HOST.NumProcs, HOST.Exec,
// HOST.Clock and HOST.Console calls into `bn_rt`.
#![allow(
    clippy::wildcard_imports,
    clippy::match_same_arms,
    clippy::too_many_lines
)]
use super::*;
use crate::ir::{
    CastOp, Declaration as _, ExternalSignature, ICmpCond, InstSink, LlvmInst, LlvmOperand,
    LlvmType::{I1, I32, I64, Ptr},
    RuntimeFn,
};
use crate::layout::{handle_result_ty, vector_ty};
use runtime_abi::{
    CLOCK_NOW, CLOCK_TIMER, CONFIG_GET, CONFIG_SET, CONSOLE_BEEP, CONSOLE_CLS, CONSOLE_CLS_COLOR,
    CONSOLE_FLUSH, CONSOLE_HIDE_CURSOR, CONSOLE_NUM_COLORS, CONSOLE_NUM_COLS, CONSOLE_NUM_ROWS,
    CONSOLE_PRINT_AT, CONSOLE_PRINT_AT_COLOR, CONSOLE_READ_AT, CONSOLE_SET_FOREGROUND,
    CONSOLE_SHOW_CURSOR, ENV_GET, ENV_HAS, ERROR_TAKE, EXEC_RESULT_RETURN_CODE, EXEC_RESULT_STDERR,
    EXEC_RESULT_STDOUT, EXEC_RUN, HOST_NUM_PROCS, KEYBOARD_FLUSH, KEYBOARD_IS_DOWN,
    KEYBOARD_KEY_AVAILABLE, KEYBOARD_POLL_KEY,
};

fn declare_runtime_fn<const N: usize>(text: &mut crate::ir::LlvmModule, decl: &RuntimeFn<N>) {
    let signature = decl.signature();
    text.declare_external(ExternalSignature {
        name: signature.name.to_owned(),
        ret: signature.ret,
        params: signature.params,
        variadic: signature.variadic,
    });
}

fn console_i32_arg(
    text: &mut crate::ir::LlvmModule,
    analysis: &LoweringAnalysis<'_>,
    value: ValueId,
) -> LlvmOperand {
    extend_to_i32(
        text,
        value,
        analysis
            .values
            .get(&value)
            .expect("validated console integer argument"),
    )
}

pub(crate) fn lower_process_call(
    text: &mut crate::ir::LlvmModule,
    block_id: BlockId,
    destination: ValueId,
    name: &str,
    arguments: &[ValueId],
    analysis: &LoweringAnalysis<'_>,
    state: &mut EmissionState,
) {
    let dest = destination.0;
    let reg = LlvmOperand::reg;
    match name {
        "HOST.Env.Get" | bn_types::HOST_CONFIG_GET => {
            let get = if name == bn_types::HOST_CONFIG_GET {
                CONFIG_GET
            } else {
                ENV_GET
            };
            text.assign(format!("envout{dest}"), LlvmInst::alloca(Ptr));
            text.assign(
                format!("envrc{dest}"),
                get.call([value_reg(arguments[0]), reg(format!("envout{dest}"))]),
            );
            text.assign(
                format!("envval{dest}"),
                LlvmInst::load(Ptr, reg(format!("envout{dest}"))),
            );
            emit_status_result(
                text,
                destination,
                &LlvmOperand::reg(format!("envrc{dest}")),
                None,
                &LlvmOperand::reg(format!("envval{dest}")),
                &LlvmOperand::int(0),
            );
        }
        "HOST.Env.Has" => {
            let name = value_reg(arguments[0]);
            emit_i32_out_call(text, destination, "envhas", CastOp::ZExt, |out| {
                ENV_HAS.call([name, out])
            });
        }
        bn_types::HOST_CONFIG_SET => {
            let call = CONFIG_SET.call([value_reg(arguments[0]), value_reg(arguments[1])]);
            emit_status_call(text, destination, "configrc", call);
        }
        bn_catalog::keyboard::OP_KEY_AVAILABLE => {
            declare_runtime_fn(text, &KEYBOARD_KEY_AVAILABLE);
            emit_i32_out_call(text, destination, "kbavail", CastOp::ZExt, |out| {
                KEYBOARD_KEY_AVAILABLE.call([out])
            });
        }
        bn_catalog::keyboard::OP_POLL_KEY => {
            declare_runtime_fn(text, &KEYBOARD_POLL_KEY);
            emit_i32_out_call(text, destination, "kbpoll", CastOp::SExt, |out| {
                KEYBOARD_POLL_KEY.call([out])
            });
        }
        bn_catalog::keyboard::OP_IS_DOWN => {
            declare_runtime_fn(text, &KEYBOARD_IS_DOWN);
            let code_arg = console_i32_arg(text, analysis, arguments[0]);
            emit_i32_out_call(text, destination, "kbdown", CastOp::ZExt, |out| {
                KEYBOARD_IS_DOWN.call([code_arg, out])
            });
        }
        bn_catalog::keyboard::OP_FLUSH => {
            declare_runtime_fn(text, &KEYBOARD_FLUSH);
            emit_status_call(text, destination, "kbflushrc", KEYBOARD_FLUSH.call([]));
        }
        "HOST.NumProcs" => {
            emit_i32_out_call(text, destination, "numprocs", CastOp::SExt, |out| {
                HOST_NUM_PROCS.call([out])
            });
        }
        "HOST.Exec.Run" => {
            let vector = vector_ty();
            text.assign(
                format!("execargs{dest}"),
                LlvmInst::extract(vector.clone(), value_reg(arguments[1]), 0),
            );
            text.assign(
                format!("execargc{dest}"),
                LlvmInst::extract(vector, value_reg(arguments[1]), 1),
            );
            text.assign(format!("execout{dest}"), LlvmInst::alloca(I64));
            text.emit(LlvmInst::store(
                I64,
                LlvmOperand::int(0),
                reg(format!("execout{dest}")),
            ));
            text.assign(
                format!("execrc{dest}"),
                EXEC_RUN.call([
                    value_reg(arguments[0]),
                    reg(format!("execargs{dest}")),
                    reg(format!("execargc{dest}")),
                    reg(format!("execout{dest}")),
                ]),
            );
            text.assign(
                format!("execresult{dest}"),
                LlvmInst::load(I64, reg(format!("execout{dest}"))),
            );
            text.assign(
                format!("execerr{dest}"),
                LlvmInst::icmp(
                    ICmpCond::Ne,
                    I32,
                    reg(format!("execrc{dest}")),
                    LlvmOperand::int(0),
                ),
            );
            text.assign(
                format!("execerrcode{dest}"),
                LlvmInst::cast(CastOp::SExt, I32, reg(format!("execrc{dest}")), I64),
            );
            text.assign(
                format!("execpayload{dest}"),
                LlvmInst::select(
                    reg(format!("execerr{dest}")),
                    I64,
                    reg(format!("execerrcode{dest}")),
                    reg(format!("execresult{dest}")),
                ),
            );
            text.assign(
                format!("execagg{dest}"),
                LlvmInst::insert(
                    handle_result_ty(),
                    LlvmOperand::undef(),
                    I1,
                    reg(format!("execerr{dest}")),
                    0,
                ),
            );
            text.assign(
                format!("execerrint{dest}"),
                LlvmInst::cast(CastOp::ZExt, I1, reg(format!("execerr{dest}")), I32),
            );
            text.assign(
                format!("execaggpwrap{dest}"),
                ERROR_TAKE.call([reg(format!("execerrint{dest}")), LlvmOperand::null()]),
            );
            text.assign(
                format!("execaggp{dest}"),
                LlvmInst::insert(
                    handle_result_ty(),
                    reg(format!("execagg{dest}")),
                    Ptr,
                    reg(format!("execaggpwrap{dest}")),
                    1,
                ),
            );
            text.assign(
                format!("v{dest}"),
                LlvmInst::insert(
                    handle_result_ty(),
                    reg(format!("execaggp{dest}")),
                    I64,
                    reg(format!("execpayload{dest}")),
                    2,
                ),
            );
        }
        "HOST.Exec.Result.ReturnCode" | "HOST.Exec.Result.Stdout" | "HOST.Exec.Result.Stderr" => {
            let payload = format!("execpayload{}", arguments[0].0);
            text.assign(
                payload.clone(),
                LlvmInst::extract(handle_result_ty(), value_reg(arguments[0]), 2),
            );
            let handle = [reg(payload)];
            let call = match name {
                "HOST.Exec.Result.ReturnCode" => EXEC_RESULT_RETURN_CODE.call(handle),
                "HOST.Exec.Result.Stdout" => EXEC_RESULT_STDOUT.call(handle),
                _ => EXEC_RESULT_STDERR.call(handle),
            };
            text.assign(format!("v{dest}"), call);
        }
        "HOST.Clock.Now" => text.assign(format!("v{dest}"), CLOCK_NOW.call([])),
        "HOST.Clock.Timer" => text.assign(format!("v{dest}"), CLOCK_TIMER.call([])),
        "HOST.Console.Cls"
        | "HOST.Console.Beep"
        | "HOST.Console.PrintAt"
        | bn_catalog::console::OPERATION_HIDE_CURSOR
        | bn_catalog::console::OPERATION_SHOW_CURSOR
        | bn_catalog::console::OPERATION_FLUSH
        | bn_catalog::console::OPERATION_SET_FOREGROUND => {
            let call = match name {
                "HOST.Console.Cls" => {
                    if arguments.is_empty() {
                        CONSOLE_CLS.call([])
                    } else {
                        declare_runtime_fn(text, &CONSOLE_CLS_COLOR);
                        let color = console_i32_arg(text, analysis, arguments[0]);
                        CONSOLE_CLS_COLOR.call([color])
                    }
                }
                "HOST.Console.Beep" => CONSOLE_BEEP.call([]),
                bn_catalog::console::OPERATION_HIDE_CURSOR => {
                    declare_runtime_fn(text, &CONSOLE_HIDE_CURSOR);
                    CONSOLE_HIDE_CURSOR.call([])
                }
                bn_catalog::console::OPERATION_SHOW_CURSOR => {
                    declare_runtime_fn(text, &CONSOLE_SHOW_CURSOR);
                    CONSOLE_SHOW_CURSOR.call([])
                }
                bn_catalog::console::OPERATION_FLUSH => {
                    declare_runtime_fn(text, &CONSOLE_FLUSH);
                    CONSOLE_FLUSH.call([])
                }
                bn_catalog::console::OPERATION_SET_FOREGROUND => {
                    declare_runtime_fn(text, &CONSOLE_SET_FOREGROUND);
                    let color = console_i32_arg(text, analysis, arguments[0]);
                    CONSOLE_SET_FOREGROUND.call([color])
                }
                _ => {
                    let column = console_i32_arg(text, analysis, arguments[0]);
                    let row = console_i32_arg(text, analysis, arguments[1]);
                    if arguments.len() == 4 {
                        declare_runtime_fn(text, &CONSOLE_PRINT_AT_COLOR);
                        let color = console_i32_arg(text, analysis, arguments[3]);
                        CONSOLE_PRINT_AT_COLOR.call([column, row, value_reg(arguments[2]), color])
                    } else {
                        CONSOLE_PRINT_AT.call([column, row, value_reg(arguments[2])])
                    }
                }
            };
            emit_checked_i32_eq_zero(text, block_id, destination, call, CONSOLE_FAILURES, state);
        }
        "HOST.Console.NumCols" => {
            emit_checked_i32(
                text,
                block_id,
                destination,
                CONSOLE_NUM_COLS.call([]),
                &format!("v{dest}"),
                ICmpCond::Slt,
                CONSOLE_FAILURES,
                state,
            );
        }
        "HOST.Console.NumRows" => {
            emit_checked_i32(
                text,
                block_id,
                destination,
                CONSOLE_NUM_ROWS.call([]),
                &format!("v{dest}"),
                ICmpCond::Slt,
                CONSOLE_FAILURES,
                state,
            );
        }
        bn_catalog::console::OPERATION_NUM_COLORS => {
            declare_runtime_fn(text, &CONSOLE_NUM_COLORS);
            emit_checked_i32(
                text,
                block_id,
                destination,
                CONSOLE_NUM_COLORS.call([]),
                &format!("v{dest}"),
                ICmpCond::Slt,
                CONSOLE_FAILURES,
                state,
            );
        }
        bn_catalog::console::OPERATION_READ_AT => {
            declare_runtime_fn(text, &CONSOLE_READ_AT);
            let column = console_i32_arg(text, analysis, arguments[0]);
            let row = console_i32_arg(text, analysis, arguments[1]);
            text.assign(format!("readatout{dest}"), LlvmInst::alloca(Ptr));
            let call = CONSOLE_READ_AT.call([column, row, reg(format!("readatout{dest}"))]);
            emit_checked_i32(
                text,
                block_id,
                destination,
                call,
                &format!("readatrc{dest}"),
                ICmpCond::Ne,
                CONSOLE_FAILURES,
                state,
            );
            text.assign(
                format!("v{dest}"),
                LlvmInst::load(Ptr, reg(format!("readatout{dest}"))),
            );
        }
        _ => unreachable!("validated bn_rt host call"),
    }
}

/// The identities a `HOST.Console` runtime call can record
/// (`ConsoleError::failure`, plus the call-boundary policy re-check).
pub(crate) const CONSOLE_FAILURES: &[bn_diag::DiagId] = &[
    bn_diag::DiagId::HOST_CAPABILITY_UNAVAILABLE,
    bn_diag::DiagId::INDEX_OUT_OF_BOUNDS,
    bn_diag::DiagId::OUT_OF_RANGE,
    bn_diag::DiagId::OUTPUT_ERROR,
    bn_diag::DiagId::NUMERIC_OVERFLOW,
    bn_diag::DiagId::EXECUTION_POLICY_DENIED,
];

/// Lowers a runtime call that returns a status and writes one `i32` through
/// its last (out) parameter: the out-slot is reserved in the entry block,
/// `<prefix>rc = call(<prefix>out)`, and the result is the `INTEGER` or
/// `BOOLEAN OR Error` built from the status and the slot widened by `extend`.
fn emit_i32_out_call(
    text: &mut crate::ir::LlvmModule,
    destination: ValueId,
    prefix: &str,
    extend: CastOp,
    call: impl FnOnce(LlvmOperand) -> LlvmInst,
) {
    let dest = destination.0;
    let out = format!("{prefix}out{dest}");
    let status = format!("{prefix}rc{dest}");
    let loaded = format!("{prefix}val{dest}");
    let widened = format!("{prefix}ext{dest}");
    text.entry_alloca(out.clone(), I32);
    text.assign(status.clone(), call(LlvmOperand::reg(out.clone())));
    text.assign(loaded.clone(), LlvmInst::load(I32, LlvmOperand::reg(out)));
    text.assign(
        widened.clone(),
        LlvmInst::cast(extend, I32, LlvmOperand::reg(loaded), I64),
    );
    emit_status_result(
        text,
        destination,
        &LlvmOperand::reg(status),
        None,
        &LlvmOperand::null(),
        &LlvmOperand::reg(widened),
    );
}

/// Lowers a runtime call that only returns a status: `<status><dest> = call`,
/// and the result is `VOID OR Error`.
fn emit_status_call(
    text: &mut crate::ir::LlvmModule,
    destination: ValueId,
    status: &str,
    call: LlvmInst,
) {
    let status = format!("{status}{}", destination.0);
    text.assign(status.clone(), call);
    emit_status_result(
        text,
        destination,
        &LlvmOperand::reg(status),
        None,
        &LlvmOperand::null(),
        &LlvmOperand::int(0),
    );
}

// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

use std::ffi::{c_char, c_void};
use std::io::Write as _;

use bn_abi::callback::{BnCallbackBytes, BnCallbackPayload, BnCallbackValue, BnCallbackValueKind};
use bn_ir::{Module, ModuleId, ValidatedModule};
use bn_types::Type;

pub(crate) struct AsyncTaskContext {
    pub(crate) module: ValidatedModule,
    pub(crate) task: String,
    pub(crate) arguments: Vec<bn_value::Value>,
    /// The library object of each argument that names one, held for the task.
    pub(crate) shares: Vec<Option<bn_rt::arc::LibraryShare>>,
    pub(crate) host: crate::HostEnv,
    pub(crate) output_sink: Option<crate::task_output::TaskOutput>,
    pub(crate) library_origin: Option<(usize, bn_source::Span)>,
}

/// Context for a library callback executed in an isolated interpreter.
pub(crate) struct CallbackContext {
    pub(crate) module: ValidatedModule,
    pub(crate) task: String,
    pub(crate) handle_params: Vec<Option<(String, String)>>,
    pub(crate) host: crate::HostEnv,
    pub(crate) output_sink: Option<crate::task_output::TaskOutput>,
}

/// Hands what a run wrote to the caller's sink, or, with none, writes each
/// part to the process stream it names, in order.
pub(crate) fn flush_captured_output(
    output_sink: Option<&crate::task_output::TaskOutput>,
    output: &crate::task_output::TaskOutput,
) {
    let taken = output.take();
    if let Some(sink) = output_sink {
        sink.extend(taken);
        return;
    }
    if let Some(notice) = taken.dropped_notice() {
        let _ = bn_rt::StandardStream::Error.write_all(notice.as_bytes());
    }
    for (error, bytes) in taken.parts {
        if error {
            let _ = bn_rt::StandardStream::Error.write_all(&bytes);
        } else {
            let mut stdout = bn_rt::StandardStream::Output;
            let _ = stdout.write_all(&bytes);
            let _ = stdout.flush();
        }
    }
}

pub(crate) fn pack_callback_value(value: &bn_value::Value) -> BnCallbackValue {
    match value {
        bn_value::Value::NotAvailable => BnCallbackValue {
            kind: BnCallbackValueKind::NotAvailable,
            flags: 0,
            payload: BnCallbackPayload { integer: 0 },
        },
        bn_value::Value::EndOfFile => BnCallbackValue {
            kind: BnCallbackValueKind::EndOfFile,
            flags: 0,
            payload: BnCallbackPayload { integer: 0 },
        },
        bn_value::Value::Boolean(flag) => BnCallbackValue {
            kind: BnCallbackValueKind::Boolean,
            flags: 0,
            // The whole word: a receiver may read more than the first byte.
            payload: BnCallbackPayload {
                integer: i64::from(*flag),
            },
        },
        bn_value::Value::Integer(number, _) => BnCallbackValue {
            kind: BnCallbackValueKind::Integer,
            flags: 0,
            payload: BnCallbackPayload {
                integer: i64::try_from(*number).unwrap_or(0),
            },
        },
        bn_value::Value::Float(number, _) => BnCallbackValue {
            kind: BnCallbackValueKind::Float,
            flags: 0,
            payload: BnCallbackPayload { floating: *number },
        },
        bn_value::Value::LibraryHandle { id, .. } => BnCallbackValue {
            kind: BnCallbackValueKind::Handle,
            flags: 0,
            payload: BnCallbackPayload { handle: *id },
        },
        bn_value::Value::String(text) => {
            let ptr = bn_rt::string::c_string_from_bytes(text.as_bytes());
            BnCallbackValue {
                kind: BnCallbackValueKind::String,
                flags: 0,
                payload: BnCallbackPayload {
                    bytes: BnCallbackBytes {
                        data: ptr.cast::<u8>(),
                        length: u32::try_from(text.len()).unwrap_or(u32::MAX),
                    },
                },
            }
        }
        bn_value::Value::Date(days) => BnCallbackValue {
            kind: BnCallbackValueKind::Integer,
            flags: 0,
            payload: BnCallbackPayload {
                integer: i64::from(*days),
            },
        },
        bn_value::Value::Time(time) => BnCallbackValue {
            kind: BnCallbackValueKind::Integer,
            flags: 0,
            payload: BnCallbackPayload {
                integer: i64::from(*time),
            },
        },
        _ => BnCallbackValue::null(),
    }
}

/// Extracts `(provider, kind)` pairs for any imported library handle
/// parameters declared on callback `task`.
pub(crate) fn callback_handle_params(module: &Module, task: &str) -> Vec<Option<(String, String)>> {
    (module.functions.iter())
        .find(|function| function.name == task)
        .map_or(&[][..], |function| function.parameters.as_slice())
        .iter()
        .map(|parameter| match &parameter.ty {
            Type::ImportedNamed {
                module: imported_id,
                name,
            } => {
                let provider = module.standard_library_of(ModuleId::from(*imported_id))?;
                Some((provider.to_owned(), name.clone()))
            }
            _ => None,
        })
        .collect()
}

/// Runs a task; `Err` holds the `Cause` of the diagnostic that ended it.
pub(crate) fn run_async_task(task_ctx: &AsyncTaskContext) -> Result<crate::Flow, String> {
    #[cfg(test)]
    panic_test::fire(&task_ctx.task);
    let mut input = std::io::Cursor::new(Vec::<u8>::new());
    let captured = crate::task_output::TaskOutput::default();
    let mut output = captured.writer(bn_ir::OutputStream::Standard);
    let outcome = captured.capture(|| {
        crate::execute_named_flow_with_host(
            &task_ctx.module,
            &task_ctx.task,
            task_ctx.arguments.clone(),
            &task_ctx.shares,
            &mut input,
            &mut output,
            &task_ctx.host,
            task_ctx.library_origin,
        )
    });
    let outcome =
        outcome.map_err(|diagnostic| task_ctx.host.run_failures.end_run(diagnostic, &captured));
    flush_captured_output(task_ctx.output_sink.as_ref(), &captured);
    outcome
}

/// Runs a callback; `Err` holds the `Cause` of the diagnostic that ended it.
pub(crate) fn run_library_callback(
    task_ctx: &CallbackContext,
    resolved_args: Vec<crate::CallbackArgument>,
) -> Result<crate::Flow, String> {
    let mut input = std::io::Cursor::new(Vec::<u8>::new());
    let captured = crate::task_output::TaskOutput::default();
    let mut output = captured.writer(bn_ir::OutputStream::Standard);
    let functions = &task_ctx.module.functions;
    let outcome = match functions
        .iter()
        .find(|function| function.name == task_ctx.task)
    {
        Some(function) => captured.capture(|| {
            crate::execute_callback_with_host(
                &task_ctx.module,
                function,
                resolved_args,
                &mut input,
                &mut output,
                &task_ctx.host,
            )
        }),
        None => Err(crate::runtime_error(
            bn_diag::DiagId::FUNCTION_NOT_FOUND,
            bn_catalog::fill(
                "frontend",
                "msg.function_not_found",
                &[("name", &task_ctx.task)],
            ),
            bn_source::Span::unknown(),
        )),
    };
    let outcome =
        outcome.map_err(|diagnostic| task_ctx.host.run_failures.end_run(diagnostic, &captured));
    flush_captured_output(task_ctx.output_sink.as_ref(), &captured);
    outcome
}

/// Converts a [`BnCallbackValueKind`] result from a callback wait back into
/// a [`bn_value::Value`].
#[must_use]
pub(crate) fn unpack_callback_result(
    kind: BnCallbackValueKind,
    bits: u64,
    ptr: *mut c_void,
) -> bn_value::Value {
    match kind {
        BnCallbackValueKind::Null | BnCallbackValueKind::Bytes => bn_value::Value::Null,
        BnCallbackValueKind::NotAvailable => bn_value::Value::NotAvailable,
        BnCallbackValueKind::EndOfFile => bn_value::Value::EndOfFile,
        BnCallbackValueKind::Boolean => bn_value::Value::Boolean(bits != 0),
        BnCallbackValueKind::Integer | BnCallbackValueKind::Handle => {
            bn_value::Value::Integer(i128::from(bits.cast_signed()), bn_types::IntegerType::Int64)
        }
        BnCallbackValueKind::Float => {
            bn_value::Value::Float(f64::from_bits(bits), bn_types::FloatType::Float64)
        }
        BnCallbackValueKind::String => {
            let text = bn_rt::string::string_text(ptr.cast::<c_char>()).unwrap_or_default();
            let _ = bn_rt::string::bn_rt_str_release(ptr.cast::<c_char>());
            bn_value::Value::String(bn_value::shared_string(text))
        }
    }
}

/// A panic source for tests: no BN input makes the interpreter panic, so the
/// task boundary is tested by arming a task name here.
#[cfg(test)]
pub(crate) mod panic_test {
    use std::sync::{Mutex, PoisonError};

    static ARMED: Mutex<Vec<String>> = Mutex::new(Vec::new());

    pub(crate) fn arm(task: &str) {
        ARMED
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(task.to_owned());
    }

    /// Panics when `task` was armed, once.
    pub(crate) fn fire(task: &str) {
        let mut armed = ARMED.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(at) = armed.iter().position(|name| name == task) {
            drop(armed.remove(at));
            drop(armed);
            std::panic::resume_unwind(Box::new(task.to_owned()));
        }
    }
}

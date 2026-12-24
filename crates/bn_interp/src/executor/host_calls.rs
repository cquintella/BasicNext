//! HOST capability calls and the memory, object and output services behind them.

#![allow(clippy::wildcard_imports)]
use super::*;

fn host_unavailable(capability: &str, span: Span) -> Diagnostic {
    runtime_error(
        bn_diag::DiagId::HOST_CAPABILITY_UNAVAILABLE,
        format!("HOST.{capability} is not provided by this host"),
        span,
    )
}

pub(super) fn require_console(value: &Value, span: Span) -> Result<(), Diagnostic> {
    if matches!(value, Value::HostConsole) {
        Ok(())
    } else {
        Err(super::super::type_mismatch(
            "HOST.Console",
            "non-console value",
            "console operation",
            span,
        ))
    }
}

impl Executor<'_, '_> {
    /// Forwards what callbacks and finished tasks wrote.
    pub(crate) fn drain_async_outputs(&mut self) {
        for held in [self.callback_output.take(), self.async_output.take()] {
            self.forward_output(held);
        }
    }

    /// Writes each part to its stream in order; standard output is flushed
    /// before a standard-error part (console.md).
    pub(super) fn forward_output(&mut self, taken: bn_core_text::output_tail::TakenOutput) {
        // In a task, everything joins the task's own output, the count
        // of dropped lines included.
        let Err(taken) = crate::task_output::TaskOutput::extend_current(taken) else {
            return;
        };
        if let Some(notice) = taken.dropped_notice() {
            let _ = self.output.flush();
            let _ = self.host.error_stream().write_line(&notice);
        }
        for (error, bytes) in taken.parts {
            if error {
                let _ = self.output.flush();
                let _ = self.host.error_stream().write_bytes(&bytes);
            } else {
                let _ = self.output.write_all(&bytes);
            }
        }
    }

    /// `HOST.<capability>.<member>` served by a registered HOST provider.
    pub(super) fn host_provider_call(
        &mut self,
        capability: &str,
        member: &str,
        arguments: Vec<Value>,
        span: Span,
    ) -> Result<Value, Diagnostic> {
        let Some((key, mut provider)) = self.hosts.remove_entry(capability) else {
            return Err(host_unavailable(capability, span));
        };
        let result = provider.call(self, member, arguments, span);
        self.hosts.insert(key, provider);
        result
    }

    /// `NEW <class>()` owned by a HOST capability (`FS.File`).
    pub(crate) fn host_allocate(
        &mut self,
        capability: &'static str,
        class: &str,
        span: Span,
    ) -> Result<Value, Diagnostic> {
        let Some(mut provider) = self.hosts.remove(capability) else {
            return Err(host_unavailable(capability, span));
        };
        let result = provider.allocate(class, span);
        self.hosts
            .insert(std::borrow::Cow::Borrowed(capability), provider);
        result.unwrap_or_else(|| Err(host_unavailable(capability, span)))
    }

    /// One more binding holds a handle owned by a HOST capability.
    pub(crate) fn host_retain(&mut self, value: &Value, span: Span) -> Result<(), Diagnostic> {
        let capabilities: Vec<std::borrow::Cow<'static, str>> =
            self.hosts.keys().cloned().collect();
        for capability in capabilities {
            let mut provider = self.hosts.remove(capability.as_ref()).unwrap_or_else(|| {
                panic!("{}", bn_catalog::text("frontend", "msg.key_just_listed"))
            });
            let result = provider.retain(value, span);
            self.hosts.insert(capability, provider);
            if let Some(result) = result {
                return result;
            }
        }
        Err(runtime_error(
            bn_diag::DiagId::HOST_CAPABILITY_UNAVAILABLE,
            bn_catalog::text("frontend", "msg.no_host_capability_owns_this_handle"),
            span,
        ))
    }

    /// `RELEASE` of a handle owned by a HOST capability.
    pub(crate) fn host_release(&mut self, value: &Value, span: Span) -> Result<(), Diagnostic> {
        let capabilities: Vec<std::borrow::Cow<'static, str>> =
            self.hosts.keys().cloned().collect();
        for capability in capabilities {
            let mut provider = self.hosts.remove(capability.as_ref()).unwrap_or_else(|| {
                panic!("{}", bn_catalog::text("frontend", "msg.key_just_listed"))
            });
            let result = provider.release(value, span);
            self.hosts.insert(capability, provider);
            if let Some(result) = result {
                return result;
            }
        }
        Err(runtime_error(
            bn_diag::DiagId::HOST_CAPABILITY_UNAVAILABLE,
            bn_catalog::text("frontend", "msg.no_host_capability_owns_this_handle"),
            span,
        ))
    }
}

impl Executor<'_, '_> {
    /// `HOST` members that are language surface rather than a capability
    /// (`HOST.NumProcs`); every `HOST.<capability>.*` goes through the
    /// `hosts` registry.
    pub(crate) fn host_call(
        name: &str,
        arguments: &[Value],
        span: Span,
    ) -> Result<Value, Diagnostic> {
        match name {
            name if name == bn_catalog::text("modules", "capability.num_procs") => {
                require_arity(name, arguments, 0, span)?;
                match std::thread::available_parallelism() {
                    Ok(count) => match i32::try_from(count.get()) {
                        Ok(count) => Ok(Value::Integer(i128::from(count), IntegerType::Int32)),
                        Err(_) => Ok(Value::error_report(
                            1,
                            bn_catalog::text("modules", "capability.num_procs"),
                            "available processor count exceeds INTEGER range".to_string(),
                            bn_catalog::text("frontend", "msg.integer_overflow_cause").to_string(),
                        )),
                    },
                    Err(error) => Ok(Value::error_report(
                        1,
                        bn_catalog::text("modules", "capability.num_procs"),
                        format!("available processor count is unavailable: {error}"),
                        error.to_string(),
                    )),
                }
            }
            _ => Err(runtime_error(
                bn_diag::DiagId::HOST_CAPABILITY_UNAVAILABLE,
                bn_catalog::fill(
                    "modules",
                    "msg.host_function_unavailable",
                    &[("name", &name)],
                ),
                span,
            )),
        }
    }
}

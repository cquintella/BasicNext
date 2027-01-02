// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! The releases that wait while objects are destroyed.
//!
//! An object whose last reference is gone releases its fields, and a field may
//! hold the last reference to another object. The field release of a class
//! (`FunctionKind::ReleaseFields`) puts its releases here and returns, and one
//! loop does them, so a chain of any length takes the stack of one object. The
//! order is that of the specification (0.7.md, "Zero strong → destructor"):
//! the newest object's fields come before what was already waiting, so the
//! whole of a field ends before the next field is released.

#![allow(clippy::wildcard_imports)]
use super::*;

/// What a library stop is reported with (`Executor::library_call`).
type LibraryCall = Option<(usize, Span)>;

/// What one step of the loop releases.
pub(super) enum Work {
    /// The operand of a `Release`.
    Operand(Value),
    /// A value inside a vector or a `STRUCT`.
    Held(Value),
    /// The elements of a vector from `next` on, in index order.
    Elements {
        values: std::sync::Arc<bn_value::Elements>,
        next: usize,
    },
}

struct Waiting {
    work: Work,
    span: Span,
    library_call: LibraryCall,
}

/// A stack: the last entry is released first.
#[derive(Default)]
pub(crate) struct ReleaseQueue {
    waiting: Vec<Waiting>,
    /// A field release is running: a `Release` waits instead of running.
    collecting: bool,
}

impl Executor<'_, '_> {
    /// `Release` of a value: a native handle goes back to the library or
    /// HOST capability that owns it; anything else gives up the strong
    /// references it holds.
    pub(crate) fn release_value(&mut self, target: Value, span: Span) -> Result<(), Diagnostic> {
        if self.releases.collecting {
            self.wait(Work::Operand(target), span);
            return Ok(());
        }
        let library_call = self.library_call;
        // A `DESTRUCTOR` releases too, above what waits for its object.
        let base = self.releases.waiting.len();
        let mut released = self.release_operand(target, span);
        while released.is_ok()
            && self.releases.waiting.len() > base
            && let Some(next) = self.releases.waiting.pop()
        {
            let Waiting {
                work,
                span,
                library_call: deferred_in,
            } = next;
            self.library_call = deferred_in;
            released = match work {
                Work::Operand(value) => self.release_operand(value, span),
                Work::Held(value) => self.release_held(value, span),
                Work::Elements {
                    values,
                    next: index,
                } => self.release_elements(values, index, span),
            };
            if let Err(diagnostic) = &mut released {
                self.leave_field_release(library_call, deferred_in, diagnostic);
            }
        }
        // A diagnostic ends the run: nothing else is released (0.7.md).
        self.releases.waiting.truncate(base);
        self.library_call = library_call;
        released
    }

    /// The field release that deferred a failed release has returned, so the
    /// boundary between program and library it stood on is crossed here, as
    /// `call_named_resolved` crosses it: `outer` is the library call the loop
    /// runs in, `deferred_in` the one the field release ran in.
    fn leave_field_release(
        &mut self,
        outer: LibraryCall,
        deferred_in: LibraryCall,
        diagnostic: &mut Diagnostic,
    ) {
        match (outer, deferred_in) {
            (Some(_), None) => self.stop_in_program = true,
            (None, Some((_, call))) if !std::mem::take(&mut self.stop_in_program) => {
                super::library_calls::relocate(diagnostic, call);
            }
            _ => {}
        }
    }

    pub(super) fn wait(&mut self, work: Work, span: Span) {
        self.releases.waiting.push(Waiting {
            work,
            span,
            library_call: self.library_call,
        });
    }

    /// The element at `next` is released now and the others wait below what
    /// it leaves waiting.
    pub(super) fn release_elements(
        &mut self,
        values: std::sync::Arc<bn_value::Elements>,
        next: usize,
        span: Span,
    ) -> Result<(), Diagnostic> {
        let Some(value) = values.get(next).cloned() else {
            return Ok(());
        };
        self.wait(
            Work::Elements {
                values,
                next: next + 1,
            },
            span,
        );
        self.release_held(value, span)
    }

    /// Runs the field release `function` of the object `target`: what it
    /// releases waits, the first release on top.
    pub(super) fn collect_field_releases(
        &mut self,
        function: &str,
        target: Value,
        span: Span,
    ) -> Result<(), Diagnostic> {
        let first = self.releases.waiting.len();
        self.releases.collecting = true;
        let collected = self.call_named(function, vec![target], span);
        self.releases.collecting = false;
        self.releases.waiting[first..].reverse();
        collected.map(|_| ())
    }
}

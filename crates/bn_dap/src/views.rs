// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! What the client reads while the program is paused: the scopes and
//! variables of each frame, the debug console, and the runtime error the
//! program stopped at (ide-tooling.md).

use super::evaluation::{CUT, cut};
use super::threads::Standing;
use super::{MAX_LIST_RESPONSE_BYTES, SharedSession};
use serde_json::{Value, json};

/// The filter of `setExceptionBreakpoints` that stops at a runtime error.
pub(super) const RUNTIME_ERROR_FILTER: &str = "runtimeError";

/// The `frameId` of the frame the program is paused in.
pub(super) const TOP_FRAME: u64 = 1;

/// `variablesReference` of the `Locals` scope of the top frame.
const LOCALS: u64 = 1;
/// `variablesReference` of the `ARC` scope: every live object of the core.
const ARC: u64 = 2;
/// `variablesReference` of the children (fields and `[arc]`) of local `n`
/// is `CHILDREN + n`.
const CHILDREN: u64 = 1000;
/// A caller frame's references are its frame id times `FRAME_REFERENCES`
/// plus those of the top frame (`LOCALS`, `CHILDREN + n`); the top frame
/// (id 1) keeps the plain ones. The frames of the other threads the client asks
/// the variables of come after those a runtime error keeps, in that order.
const FRAME_REFERENCES: u64 = 1_000_000;
/// The first of those places.
const OTHER_THREADS: u64 = bn_interp::DEBUG_TRAP_FRAMES as u64 + 1;
/// How many there are: a reference of the DAP fits 31 bits.
const OTHER_FRAMES: u64 = i32::MAX as u64 / FRAME_REFERENCES - OTHER_THREADS;

/// The scopes of the requested frame: the top frame always has `Locals` and
/// `ARC`; a caller has them only when its bindings were kept (a stop at a
/// runtime error), and a thread that waits has no `ARC`.
pub(super) fn scopes_response(session: &SharedSession, request: &Value) -> Value {
    let id = request
        .get("arguments")
        .and_then(|arguments| arguments.get("frameId"))
        .and_then(Value::as_u64)
        .unwrap_or(1);
    let mut scopes = Vec::new();
    if let Some((base, arc)) = references(session, id) {
        scopes.push(
            json!({"name": "Locals", "variablesReference": base + LOCALS, "expensive": false}),
        );
        if let Some(arc) = arc {
            scopes.push(json!({"name": "ARC", "variablesReference": arc, "expensive": false}));
        }
    }
    json!({"scopes": scopes})
}

/// What the references of frame `id` start from and that of its live objects,
/// `None` when its bindings were not kept.
fn references(session: &SharedSession, id: u64) -> Option<(u64, Option<u64>)> {
    if id == TOP_FRAME {
        return Some((0, Some(ARC)));
    }
    let mut state = session.0.lock().ok().filter(|state| state.paused)?;
    let kept = |frame: &super::DebugFrame, standing| frame.view.is_some().then_some(standing);
    let standing = state.read_frame(id, kept).flatten()?;
    if state.numbers.thread_of(id).is_none() {
        return Some((id * FRAME_REFERENCES, Some(ARC)));
    }
    let place = state.numbers.scope_of(id, OTHER_FRAMES)?;
    let base = (OTHER_THREADS + place) * FRAME_REFERENCES;
    Some((base, (standing == Standing::Stopped).then_some(base + ARC)))
}

/// The bindings kept for frame `id`, empty when there are none.
fn frame_view(session: &SharedSession, id: u64) -> bn_interp::DebugView {
    let (lock, _) = &**session;
    lock.lock()
        .ok()
        .and_then(|state| state.read_frame(id, |frame, _| frame.view.clone()))
        .flatten()
        .map(|kept| kept.shown())
        .unwrap_or_default()
}

/// The frame the references of `place` are about.
fn referred(session: &SharedSession, place: u64) -> Option<u64> {
    let Some(other) = place.checked_sub(OTHER_THREADS) else {
        return Some(place.max(TOP_FRAME));
    };
    let state = session.0.lock().ok()?;
    state.numbers.frame_of(other)
}

/// The `exceptionInfo` body of the runtime error the program is stopped at.
pub(super) fn exception_info(session: &SharedSession) -> Option<Value> {
    let state = session.0.lock().ok()?;
    let (code, message) = state.exception.as_ref().filter(|_| state.paused)?;
    Some(json!({
        "exceptionId": code,
        "description": message,
        "breakMode": "unhandled",
        "details": {"message": message, "typeName": code}
    }))
}

/// Values for a list that one message holds.
#[derive(Default)]
pub(super) struct MessageList {
    values: Vec<Value>,
    bytes: usize,
}

impl MessageList {
    /// Adds `value`, or tells that the message has no room for it; the first
    /// one always fits.
    pub(super) fn push(&mut self, value: Value) -> bool {
        let bytes = self.bytes + serialized_bytes(&value);
        let fits = self.values.is_empty() || bytes <= MAX_LIST_RESPONSE_BYTES;
        if fits {
            self.bytes = bytes;
            self.values.push(value);
        }
        fits
    }

    pub(super) fn into_values(self) -> Vec<Value> {
        self.values
    }
}

/// The bytes `value` and the comma after it take in a message.
fn serialized_bytes(value: &Value) -> usize {
    serde_json::to_vec(value).map_or(0, |text| text.len()) + 1
}

fn variable_json(variable: &bn_interp::DebugVariable, reference: u64) -> Value {
    json!({"name": variable.name, "value": cut(variable.value.clone()), "variablesReference": reference})
}

/// `variables` within one message: past the bound a variable keeps its name
/// and loses its value, and the rest is left out once a name does not fit.
fn within_a_message(variables: Vec<Value>) -> Vec<Value> {
    let mut left = MAX_LIST_RESPONSE_BYTES;
    let mut shown = Vec::with_capacity(variables.len());
    for mut variable in variables {
        if serialized_bytes(&variable) > left {
            variable["value"] = json!(CUT);
        }
        let Some(rest) = left.checked_sub(serialized_bytes(&variable)) else {
            break;
        };
        left = rest;
        shown.push(variable);
    }
    shown
}

pub(super) fn variables_response(session: &SharedSession, request: &Value) -> Value {
    let reference = request
        .get("arguments")
        .and_then(|arguments| arguments.get("variablesReference"))
        .and_then(Value::as_u64)
        .unwrap_or(LOCALS);
    let place = reference / FRAME_REFERENCES;
    let base = place * FRAME_REFERENCES;
    let view = referred(session, place)
        .map(|frame| frame_view(session, frame))
        .unwrap_or_default();
    let variables = match reference % FRAME_REFERENCES {
        LOCALS => view
            .variables
            .iter()
            .zip(0_u64..)
            .map(|(variable, index)| {
                let children = if variable.children.is_empty() {
                    0
                } else {
                    base + CHILDREN + index
                };
                variable_json(variable, children)
            })
            .collect::<Vec<_>>(),
        ARC => view
            .arc
            .iter()
            .map(|object| variable_json(object, 0))
            .collect(),
        reference => usize::try_from(reference.saturating_sub(CHILDREN))
            .ok()
            .and_then(|index| view.variables.get(index))
            .map(|variable| {
                variable
                    .children
                    .iter()
                    .map(|child| variable_json(child, 0))
                    .collect()
            })
            .unwrap_or_default(),
    };
    json!({"variables": within_a_message(variables)})
}

/// The innermost frame of the thread the frame of `request` is of.
fn innermost_view(session: &SharedSession, request: &Value) -> bn_interp::DebugView {
    let asked = request["arguments"]["frameId"].as_u64();
    let innermost = asked.and_then(|frame| {
        let state = session.0.lock().ok()?;
        let (_, calls_out) = state.numbers.thread_of(frame)?;
        frame.checked_sub(u64::try_from(calls_out).ok()?)
    });
    frame_view(session, innermost.unwrap_or(TOP_FRAME))
}

/// The debug console without the interpreter: the value of a kept variable,
/// `:arc` (every live object) or `:arc name` (the ARC record of the object a
/// variable holds), in the innermost frame.
pub(super) fn evaluate_response(session: &SharedSession, request: &Value) -> Value {
    let expression = request["arguments"]["expression"].as_str();
    let expression = expression.unwrap_or_default().trim();
    let view = innermost_view(session, request);
    let find = |name: &str| view.variables.iter().find(|variable| variable.name == name);
    let value = if expression == ":arc" {
        let objects = view
            .arc
            .iter()
            .map(|object| format!("{} {}", object.name, object.value))
            .collect::<Vec<_>>();
        if objects.is_empty() {
            bn_catalog::text("protocol", "debug.no_live_object").to_owned()
        } else {
            objects.join("\n")
        }
    } else if let Some(name) = expression.strip_prefix(":arc ") {
        let name = name.trim();
        match find(name) {
            Some(variable) => variable
                .children
                .iter()
                .find(|child| child.name == "[arc]")
                .map_or_else(
                    || {
                        bn_catalog::fill(
                            "protocol",
                            "debug.arc_without_object",
                            &[("name", &name), ("value", &variable.value)],
                        )
                    },
                    |arc| format!("{name}: {}, {}", variable.value, arc.value),
                ),
            None => bn_catalog::fill("protocol", "debug.no_such_variable", &[("name", &name)]),
        }
    } else {
        find(expression).map_or_else(
            || {
                bn_catalog::fill(
                    "protocol",
                    "debug.no_such_variable",
                    &[("name", &expression)],
                )
            },
            |variable| variable.value.clone(),
        )
    };
    json!({"result": cut(value), "variablesReference": 0})
}

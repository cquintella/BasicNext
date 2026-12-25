// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! What the client reads while the program is paused: the scopes and
//! variables of each frame, the debug console, and the runtime error the
//! program stopped at (ide-tooling.md).

use super::evaluation::{CUT, cut};
use super::{DebugFrame, MAX_LIST_RESPONSE_BYTES, SessionState, SharedSession};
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
/// (id 1) keeps the plain ones.
const FRAME_REFERENCES: u64 = 1_000_000;

/// The frame of `id` (1 is the top frame, then each caller outward).
fn frame_at(state: &SessionState, id: u64) -> Option<&DebugFrame> {
    let index = usize::try_from(id.checked_sub(1)?).ok()?;
    state
        .frame
        .iter()
        .chain(state.callers.iter().rev())
        .nth(index)
}

/// The scopes of the requested frame: the top frame always has `Locals` and
/// `ARC`; a caller has them only when its bindings were kept (a stop at a
/// runtime error).
pub(super) fn scopes_response(session: &SharedSession, request: &Value) -> Value {
    let id = request
        .get("arguments")
        .and_then(|arguments| arguments.get("frameId"))
        .and_then(Value::as_u64)
        .unwrap_or(1);
    let kept = id == 1
        || session.0.lock().is_ok_and(|state| {
            state.paused && frame_at(&state, id).is_some_and(|frame| frame.view.is_some())
        });
    if !kept {
        return json!({"scopes": []});
    }
    let base = if id == 1 { 0 } else { id * FRAME_REFERENCES };
    json!({"scopes": [
        {"name": "Locals", "variablesReference": base + LOCALS, "expensive": false},
        {"name": "ARC", "variablesReference": ARC, "expensive": false}
    ]})
}

/// The bindings kept for frame `id`, empty when there are none.
fn frame_view(session: &SharedSession, id: u64) -> bn_interp::DebugView {
    let (lock, _) = &**session;
    lock.lock()
        .ok()
        .and_then(|state| frame_at(&state, id).and_then(|frame| frame.view.clone()))
        .unwrap_or_default()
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
    let frame = (reference / FRAME_REFERENCES).max(1);
    let base = if frame == 1 {
        0
    } else {
        frame * FRAME_REFERENCES
    };
    let view = frame_view(session, frame);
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

/// The debug console without the interpreter: the value of a kept variable, `:arc` (every live object) or
/// `:arc name` (the ARC record of the object a variable holds).
pub(super) fn evaluate_response(session: &SharedSession, request: &Value) -> Value {
    let expression = request
        .get("arguments")
        .and_then(|arguments| arguments.get("expression"))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim();
    let view = frame_view(session, 1);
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

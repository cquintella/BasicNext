// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Answers `evaluate` (ide-tooling.md, "Expressions in the debugger"). The
//! thread that reads the requests leaves the expression in the session, and
//! the paused program's thread, the only one that holds the frame, answers it.

use super::{SessionState, SharedSession, views};
use bn_frontend::prepare::Prepared;
use bn_frontend::watch::{module_constant_named, operation_type, read};
use bn_interp::DebugPause;
use bn_limits::debug::ANSWER_BYTES;
use serde_json::{Value, json};

/// The prefix of the console's commands about the live objects.
const ARC_COMMAND: &str = ":arc";
/// What replaces the rest of an answer past [`ANSWER_BYTES`].
pub(super) const CUT: &str = "…";

/// The text of an answer, or why the expression has none.
type Answer = Result<String, String>;

/// The one expression a session has at a time.
#[derive(Debug, Default)]
pub(super) enum Evaluation {
    #[default]
    None,
    Asked(String),
    Answered(Answer),
}

fn refusal(key: &str) -> String {
    bn_catalog::text("protocol", key).to_owned()
}

/// The body of the `evaluate` response, or the message of its refusal.
pub(super) fn evaluate(session: &SharedSession, request: &Value) -> Result<Value, String> {
    let argument = |name: &str| request.get("arguments").and_then(|all| all.get(name));
    let expression = argument("expression")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim();
    let (lock, condvar) = &**session;
    let gone = || refusal("debug.not_paused");
    let mut state = lock.lock().map_err(|_| gone())?;
    if !state.paused || state.frame.is_none() {
        return Err(gone());
    }
    let after_error = state.exception.is_some();
    if expression.starts_with(ARC_COMMAND) || (after_error && is_name(expression)) {
        drop(state);
        return Ok(views::evaluate_response(session, request));
    }
    if after_error {
        return Err(refusal("debug.after_error"));
    }
    if argument("frameId")
        .and_then(Value::as_u64)
        .is_some_and(|id| id != views::TOP_FRAME)
    {
        return Err(refusal("debug.other_frame"));
    }
    state.evaluation = Evaluation::Asked(expression.to_owned());
    condvar.notify_all();
    loop {
        state = condvar.wait(state).map_err(|_| gone())?;
        match std::mem::take(&mut state.evaluation) {
            Evaluation::Answered(answer) => {
                return answer.map(|text| json!({"result": text, "variablesReference": 0}));
            }
            _ if !state.paused => return Err(gone()),
            asked => state.evaluation = asked,
        }
    }
}

fn is_name(expression: &str) -> bool {
    !expression.is_empty()
        && expression
            .chars()
            .all(|character| character.is_alphanumeric() || character == '_')
}

/// Answers the expression the client asked, if there is one, from the paused
/// program's thread. Returns whether it answered.
pub(super) fn answer_asked(
    state: &mut SessionState,
    prepared: &Prepared,
    pause: &dyn DebugPause,
) -> bool {
    let expression = match std::mem::take(&mut state.evaluation) {
        Evaluation::Asked(expression) => expression,
        other => {
            state.evaluation = other;
            return false;
        }
    };
    let source = state.frame.as_ref().map(|frame| frame.source);
    state.evaluation = Evaluation::Answered(answer(&expression, source, prepared, pause));
    true
}

fn answer(
    expression: &str,
    source: Option<bn_source::SourceId>,
    prepared: &Prepared,
    pause: &dyn DebugPause,
) -> Answer {
    let paused = prepared
        .graph
        .modules
        .iter()
        .zip(&prepared.models)
        .find(|(module, _)| Some(module.source.source_id) == source);
    let constants = |name: &str| {
        paused.and_then(|(module, model)| module_constant_named(model, module.id, name))
    };
    let watch = read(expression, &constants)?;
    Ok(cut(match pause.evaluate(&watch, operation_type) {
        Ok(variable) => variable.value,
        Err(error) => format!("{}: {}", error.code, super::headline(&error, prepared)),
    }))
}

/// `text` within [`ANSWER_BYTES`], cut between characters.
pub(super) fn cut(mut text: String) -> String {
    if text.len() > ANSWER_BYTES {
        text.truncate(text.floor_char_boundary(ANSWER_BYTES - CUT.len()));
        text.push_str(CUT);
    }
    text
}

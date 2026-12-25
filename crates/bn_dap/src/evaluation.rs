// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Answers `evaluate` (ide-tooling.md, "Expressions in the debugger"). The
//! thread that reads the requests leaves the expression in the session, and
//! the paused program's thread, the only one that holds the frame, answers it.

use super::{SessionState, SharedSession, views};
use bn_frontend::prepare::Prepared;
use bn_frontend::watch::{Watch, module_constant_named, operation_type, read};
use bn_interp::DebugPause;
use bn_limits::debug::ANSWER_BYTES;
use serde_json::{Value, json};

/// The prefix of the console's commands about the live objects.
const ARC_COMMAND: &str = ":arc";
/// What replaces the rest of a text that is cut.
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
    let answer = state.frame.as_ref().map_or_else(
        || Err(refusal("debug.not_paused")),
        |frame| answer(&expression, frame.source, prepared, pause),
    );
    state.evaluation = Evaluation::Answered(answer);
    true
}

fn answer(
    expression: &str,
    source: bn_source::SourceId,
    prepared: &Prepared,
    pause: &dyn DebugPause,
) -> Answer {
    let watch = resolve(expression, source, prepared)?;
    Ok(cut(match pause.evaluate(&watch, operation_type) {
        Ok(answer) => answer.shown,
        Err(error) => failure(&error, prepared),
    }))
}

/// The code and the message of an expression that fails.
pub(super) fn failure(error: &bn_diag::Diagnostic, prepared: &Prepared) -> String {
    format!("{}: {}", error.code, super::headline(error, prepared))
}

/// Reads `expression` with the `CONST`s of the module of `source`.
pub(super) fn resolve(
    expression: &str,
    source: bn_source::SourceId,
    prepared: &Prepared,
) -> Result<Watch, String> {
    let module = prepared
        .graph
        .modules
        .iter()
        .zip(&prepared.models)
        .find(|(module, _)| module.source.source_id == source);
    read(expression, &|name| {
        module.and_then(|(module, model)| module_constant_named(model, module.id, name))
    })
}

/// `text` within [`ANSWER_BYTES`], cut between characters.
pub(super) fn cut(text: String) -> String {
    cut_at(text, ANSWER_BYTES)
}

/// `text` within `limit` bytes, cut between characters.
pub(super) fn cut_at(mut text: String, limit: usize) -> String {
    if text.len() > limit {
        text.truncate(text.floor_char_boundary(limit - CUT.len()));
        text.push_str(CUT);
    }
    text
}

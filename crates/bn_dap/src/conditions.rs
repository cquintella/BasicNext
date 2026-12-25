// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! What a breakpoint asks besides its line: a condition, a count of hits and
//! a message to log (ide-tooling.md, "Breakpoints with a condition").

use super::evaluation::{cut, failure, resolve};
use bn_frontend::prepare::Prepared;
use bn_frontend::watch::{Watch, operation_type, read};
use bn_interp::{DebugAnswer, DebugPause};
use bn_limits::debug::ANSWER_BYTES;
use serde_json::Value;

/// The text of each argument, as the client sent it.
type Request = [Option<String>; 3];

/// One breakpoint of a line.
#[derive(Debug, Default)]
pub(super) struct Breakpoint {
    request: Request,
    condition: Option<Expression>,
    hits: Option<HitRule>,
    log: Option<Vec<LogPart>>,
    /// How many times the program came here with the condition true.
    reached: u64,
}

/// What the program does at a breakpoint it came to.
#[derive(Debug, Eq, PartialEq)]
pub(super) enum Arrival {
    Pass,
    /// It stops, and `Some` says why a condition that failed stopped it.
    Stop(Option<String>),
    Log(String),
}

/// An expression checked when the breakpoint was set and read once more, with
/// the `CONST`s of its module, when the program first needs it.
#[derive(Debug)]
struct Expression {
    source: String,
    watch: Option<Watch>,
}

/// Which hits count.
#[derive(Debug)]
enum HitRule {
    At(u64),
    From(u64),
    Every(u64),
}

#[derive(Debug)]
enum LogPart {
    Text(String),
    Expression(Expression),
}

impl Expression {
    fn new(source: &str) -> Result<Self, String> {
        read(source, &|_| None)?;
        Ok(Self {
            source: source.trim().to_owned(),
            watch: None,
        })
    }

    fn evaluate(
        &mut self,
        span: bn_source::Span,
        prepared: &Prepared,
        pause: &dyn DebugPause,
    ) -> Result<DebugAnswer, String> {
        let watch = match &mut self.watch {
            Some(watch) => watch,
            empty => empty.insert(resolve(&self.source, span.start().source_id, prepared)?),
        };
        pause
            .evaluate(watch, operation_type)
            .map_err(|error| failure(&error, prepared))
    }
}

impl HitRule {
    fn new(text: &str) -> Result<Self, String> {
        let text = text.trim();
        let (rule, count): (fn(u64) -> Self, &str) = if let Some(count) = text.strip_prefix(">=") {
            (Self::From, count)
        } else if let Some(count) = text.strip_prefix('%') {
            (Self::Every, count)
        } else {
            (Self::At, text)
        };
        count
            .trim()
            .parse()
            .ok()
            .filter(|count| *count > 0)
            .map(rule)
            .ok_or_else(|| bn_catalog::text("protocol", "debug.hit_condition").to_owned())
    }

    const fn holds(&self, reached: u64) -> bool {
        match self {
            Self::At(count) => reached == *count,
            Self::From(count) => reached >= *count,
            Self::Every(count) => reached.is_multiple_of(*count),
        }
    }
}

/// The parts of a log message: text, and an expression between braces. A brace
/// inside a `STRING` literal of the expression does not close it.
fn log_parts(message: &str) -> Result<Vec<LogPart>, String> {
    let mut parts = Vec::new();
    let mut rest = message;
    while let Some((text, after)) = rest.split_once('{') {
        let (mut quoted, mut escaped) = (false, false);
        let end = after.find(|character| {
            let closes = character == '}' && !quoted;
            if character == '"' && !escaped {
                quoted = !quoted;
            }
            escaped = character == '\\' && !escaped;
            closes
        });
        let (expression, after) = end
            .and_then(|end| after.split_at_checked(end))
            .ok_or_else(|| bn_catalog::text("protocol", "debug.log_unclosed").to_owned())?;
        parts.push(LogPart::Text(text.to_owned()));
        parts.push(LogPart::Expression(Expression::new(expression)?));
        rest = after.strip_prefix('}').unwrap_or(after);
    }
    parts.push(LogPart::Text(rest.to_owned()));
    Ok(parts)
}

impl Breakpoint {
    /// The breakpoint `point` of a `setBreakpoints` request asks for, or why
    /// it is refused.
    pub(super) fn new(point: &Value) -> Result<Self, String> {
        let request = ["condition", "hitCondition", "logMessage"].map(|name| {
            point
                .get(name)
                .and_then(Value::as_str)
                .filter(|text| !text.trim().is_empty())
                .map(str::to_owned)
        });
        let [condition, hits, log] = &request;
        Ok(Self {
            condition: condition.as_deref().map(Expression::new).transpose()?,
            hits: hits.as_deref().map(HitRule::new).transpose()?,
            log: log.as_deref().map(log_parts).transpose()?,
            reached: 0,
            request,
        })
    }

    /// The bytes it takes: its texts, and the parts of its message.
    pub(super) fn bytes(&self) -> usize {
        let texts: usize = self.request.iter().flatten().map(String::len).sum();
        let parts = self.log.as_ref().map_or(0, Vec::len);
        // Each text is kept as it was sent and as it was read.
        size_of::<Self>() + 2 * texts + parts * size_of::<LogPart>()
    }

    /// Keeps the count of `before`, the breakpoint this one replaces, when it
    /// asks for the same: a client sends every breakpoint of a file again
    /// when one of them changes.
    pub(super) fn keep_count(&mut self, before: &Self) {
        if self.request == before.request {
            self.reached = before.reached;
        }
    }

    /// The program came to the statement at `span`.
    pub(super) fn arrive(
        &mut self,
        span: bn_source::Span,
        prepared: &Prepared,
        pause: &dyn DebugPause,
    ) -> Arrival {
        if let Some(condition) = &mut self.condition {
            let failed = |reason: &str| {
                let source = cut(condition_source(&self.request));
                Arrival::Stop(Some(cut(bn_catalog::fill(
                    "protocol",
                    "debug.condition_failed",
                    &[("condition", &source), ("reason", &reason)],
                ))))
            };
            match condition.evaluate(span, prepared, pause) {
                Ok(DebugAnswer {
                    truth: Some(false), ..
                }) => return Arrival::Pass,
                Ok(DebugAnswer {
                    truth: Some(true), ..
                }) => {}
                Ok(answer) => {
                    return failed(&bn_catalog::fill(
                        "protocol",
                        "debug.condition_not_boolean",
                        &[("value", &answer.shown)],
                    ));
                }
                Err(reason) => return failed(&reason),
            }
        }
        self.reached = self.reached.saturating_add(1);
        if self
            .hits
            .as_ref()
            .is_some_and(|hits| !hits.holds(self.reached))
        {
            return Arrival::Pass;
        }
        self.log.as_mut().map_or(Arrival::Stop(None), |parts| {
            Arrival::Log(logged(parts, span, prepared, pause))
        })
    }
}

fn condition_source(request: &Request) -> String {
    request[0].clone().unwrap_or_default()
}

/// One line of the log: an expression that fails leaves its message in its
/// place, and the program goes on.
fn logged(
    parts: &mut [LogPart],
    span: bn_source::Span,
    prepared: &Prepared,
    pause: &dyn DebugPause,
) -> String {
    let mut line = String::new();
    for part in parts {
        if line.len() > ANSWER_BYTES {
            break;
        }
        match part {
            LogPart::Text(text) => line.push_str(text),
            LogPart::Expression(expression) => {
                line.push_str(&match expression.evaluate(span, prepared, pause) {
                    Ok(answer) => answer.printed,
                    Err(reason) => reason,
                });
            }
        }
    }
    let mut line = cut(line);
    line.push('\n');
    line
}

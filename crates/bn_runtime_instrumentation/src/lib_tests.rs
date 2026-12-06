// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! The events, the emitter's context, the tracer's NDJSON and the profiler's
//! statistics, checked on their output.

use std::collections::HashMap;
use std::io::{self, Write};
use std::sync::{Arc, Mutex, PoisonError};

use bn_source::{Position, Revision, SourceId, Span};
use serde_json::{Value as JsonValue, json};

use crate::{
    Event, EventConsumer, EventContext, EventEmitter, FunctionStats, ProfilerConsumer,
    TracerConsumer, render_json, render_table,
};

fn at(line: usize, end_line: usize) -> Span {
    let position = |line: usize, column: usize, offset: usize| Position {
        source_id: SourceId(3),
        revision: Revision(1),
        offset,
        line,
        column,
    };
    Span {
        start: position(line, 2, 10),
        end: position(end_line, 5, 40),
    }
}

fn entry(function: &str, depth: usize, line: usize) -> Event {
    Event::FunctionEntry {
        function: function.to_owned(),
        depth,
        span: at(line, line + 2),
        args: vec![("n".to_owned(), "3 AS INT32".to_owned())],
    }
}

fn exit(function: &str, depth: usize, line: usize) -> Event {
    Event::FunctionReturn {
        function: function.to_owned(),
        depth,
        span: at(line - 2, line),
        return_value: Some("6 AS INT32".to_owned()),
    }
}

/// One event as a consumer saw it: its type, then the context's function,
/// depth and line.
type Seen = (String, Option<String>, usize, Option<usize>);

/// What a consumer saw: each event's type and the context at that moment.
#[derive(Debug, Default)]
struct Recorder {
    seen: Arc<Mutex<Vec<Seen>>>,
}

impl EventConsumer for Recorder {
    fn on_event(&mut self, event: &Event, ctx: &EventContext) {
        let kind = event.to_json()["type"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        self.seen
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push((kind, ctx.current_function.clone(), ctx.depth, ctx.last_line));
    }
}

/// A `Write` whose bytes the test reads afterwards.
#[derive(Clone, Default)]
struct Shared(Arc<Mutex<Vec<u8>>>);

impl Write for Shared {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[test]
fn each_event_reports_its_span_depth_and_json() {
    let span = at(4, 6);
    let expected_span = json!({
        "source_id": 3,
        "start": {"line": 4, "column": 2, "offset": 10},
        "end": {"line": 6, "column": 5, "offset": 40},
    });
    let events = [
        (
            entry("Fact", 1, 4),
            json!({"type": "FunctionEntry", "function": "Fact", "depth": 1,
            "span": {"source_id": 3, "start": {"line": 4, "column": 2, "offset": 10},
                     "end": {"line": 6, "column": 5, "offset": 40}},
            "args": [{"name": "n", "value": "3 AS INT32"}]}),
        ),
        (
            exit("Fact", 1, 6),
            json!({"type": "FunctionReturn", "function": "Fact", "depth": 1,
            "span": expected_span, "return_value": "6 AS INT32"}),
        ),
        (
            Event::Statement {
                stmt_kind: "Print".to_owned(),
                depth: 2,
                span,
            },
            json!({"type": "Statement", "stmt_kind": "Print", "depth": 2, "span": expected_span}),
        ),
        (
            Event::LineChange {
                new_line: 4,
                depth: 2,
                span,
            },
            json!({"type": "LineChange", "new_line": 4, "depth": 2, "span": expected_span}),
        ),
        (
            Event::VariableWrite {
                name: "x".to_owned(),
                new_value: "1".to_owned(),
                depth: 2,
                span,
            },
            json!({"type": "VariableWrite", "name": "x", "new_value": "1", "depth": 2, "span": expected_span}),
        ),
        (
            Event::VariableRead {
                name: "x".to_owned(),
                value: "1".to_owned(),
                depth: 2,
                span,
            },
            json!({"type": "VariableRead", "name": "x", "value": "1", "depth": 2, "span": expected_span}),
        ),
        (
            Event::ErrorThrown {
                code: "INDEX".to_owned(),
                message: "out of range".to_owned(),
                depth: 2,
                span,
            },
            json!({"type": "ErrorThrown", "code": "INDEX", "message": "out of range", "depth": 2, "span": expected_span}),
        ),
    ];
    for (event, expected) in &events {
        assert_eq!(&event.to_json(), expected);
        assert_eq!(
            event.span(),
            if matches!(event, Event::FunctionReturn { .. }) {
                at(4, 6)
            } else {
                span
            }
        );
        assert_eq!(
            event.depth(),
            expected["depth"]
                .as_u64()
                .and_then(|depth| usize::try_from(depth).ok())
                .unwrap_or_default()
        );
    }
}

#[test]
fn an_emitter_without_consumers_keeps_no_context() {
    let mut emitter = EventEmitter::default();
    assert!(emitter.is_empty() && !emitter.has_consumers());
    assert_eq!(emitter.len(), 0);
    emitter.emit(&entry("Fact", 1, 4));
    assert_eq!(emitter.context().current_function, None);
    assert_eq!(emitter.context().last_line, None);
    assert!(format!("{emitter:?}").contains("consumer_count: 0"));
}

#[test]
fn the_emitter_updates_its_context_before_each_consumer_sees_the_event() {
    let recorder = Recorder::default();
    let seen = Arc::clone(&recorder.seen);
    let mut emitter = EventEmitter::new();
    emitter.add_consumer(Box::new(recorder));
    assert_eq!(emitter.len(), 1);
    emitter.emit(&entry("Fact", 1, 4));
    emitter.check_line_change(at(5, 5), 1);
    emitter.check_line_change(at(5, 5), 1); // same line: no event
    emitter.emit(&Event::VariableWrite {
        name: "x".to_owned(),
        new_value: "1".to_owned(),
        depth: 1,
        span: at(7, 7),
    });
    emitter.emit(&exit("Fact", 1, 9));
    let fact = Some("Fact".to_owned());
    assert_eq!(
        *seen.lock().unwrap_or_else(PoisonError::into_inner),
        vec![
            ("FunctionEntry".to_owned(), fact.clone(), 1, Some(4)),
            ("LineChange".to_owned(), fact.clone(), 1, Some(5)),
            ("VariableWrite".to_owned(), fact.clone(), 1, Some(7)),
            ("FunctionReturn".to_owned(), fact, 0, Some(9)),
        ]
    );
}

#[test]
fn the_tracer_writes_a_header_then_one_json_line_per_event() {
    let sink = Shared::default();
    let mut tracer = TracerConsumer::to_writer(Box::new(sink.clone()), "main.bn").expect("header");
    assert!(format!("{tracer:?}").starts_with("TracerConsumer"));
    let event = entry("Fact", 1, 4);
    tracer.on_event(&event, &EventContext::default());
    let bytes = sink
        .0
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone();
    let text = String::from_utf8(bytes).expect("utf-8");
    let lines: Vec<JsonValue> = text
        .lines()
        .map(|line| serde_json::from_str(line).expect("one JSON value per line"))
        .collect();
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0]["type"], "Metadata");
    assert_eq!(lines[0]["program"], "main.bn");
    assert_eq!(lines[0]["version"], env!("CARGO_PKG_VERSION"));
    assert!(lines[0]["timestamp_secs"].as_u64().is_some());
    assert_eq!(lines[1], event.to_json());
}

#[test]
fn the_tracer_to_a_file_writes_the_same_lines() {
    let path = std::env::temp_dir().join(format!("bn_trace_{}.ndjson", std::process::id()));
    let mut tracer = TracerConsumer::to_file(&path, "main.bn").expect("create the trace");
    tracer.on_event(&exit("Fact", 1, 6), &EventContext::default());
    drop(tracer);
    let text = std::fs::read_to_string(&path).expect("read the trace");
    std::fs::remove_file(&path).expect("clean up");
    assert_eq!(text.lines().count(), 2);
    assert!(
        text.lines()
            .nth(1)
            .is_some_and(|line| line.contains("\"FunctionReturn\""))
    );
    assert!(TracerConsumer::to_file(std::env::temp_dir().join("no/such/dir/t"), "m").is_err());
}

#[test]
fn the_profiler_counts_calls_and_splits_self_from_cumulative_time() {
    let mut profiler = ProfilerConsumer::new();
    let ctx = EventContext::default();
    profiler.on_event(&entry("Outer", 1, 1), &ctx);
    profiler.on_event(&entry("Inner", 2, 3), &ctx);
    std::thread::sleep(std::time::Duration::from_millis(5));
    profiler.on_event(&exit("Inner", 2, 5), &ctx);
    profiler.on_event(
        &Event::LineChange {
            new_line: 6,
            depth: 1,
            span: at(6, 6),
        },
        &ctx,
    );
    profiler.on_event(&exit("Outer", 1, 8), &ctx);
    // A return with no entry on the stack still counts a call.
    profiler.on_event(&exit("Orphan", 1, 9), &ctx);
    let stats = profiler.shared_stats();
    let stats = stats.lock().unwrap_or_else(PoisonError::into_inner);
    assert_eq!(stats["Outer"].calls, 1);
    assert_eq!(stats["Inner"].calls, 1);
    assert_eq!(
        stats["Orphan"],
        FunctionStats {
            calls: 1,
            self_time_nanos: 0,
            cumulative_time_nanos: 0
        }
    );
    assert!(stats["Inner"].cumulative_time_nanos >= 5_000_000);
    assert!(stats["Outer"].cumulative_time_nanos >= stats["Inner"].cumulative_time_nanos);
    assert!(stats["Outer"].self_time_nanos < stats["Outer"].cumulative_time_nanos);
    drop(stats);
    assert!(profiler.summary_table().contains("Inner"));
    assert_eq!(
        profiler.summary_json()["functions"]
            .as_array()
            .map(Vec::len),
        Some(3)
    );
}

#[test]
fn the_profile_renders_rows_by_self_time_descending() {
    let stats = HashMap::from([
        (
            "Slow".to_owned(),
            FunctionStats {
                calls: 2,
                self_time_nanos: 3_000_000,
                cumulative_time_nanos: 4_500_000,
            },
        ),
        (
            "Fast".to_owned(),
            FunctionStats {
                calls: 7,
                self_time_nanos: 1_000_000,
                cumulative_time_nanos: 1_000_000,
            },
        ),
    ]);
    let table = render_table(&stats);
    let lines: Vec<&str> = table.lines().collect();
    assert_eq!(
        lines[0],
        format!(
            "{:<24} {:>8} {:>14} {:>14}",
            "Function", "Calls", "Self (ms)", "Total (ms)"
        )
    );
    assert_eq!(lines[1], "-".repeat(64));
    assert_eq!(
        lines[2],
        format!("{:<24} {:>8} {:>14} {:>14}", "Slow", 2, "3.000", "4.500")
    );
    assert_eq!(
        lines[3],
        format!("{:<24} {:>8} {:>14} {:>14}", "Fast", 7, "1.000", "1.000")
    );
    let rendered = render_json(&stats);
    assert_eq!(rendered["version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(
        rendered["functions"][0],
        json!({
            "function": "Slow", "calls": 2, "self_time_nanos": 3_000_000,
            "cumulative_time_nanos": 4_500_000, "self_time_ms": 3.0, "cumulative_time_ms": 4.5,
        })
    );
    assert_eq!(rendered["functions"][1]["function"], "Fast");
}

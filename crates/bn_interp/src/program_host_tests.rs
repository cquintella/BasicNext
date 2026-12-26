// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! The interpreter's entry points and host seams over a compiled program:
//! a named function, the debug hook and control, and injected providers.

use super::*;

/// Runs `body` on a program thread, so deep recursion has the room it has in
/// `bni`.
fn on_program_thread<T: Send + 'static>(body: impl FnOnce() -> T + Send + 'static) -> T {
    crate::spawn_program_thread("program-test", body)
        .expect("program thread")
        .join()
        .expect("program thread finished")
}

/// One debugger pause: the function, its depth and its (name, value) bindings.
type Pause = (String, usize, Vec<(String, String)>);

const WORKER: &str = "FUNCTION Square(n AS INTEGER) AS INTEGER\n    RETURN n * n\nEND FUNCTION\n\nFUNCTION Start() AS INTEGER\n    LET x AS INTEGER = 3\n    LET y AS INTEGER = Square(x)\n    PRINT y\n    RETURN 0\nEND FUNCTION\n";

#[test]
fn a_named_function_runs_alone_and_returns_its_value() {
    let value = on_program_thread(|| {
        let validated = compile(WORKER);
        let host = HostEnv::sandbox(Vec::new());
        let mut output = Vec::new();
        crate::execute_named_with_host(
            validated.as_module(),
            "Square",
            vec![Value::Integer(12, bn_types::IntegerType::Int32)],
            &mut "".as_bytes(),
            &mut output,
            &host,
        )
    });
    assert!(matches!(value, Ok(Value::Integer(144, _))), "{value:?}");
    let missing = on_program_thread(|| {
        let validated = compile(WORKER);
        crate::execute_named_with_host(
            validated.as_module(),
            "Absent",
            Vec::new(),
            &mut "".as_bytes(),
            &mut Vec::new(),
            &HostEnv::sandbox(Vec::new()),
        )
    });
    assert!(missing.is_err());
}

#[test]
fn an_unvalidated_module_is_validated_before_it_runs() {
    let (status, text) = on_program_thread(|| {
        let validated = compile(WORKER);
        let mut output = Vec::new();
        let status = crate::execute_with_host(
            validated.as_module(),
            &mut "".as_bytes(),
            &mut output,
            &HostEnv::sandbox(Vec::new()),
        );
        (
            status.map_err(|error| error.code.to_string()),
            String::from_utf8(output).unwrap(),
        )
    });
    assert_eq!(status, Ok(0));
    assert_eq!(text, "9\n");
}

#[test]
fn the_debug_hook_reports_each_instruction_with_its_function() {
    let (status, functions) = on_program_thread(|| {
        let validated = compile(WORKER);
        let mut functions: Vec<String> = Vec::new();
        let mut hook =
            |function: &str, _span: bn_source::Span| functions.push(function.to_string());
        let status = crate::execute_with_host_debug(
            validated.as_module(),
            &mut "".as_bytes(),
            &mut Vec::new(),
            &HostEnv::sandbox(Vec::new()),
            &mut hook,
        )
        .map_err(|error| error.code.to_string());
        (status, functions)
    });
    assert_eq!(status, Ok(0));
    assert!(
        functions.iter().any(|name| name == "Start"),
        "{functions:?}"
    );
    assert!(
        functions.iter().any(|name| name == "Square"),
        "{functions:?}"
    );
}

#[test]
fn the_debug_control_sees_each_binding_typed_and_can_end_the_program() {
    let (status, seen, printed) = on_program_thread(|| {
        let validated = compile(WORKER);
        let mut seen: Vec<Pause> = Vec::new();
        let mut output = Vec::new();
        let mut control =
            |function: &str, depth: usize, _span: bn_source::Span, view: &crate::DebugView| {
                seen.push((
                    function.to_string(),
                    depth,
                    view.variables
                        .iter()
                        .map(|variable| (variable.name.clone(), variable.value.clone()))
                        .collect(),
                ));
                crate::DebugDecision::Continue
            };
        let status = crate::execute_validated_with_host_debug_control(
            &validated,
            &mut "".as_bytes(),
            &mut output,
            &HostEnv::sandbox(Vec::new()),
            &mut control,
        )
        .map_err(|error| error.code.to_string());
        (status, seen, String::from_utf8(output).unwrap())
    });
    assert_eq!(status, Ok(0));
    assert_eq!(printed, "9\n");
    let in_square = seen
        .iter()
        .find(|(function, _, variables)| {
            function == "Square" && variables.iter().any(|(name, _)| name == "n")
        })
        .expect("a pause inside Square sees its parameter");
    assert!(in_square.1 > 0, "a call is deeper than Start");
    assert!(
        in_square
            .2
            .contains(&("n".to_string(), "3 AS INT32".to_string())),
        "{in_square:?}"
    );
    let last_in_start = seen
        .iter()
        .rfind(|(function, _, _)| function == "Start")
        .unwrap();
    assert!(
        last_in_start
            .2
            .contains(&("y".to_string(), "9 AS INT32".to_string())),
        "{last_in_start:?}"
    );
}

#[test]
fn a_debugger_that_terminates_stops_the_program_before_it_prints() {
    let (status, printed) = on_program_thread(|| {
        let validated = compile(WORKER);
        let mut output = Vec::new();
        let mut control = |_: &str, _: usize, _: bn_source::Span, _: &crate::DebugView| {
            crate::DebugDecision::Terminate
        };
        let status = crate::execute_validated_with_host_debug_control(
            &validated,
            &mut "".as_bytes(),
            &mut output,
            &HostEnv::sandbox(Vec::new()),
            &mut control,
        );
        (status.is_err(), String::from_utf8(output).unwrap())
    });
    assert!(status, "a terminated program is an error");
    assert_eq!(printed, "");
}

/// A HOST `Clock` that stands still: `Now` and `Timer` answer fixed numbers.
struct StillClock;

impl crate::provider::Provider for StillClock {
    fn call(
        &mut self,
        _core: &mut dyn crate::provider::CoreContext,
        member: &str,
        _arguments: Vec<Value>,
        _span: bn_source::Span,
    ) -> Result<Value, bn_diag::Diagnostic> {
        Ok(match member {
            "Now" => Value::Integer(86_400_000, bn_types::IntegerType::Int64),
            _ => Value::Integer(1_000, bn_types::IntegerType::Int64),
        })
    }
}

const CLOCK_PROGRAM: &str = "IMPORT HOST.Clock AS Clock\n\nFUNCTION Start() AS VOID\n    PRINT Clock.Now(), Clock.Timer()\nEND FUNCTION\n";

fn run_with_hosts(source: &str, hosts: Option<crate::provider::Providers>) -> Outcome {
    let source = source.to_string();
    on_program_thread(move || {
        let validated = compile(&source);
        let mut host = HostEnv::sandbox(Vec::new());
        if let Some(hosts) = hosts {
            host = host.with_hosts(hosts);
        }
        let mut output = Vec::new();
        let status =
            execute_validated_with_host(&validated, &mut "".as_bytes(), &mut output, &host)
                .map_err(|diagnostic| diagnostic.code.to_string());
        Outcome {
            status,
            stdout: String::from_utf8(output).unwrap(),
        }
    })
}

#[test]
fn a_registered_host_provider_serves_its_capability_to_the_program() {
    let mut hosts = crate::provider::Providers::default();
    hosts.register("Clock", std::sync::Arc::new(|| Box::new(StillClock)));
    let outcome = run_with_hosts(CLOCK_PROGRAM, Some(hosts));
    assert_eq!(outcome.status, Ok(0));
    assert_eq!(outcome.stdout, "86400000 1000\n");
}

#[test]
fn a_capability_the_host_does_not_provide_is_unavailable() {
    let outcome = run_with_hosts(CLOCK_PROGRAM, None);
    assert_eq!(
        outcome.status,
        Err("HOST_CAPABILITY_UNAVAILABLE".to_string())
    );
    assert_eq!(outcome.stdout, "");
}

const FAILING: &str = "FUNCTION Half(n AS INTEGER) AS INTEGER\n    RETURN n DIV 0\nEND FUNCTION\n\nFUNCTION Start() AS VOID\n    LET k AS INTEGER = 4\n    PRINT Half(k)\nEND FUNCTION\n";

/// The frames a runtime error left, by function, depth and bindings.
type TrapFrames = Vec<(String, usize, Vec<String>)>;

/// Runs `source` under a debugger whose control answers `decision`, and
/// returns what the trap was handed: the error code and the frames.
fn trapped(source: &'static str, decision: crate::DebugDecision) -> Vec<(String, TrapFrames)> {
    on_program_thread(move || {
        let validated = compile(source);
        let mut seen = Vec::new();
        let mut control =
            |_: &str, _: usize, _: bn_source::Span, _: &dyn crate::DebugPause| decision;
        let mut trap = |error: &bn_diag::Diagnostic, frames: &[crate::DebugTrapFrame]| {
            let frames = frames
                .iter()
                .map(|frame| {
                    let names = frame
                        .view
                        .variables
                        .iter()
                        .map(|v| v.name.clone())
                        .collect();
                    (frame.function.clone(), frame.depth, names)
                })
                .collect();
            seen.push((error.code.to_owned(), frames));
        };
        let _ = crate::execute_validated_with_host_debugger(
            &validated,
            &mut "".as_bytes(),
            &mut Vec::new(),
            &HostEnv::sandbox(Vec::new()),
            &mut control,
            &mut trap,
            &|_, _| true,
        );
        seen
    })
}

#[test]
fn a_runtime_error_hands_every_frame_to_the_trap_once() {
    let seen = trapped(FAILING, crate::DebugDecision::Continue);
    assert_eq!(
        seen,
        vec![(
            "DIVISION_BY_ZERO".to_owned(),
            vec![
                ("Half".to_owned(), 1, vec!["n".to_owned()]),
                ("Start".to_owned(), 0, vec!["k".to_owned()]),
            ]
        )]
    );
}

#[test]
fn an_end_the_debugger_asked_for_is_not_trapped() {
    assert_eq!(
        trapped(FAILING, crate::DebugDecision::Terminate),
        Vec::new()
    );
}

/// A field is kept as it is, and the live objects once: neither is copied for a
/// client that may never ask (ide-tooling.md, "Threads").
#[test]
fn what_is_kept_for_a_debugger_copies_no_vector_and_no_list_twice() {
    const OBJECTS: &str = "CLASS Holder\n    PUBLIC cells AS INTEGER[4] = [1, 2, 3, 4]\n    PUBLIC FUNCTION CONSTRUCTOR()\n    END FUNCTION\nEND CLASS\nFUNCTION Down(n AS INTEGER, held AS Holder) AS INTEGER\n    IF n = 0 THEN\n        RETURN 1 DIV n\n    END IF\n    RETURN Down(n - 1, held)\nEND FUNCTION\nFUNCTION Start() AS VOID\n    LET held AS Holder = NEW Holder()\n    PRINT Down(3, held)\nEND FUNCTION\n";
    let (live, shown) = on_program_thread(|| {
        let validated = compile(OBJECTS);
        let mut live = Vec::new();
        let mut shown = Vec::new();
        let mut control = |_: &str, _: usize, _: bn_source::Span, _: &dyn crate::DebugPause| {
            crate::DebugDecision::Continue
        };
        let mut trap = |_: &bn_diag::Diagnostic, frames: &[crate::DebugTrapFrame]| {
            live = frames.iter().map(|frame| frame.view.arc.len()).collect();
            shown = frames
                .iter()
                .flat_map(|frame| frame.view.shown().variables)
                .filter(|variable| variable.name == "held")
                .map(|variable| variable.children[0].value.clone())
                .collect();
        };
        let _ = crate::execute_validated_with_host_debugger(
            &validated,
            &mut "".as_bytes(),
            &mut Vec::new(),
            &HostEnv::sandbox(Vec::new()),
            &mut control,
            &mut trap,
            &|_, _| true,
        );
        (live, shown)
    });
    assert_eq!(live, [1, 0, 0, 0, 0], "the innermost frame lists them");
    assert_eq!(shown, ["[1, 2, 3, 4]"; 5], "each frame shows its fields");
}

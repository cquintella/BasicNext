use super::breakpoints::executable_lines_from_source;
use super::views::evaluate_response;
use super::{
    SessionState, StepMode, breakpoint_response, conditions::Breakpoint, execute_program,
    read_message, request_pause, resume_session, terminate_session, validate_launch,
    variables_response, write_message,
};
use serde_json::json;
use std::{
    collections::{BTreeMap, HashMap},
    io::Cursor,
    sync::{Arc, Condvar, Mutex},
};

#[test]
fn framing_round_trips_bounded_json() {
    let payload = serde_json::to_vec(&json!({"seq": 1, "command": "initialize"})).unwrap();
    let framed = format!("Content-Length: {}\r\n\r\n", payload.len());
    let mut input = Cursor::new([framed.as_bytes(), payload.as_slice()].concat());
    assert_eq!(read_message(&mut input).unwrap().unwrap()["seq"], 1);
    let mut output = Vec::new();
    write_message(&mut output, &json!({"ok": true})).unwrap();
    assert!(
        String::from_utf8(output)
            .unwrap()
            .starts_with("Content-Length:")
    );
}

#[test]
fn breakpoint_registry_deduplicates_and_bounds_lines() {
    let mut registry = HashMap::new();
    let response = breakpoint_response(
        &json!({"arguments": {"source": {"path": "main.bn"}, "breakpoints": [
            {"line": 4}, {"line": 4}, {"line": 0}
        ]}}),
        &mut registry,
    )
    .unwrap();
    assert_eq!(response["breakpoints"].as_array().unwrap().len(), 3);
    assert_eq!(registry["main.bn"].len(), 1);
    assert_eq!(response["breakpoints"][0]["verified"], false);
}

#[test]
fn executable_line_mapping_uses_statement_spans() {
    let lines = executable_lines_from_source(
        "FUNCTION Start() AS VOID\nPRINT \"ok\"\nEND FUNCTION\n",
        "main.bn".into(),
    )
    .unwrap();
    assert!(lines.contains(&2));
    assert!(!lines.contains(&1));
}

#[test]
fn launch_requires_a_bounded_bn_file() {
    assert!(validate_launch(&json!({"arguments": {"program": "missing.txt"}})).is_err());
    assert!(validate_launch(&json!({"arguments": {"program": "missing.bn"}})).is_err());
}

// Unit tests run with the crate directory as cwd; the fixture lives at the
// workspace root.
const HELLO: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/hello.bn");

#[test]
fn launch_accepts_a_valid_frontend_program() {
    assert!(validate_launch(&json!({"arguments": {"program": HELLO}})).is_ok());
}

#[test]
fn execution_session_pauses_then_resumes() {
    let session = Arc::new((
        Mutex::new(SessionState {
            stop_on_entry: true,
            ..SessionState::default()
        }),
        Condvar::new(),
    ));
    let breakpoints = Arc::new(Mutex::new(HashMap::new()));
    let worker_session = Arc::clone(&session);
    let worker_breakpoints = Arc::clone(&breakpoints);
    let worker =
        std::thread::spawn(move || execute_program(HELLO, &worker_session, &worker_breakpoints));
    let (lock, condvar) = &*session;
    let mut state = lock.lock().unwrap();
    while !state.paused {
        state = condvar.wait(state).unwrap();
    }
    drop(state);
    resume_session(&session, None);
    assert_eq!(worker.join().unwrap().unwrap(), 0);
}

/// The ARC inspection of `bni dap` (proposal `arc-shared-core-0.6.5`): an
/// object shows its class, id and strong count, expands into its fields and
/// an `[arc]` child; a weak binding shows whether its object lives; the `ARC`
/// scope lists the live objects; `:arc` and `:arc name` read the core.
#[test]
fn a_paused_session_shows_objects_from_the_arc_core() {
    let directory = std::env::temp_dir().join(format!("bn-dap-arc-{}", std::process::id()));
    std::fs::create_dir_all(&directory).unwrap();
    let path = directory.join("arc.bn");
    std::fs::write(
        &path,
        "CLASS Box\n    PUBLIC label AS STRING = \"b\"\n    PUBLIC FUNCTION CONSTRUCTOR()\n    END FUNCTION\nEND CLASS\n\nFUNCTION Start() AS VOID\n    LET b AS Box = NEW Box()\n    LET w AS WEAK Box OR NULL = b\n    PRINT b.label\nEND FUNCTION\n",
    )
    .unwrap();
    let program = path.to_string_lossy().into_owned();
    let session = Arc::new((Mutex::new(SessionState::default()), Condvar::new()));
    let breakpoints = Arc::new(Mutex::new(HashMap::from([(
        program.clone(),
        BTreeMap::from([(10_u64, Breakpoint::default())]),
    )])));
    let worker_session = Arc::clone(&session);
    let worker_breakpoints = Arc::clone(&breakpoints);
    let worker_program = program.clone();
    let worker = std::thread::spawn(move || {
        execute_program(&worker_program, &worker_session, &worker_breakpoints)
    });
    // The first pause is at the start; continue to the breakpoint (line 10).
    let wait_line = |line: u64| {
        let (lock, condvar) = &*session;
        let mut state = lock.lock().unwrap();
        while !(state.paused && state.frame.as_ref().is_some_and(|frame| frame.line == line)) {
            if state.paused {
                drop(state);
                resume_session(&session, None);
                state = lock.lock().unwrap();
            }
            state = condvar
                .wait_timeout(state, std::time::Duration::from_millis(50))
                .unwrap()
                .0;
        }
    };
    wait_line(10);
    let locals = variables_response(&session, &json!({"arguments": {"variablesReference": 1}}));
    let locals = locals["variables"].as_array().unwrap();
    let object = locals
        .iter()
        .find(|variable| variable["value"].as_str().unwrap().contains("(strong 1)"))
        .expect("the object binding shows its strong count");
    assert_eq!(object["name"], "b");
    assert!(
        object["value"].as_str().unwrap().starts_with("Box#"),
        "{object}"
    );
    let weak = locals
        .iter()
        .find(|variable| variable["value"].as_str().unwrap().starts_with("→ Box#"))
        .expect("the weak binding shows its object");
    assert_eq!(weak["name"], "w");
    assert!(
        weak["value"].as_str().unwrap().ends_with("(alive)"),
        "{weak}"
    );
    let reference = object["variablesReference"].as_u64().unwrap();
    assert_ne!(reference, 0, "an object expands");
    let children = variables_response(
        &session,
        &json!({"arguments": {"variablesReference": reference}}),
    );
    let children = children["variables"].as_array().unwrap();
    assert!(children.iter().any(|child| child["name"] == "label"));
    let arc = children
        .iter()
        .find(|child| child["name"] == "[arc]")
        .expect("an [arc] child");
    assert!(
        arc["value"]
            .as_str()
            .unwrap()
            .contains("strong 1, generation 1"),
        "{arc}"
    );
    let scope = variables_response(&session, &json!({"arguments": {"variablesReference": 2}}));
    let scope = scope["variables"].as_array().unwrap();
    assert_eq!(scope.len(), 1, "{scope:?}");
    assert_eq!(scope[0]["value"], "Box (strong 1)");
    let listed = evaluate_response(&session, &json!({"arguments": {"expression": ":arc"}}));
    assert!(
        listed["result"]
            .as_str()
            .unwrap()
            .ends_with("Box (strong 1)"),
        "{listed}"
    );
    let name = object["name"].as_str().unwrap();
    let one = evaluate_response(
        &session,
        &json!({"arguments": {"expression": format!(":arc {name}")}}),
    );
    assert!(
        one["result"].as_str().unwrap().contains("generation 1"),
        "{one}"
    );
    terminate_session(&session);
    let _ = worker.join();
    let _ = std::fs::remove_dir_all(&directory);
}

#[test]
fn dap_stepping_next_step_in_step_out_and_pause() {
    let directory = std::env::temp_dir().join(format!("bn-dap-step-{}", std::process::id()));
    std::fs::create_dir_all(&directory).unwrap();
    let path = directory.join("step.bn");
    std::fs::write(
        &path,
        "FUNCTION Helper(x AS INTEGER) AS INTEGER\n    LET y AS INTEGER = x * 2\n    RETURN y\nEND FUNCTION\n\nFUNCTION Start() AS VOID\n    LET a AS INTEGER = 10\n    LET b AS INTEGER = Helper(a)\n    PRINT b\nEND FUNCTION\n",
    )
    .unwrap();
    let program = path.to_string_lossy().into_owned();
    let session = Arc::new((
        Mutex::new(SessionState {
            stop_on_entry: true,
            ..SessionState::default()
        }),
        Condvar::new(),
    ));
    let breakpoints = Arc::new(Mutex::new(HashMap::new()));
    let worker_session = Arc::clone(&session);
    let worker_breakpoints = Arc::clone(&breakpoints);
    let worker_program = program.clone();
    let worker = std::thread::spawn(move || {
        execute_program(&worker_program, &worker_session, &worker_breakpoints)
    });

    let wait_for_pause = |session: &Arc<(Mutex<SessionState>, Condvar)>| {
        let (lock, condvar) = &**session;
        let mut state = lock.lock().unwrap();
        while !state.paused {
            state = condvar.wait(state).unwrap();
        }
        (
            state
                .frame
                .as_ref()
                .map(|f| f.function.clone())
                .unwrap_or_default(),
            state.frame.as_ref().map_or(0, |f| f.depth),
            state.frame.as_ref().map_or(0, |f| f.line),
        )
    };

    // 1. Initial pause at entry
    let (func, depth, line) = wait_for_pause(&session);
    assert_eq!(func, "Start");
    assert_eq!(depth, 0);
    assert_eq!(line, 7);

    // 2. Step in -> advances to LET b = Helper(a) at line 8
    resume_session(&session, Some(StepMode::In));
    let (func, depth, line) = wait_for_pause(&session);
    assert_eq!(func, "Start");
    assert_eq!(depth, 0);
    assert_eq!(line, 8);

    // 3. Step in -> steps into Helper at line 2
    resume_session(&session, Some(StepMode::In));
    let (func, depth, line) = wait_for_pause(&session);
    assert_eq!(func, "Helper");
    assert_eq!(depth, 1);
    assert_eq!(line, 2);

    // 4. Next -> advances to RETURN y at line 3 in Helper
    resume_session(&session, Some(StepMode::Next(1)));
    let (func, depth, line) = wait_for_pause(&session);
    assert_eq!(func, "Helper");
    assert_eq!(depth, 1);
    assert_eq!(line, 3);

    // 5. Step out -> returns to Start at depth 0
    resume_session(&session, Some(StepMode::Out(0)));
    let (func, depth, _line) = wait_for_pause(&session);
    assert_eq!(func, "Start");
    assert_eq!(depth, 0);

    // 6. Test pause command. The pause is requested before the resume: one
    // statement is left, so a request sent after it could arrive once the
    // program has ended, and nothing would ever pause.
    request_pause(&session);
    resume_session(&session, None);
    // Should stop due to pause
    let (lock, condvar) = &*session;
    let mut state = lock.lock().unwrap();
    while !state.paused {
        state = condvar.wait(state).unwrap();
    }
    assert!(state.paused);
    drop(state);

    // 7. Resume to finish
    resume_session(&session, None);
    let exit_code = worker.join().unwrap().unwrap();
    assert_eq!(exit_code, 0);
    let _ = std::fs::remove_dir_all(&directory);
}
#[test]
fn variables_response_shows_bindings_by_source_name_and_hides_ssa() {
    let directory = std::env::temp_dir().join(format!("bn-dap-vars-{}", std::process::id()));
    std::fs::create_dir_all(&directory).unwrap();
    let path = directory.join("vars.bn");
    std::fs::write(
        &path,
        "FUNCTION Add(alpha AS INTEGER, beta AS INTEGER) AS INTEGER\n    LET sum AS INTEGER = alpha + beta\n    RETURN sum\nEND FUNCTION\n\nFUNCTION Start() AS VOID\n    LET greeting AS STRING = \"hello\"\n    LET total AS INTEGER = Add(10, 20)\n    PRINT greeting\nEND FUNCTION\n",
    )
    .unwrap();
    let program = path.to_string_lossy().into_owned();
    let session = Arc::new((Mutex::new(SessionState::default()), Condvar::new()));
    let breakpoints = Arc::new(Mutex::new(HashMap::from([(
        program.clone(),
        BTreeMap::from([(9_u64, Breakpoint::default())]),
    )])));
    let worker_session = Arc::clone(&session);
    let worker_breakpoints = Arc::clone(&breakpoints);
    let worker_program = program.clone();
    let worker = std::thread::spawn(move || {
        execute_program(&worker_program, &worker_session, &worker_breakpoints)
    });
    let wait_line = |line: u64| {
        let (lock, condvar) = &*session;
        let mut state = lock.lock().unwrap();
        while !(state.paused && state.frame.as_ref().is_some_and(|frame| frame.line == line)) {
            if state.paused {
                drop(state);
                resume_session(&session, None);
                state = lock.lock().unwrap();
            }
            state = condvar
                .wait_timeout(state, std::time::Duration::from_millis(50))
                .unwrap()
                .0;
        }
    };
    wait_line(9);
    let locals = variables_response(&session, &json!({"arguments": {"variablesReference": 1}}));
    let vars = locals["variables"].as_array().unwrap();
    let names = vars
        .iter()
        .map(|v| v["name"].as_str().unwrap())
        .collect::<Vec<_>>();
    assert!(
        names.contains(&"greeting"),
        "expected 'greeting' in locals, got {names:?}"
    );
    assert!(
        names.contains(&"total"),
        "expected 'total' in locals, got {names:?}"
    );
    assert!(
        vars.iter()
            .all(|v| !v["name"].as_str().unwrap().starts_with("symbol#")),
        "symbol# must not appear in variables, got {names:?}"
    );
    assert!(
        vars.iter()
            .all(|v| !v["name"].as_str().unwrap().starts_with("value#")),
        "value# must not appear in variables, got {names:?}"
    );
    terminate_session(&session);
    let _ = worker.join();
    let _ = std::fs::remove_dir_all(&directory);
}

#[test]
fn line_breakpoint_stops_once_per_iteration_in_a_loop() {
    let directory = std::env::temp_dir().join(format!("bn-dap-loop-stop-{}", std::process::id()));
    std::fs::create_dir_all(&directory).unwrap();
    let path = directory.join("loop.bn");
    std::fs::write(
        &path,
        "FUNCTION Start() AS VOID\n    LET total AS INTEGER = 0\n    FOR i AS INTEGER = 1 TO 3\n        total = total + i\n    END FOR\n    PRINT total\nEND FUNCTION\n",
    )
    .unwrap();
    let program = path.to_string_lossy().into_owned();
    let session = Arc::new((Mutex::new(SessionState::default()), Condvar::new()));
    let breakpoints = Arc::new(Mutex::new(HashMap::from([(
        program.clone(),
        BTreeMap::from([(4_u64, Breakpoint::default())]),
    )])));
    let worker_session = Arc::clone(&session);
    let worker_breakpoints = Arc::clone(&breakpoints);
    let worker_program = program.clone();
    let worker = std::thread::spawn(move || {
        execute_program(&worker_program, &worker_session, &worker_breakpoints)
    });

    let mut stop_count = 0;
    let (lock, condvar) = &*session;
    loop {
        let mut state = lock.lock().unwrap();
        while !state.paused && !state.terminate {
            let res = condvar
                .wait_timeout(state, std::time::Duration::from_millis(50))
                .unwrap();
            state = res.0;
            if res.1.timed_out() {
                break;
            }
        }
        if state.paused && state.frame.as_ref().is_some_and(|f| f.line == 4) {
            stop_count += 1;
            drop(state);
            resume_session(&session, None);
        } else {
            break;
        }
    }
    let exit_code = worker.join().unwrap().unwrap();
    assert_eq!(exit_code, 0);
    assert_eq!(
        stop_count, 3,
        "expected 3 stops on line 4 (one per iteration), but stopped {stop_count} times"
    );
    let _ = std::fs::remove_dir_all(&directory);
}

#[test]
fn a_header_line_past_its_ceiling_is_refused_without_buffering_it() {
    let long = format!(
        "X-Pad: {}\r\n\r\n",
        "a".repeat(super::MAX_HEADER_LINE_BYTES * 4)
    );
    let mut input = Cursor::new(long.into_bytes());
    assert!(read_message(&mut input).is_err());
    let consumed = usize::try_from(input.position()).expect("position");
    assert!(
        consumed <= super::MAX_HEADER_LINE_BYTES + 1,
        "read {consumed} bytes of one header line"
    );
}

/// A writer that records when it is dropped: the event thread holds the
/// session's writer, so the writer outlives the session only if that thread
/// does.
struct DropFlag(Arc<std::sync::atomic::AtomicBool>);

impl std::io::Write for DropFlag {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Drop for DropFlag {
    fn drop(&mut self) {
        self.0.store(true, std::sync::atomic::Ordering::SeqCst);
    }
}

#[test]
fn the_event_thread_ends_with_the_session() {
    let dropped = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let payload =
        serde_json::to_vec(&json!({"seq": 1, "type": "request", "command": "initialize"})).unwrap();
    let framed = format!("Content-Length: {}\r\n\r\n", payload.len());
    let input = Cursor::new([framed.as_bytes(), payload.as_slice()].concat());
    super::run_session(input, DropFlag(Arc::clone(&dropped))).expect("session");
    assert!(
        dropped.load(std::sync::atomic::Ordering::SeqCst),
        "the event thread still holds the writer after the session ended"
    );
}

/// The program `launch` validated is the one that runs: it is compiled
/// once, so removing the file after validation does not stop it.
#[test]
fn a_launch_is_compiled_once() {
    let directory = std::env::temp_dir().join(format!("bn-dap-once-{}", std::process::id()));
    std::fs::create_dir_all(&directory).unwrap();
    let path = directory.join("once.bn");
    std::fs::write(
        &path,
        "FUNCTION Start() AS INTEGER\n    RETURN 0\nEND FUNCTION\n",
    )
    .unwrap();
    let program = path.to_string_lossy().into_owned();
    let prepared =
        validate_launch(&json!({"arguments": {"program": program}})).expect("valid launch");
    std::fs::remove_dir_all(&directory).unwrap();
    let session = Arc::new((Mutex::new(SessionState::default()), Condvar::new()));
    let breakpoints = Arc::new(Mutex::new(HashMap::new()));
    let exit = super::execute_prepared(&Arc::new(prepared), &program, &session, &breakpoints, None)
        .map_err(|error| error.message.to_string());
    assert_eq!(exit, Ok(0));
}

/// A breakpoint set in an imported module's file stops there, not only in
/// the entry file.
#[test]
fn a_breakpoint_in_an_imported_module_stops() {
    let directory = std::env::temp_dir().join(format!("bn-dap-import-{}", std::process::id()));
    std::fs::create_dir_all(&directory).unwrap();
    let helper = directory.join("Helper.bn");
    std::fs::write(
        &helper,
        "EXPORT FUNCTION One() AS INTEGER\n    RETURN 1\nEND FUNCTION\n",
    )
    .unwrap();
    let entry = directory.join("main.bn");
    std::fs::write(
        &entry,
        "IMPORT Helper AS Helper\n\nFUNCTION Start() AS INTEGER\n    PRINT Helper.One()\n    RETURN 0\nEND FUNCTION\n",
    )
    .unwrap();
    let program = entry.to_string_lossy().into_owned();
    let session = Arc::new((Mutex::new(SessionState::default()), Condvar::new()));
    let mut registry = HashMap::new();
    breakpoint_response(
        &json!({"arguments": {
            "source": {"path": helper.to_string_lossy()},
            "breakpoints": [{"line": 2}]
        }}),
        &mut registry,
    )
    .unwrap();
    let breakpoints = Arc::new(Mutex::new(registry));
    let worker_session = Arc::clone(&session);
    let worker_breakpoints = Arc::clone(&breakpoints);
    let worker =
        std::thread::spawn(move || execute_program(&program, &worker_session, &worker_breakpoints));
    let (lock, condvar) = &*session;
    let state = lock.lock().unwrap();
    let (state, waited) = condvar
        .wait_timeout_while(state, std::time::Duration::from_secs(30), |state| {
            !state.paused && !state.terminate
        })
        .unwrap();
    assert!(!waited.timed_out(), "the program never stopped");
    let frame = state.frame.clone().expect("a stopped frame");
    assert_eq!(frame.line, 2, "stopped in Helper.bn at line 2");
    assert!(frame.function.ends_with("One"), "{}", frame.function);
    assert!(frame.view.is_some(), "a stopped frame shows its bindings");
    drop(state);
    let stack = super::stack_response(&session, &json!({}));
    resume_session(&session, None);
    assert_eq!(worker.join().unwrap(), Ok(0));
    let helper = helper.canonicalize().unwrap();
    let entry = entry.canonicalize().unwrap();
    std::fs::remove_dir_all(&directory).unwrap();
    assert_eq!(stack["totalFrames"], 2, "{stack}");
    assert_eq!(stack["stackFrames"][0]["name"], "Helper.One");
    assert_eq!(stack["stackFrames"][0]["line"], 2);
    assert_eq!(
        stack["stackFrames"][0]["source"]["path"],
        helper.to_string_lossy().as_ref()
    );
    assert_eq!(stack["stackFrames"][1]["name"], "Start");
    assert_eq!(stack["stackFrames"][1]["line"], 4);
    assert_eq!(
        stack["stackFrames"][1]["source"]["path"],
        entry.to_string_lossy().as_ref()
    );
}

/// Waits until the program `session` runs is paused, or fails the test.
fn wait_for_pause(session: &super::SharedSession) {
    let (lock, condvar) = &**session;
    let state = lock.lock().unwrap();
    let (state, waited) = condvar
        .wait_timeout_while(state, std::time::Duration::from_secs(30), |state| {
            !state.paused && !state.terminate
        })
        .unwrap();
    assert!(!waited.timed_out(), "the program never stopped");
    assert!(state.paused, "the program ended instead of pausing");
}

/// A source whose canonical path is not UTF-8 (reached here through a
/// UTF-8 symbolic link) is listed without a `path`: the adapter neither
/// panics nor sends a path the editor cannot open.
#[cfg(all(unix, not(target_vendor = "apple")))]
#[test]
fn a_frame_whose_canonical_path_is_not_utf8_has_no_path() {
    use std::os::unix::ffi::OsStrExt as _;

    let base = std::env::temp_dir().join(format!("bn-dap-non-utf8-{}", std::process::id()));
    let real = base.join(std::ffi::OsStr::from_bytes(b"real-\xff"));
    std::fs::create_dir_all(&real).unwrap();
    std::fs::write(
        real.join("main.bn"),
        "FUNCTION Start() AS INTEGER\n    PRINT 1\n    RETURN 0\nEND FUNCTION\n",
    )
    .unwrap();
    let link = base.join("link");
    std::os::unix::fs::symlink(&real, &link).unwrap();
    let program = link.join("main.bn").to_string_lossy().into_owned();
    let session = Arc::new((Mutex::new(SessionState::default()), Condvar::new()));
    session.0.lock().unwrap().stop_on_entry = true;
    let breakpoints = Arc::new(Mutex::new(HashMap::new()));
    let worker_session = Arc::clone(&session);
    let worker =
        std::thread::spawn(move || execute_program(&program, &worker_session, &breakpoints));
    wait_for_pause(&session);
    let stack = std::panic::catch_unwind(|| super::stack_response(&session, &json!({})));
    // A panic inside `stack_response` poisons the session lock; clear it so
    // the program can be resumed and the test fails instead of hanging.
    session.0.clear_poison();
    resume_session(&session, None);
    let exit = worker.join().unwrap();
    std::fs::remove_dir_all(&base).unwrap();
    let stack = stack.expect("stackTrace must not panic on a non-UTF-8 path");
    assert_eq!(exit, Ok(0));
    let source = &stack["stackFrames"][0]["source"];
    assert_eq!(source["name"], "main.bn", "{stack}");
    assert!(source.get("path").is_none(), "{stack}");
}

/// Every `stackTrace` response fits one DAP message: it honours
/// `startFrame` and `levels`, never sends more than `MAX_STACK_FRAMES`
/// frames, and `totalFrames` counts the whole stack so the editor can page.
#[test]
fn a_deep_stack_is_paged_within_the_message_bound() {
    const DEPTH: usize = 300;
    let directory = std::env::temp_dir().join(format!("bn-dap-deep-{}", std::process::id()));
    std::fs::create_dir_all(&directory).unwrap();
    let entry = directory.join("main.bn");
    std::fs::write(
        &entry,
        format!(
            "FUNCTION Down(n AS INTEGER) AS INTEGER\n    IF n = 0 THEN\n        RETURN 0\n    END IF\n    RETURN Down(n - 1)\nEND FUNCTION\n\nFUNCTION Start() AS INTEGER\n    RETURN Down({DEPTH})\nEND FUNCTION\n"
        ),
    )
    .unwrap();
    let program = entry.to_string_lossy().into_owned();
    let session = Arc::new((Mutex::new(SessionState::default()), Condvar::new()));
    let mut registry = HashMap::new();
    breakpoint_response(
        &json!({"arguments": {"source": {"path": program}, "breakpoints": [{"line": 3}]}}),
        &mut registry,
    )
    .unwrap();
    let breakpoints = Arc::new(Mutex::new(registry));
    let prepared =
        validate_launch(&json!({"arguments": {"program": program}})).expect("valid launch");
    let worker = super::start_program(prepared, program, Arc::clone(&session), breakpoints, None)
        .expect("the program thread starts");
    wait_for_pause(&session);
    let whole = super::stack_response(&session, &json!({}));
    let first = super::stack_response(&session, &json!({"arguments": {"levels": 20}}));
    let tail = super::stack_response(
        &session,
        &json!({"arguments": {"startFrame": super::MAX_STACK_FRAMES, "levels": super::MAX_STACK_FRAMES}}),
    );
    let past = super::stack_response(&session, &json!({"arguments": {"startFrame": 10_000}}));
    breakpoints_cleared_and_resumed(&session);
    worker.join().unwrap();
    assert_eq!(exit_code(&session), Some(0));
    std::fs::remove_dir_all(&directory).unwrap();

    let total = DEPTH + 2; // Down(DEPTH) .. Down(0), then Start.
    for stack in [&whole, &first, &tail, &past] {
        assert_eq!(stack["totalFrames"], total, "{stack}");
        let bytes = serde_json::to_vec(stack).unwrap().len();
        assert!(bytes <= super::MAX_MESSAGE_BYTES, "{bytes} bytes");
    }
    let frames = |stack: &serde_json::Value| stack["stackFrames"].as_array().unwrap().clone();
    assert_eq!(frames(&whole).len(), super::MAX_STACK_FRAMES);
    assert_eq!(frames(&whole)[0]["name"], "Down");
    assert_eq!(frames(&whole)[0]["line"], 3);
    assert_eq!(frames(&first).len(), 20);
    assert_eq!(frames(&tail).len(), total - super::MAX_STACK_FRAMES);
    assert_eq!(frames(&tail).last().unwrap()["name"], "Start");
    assert_eq!(
        frames(&tail)[0]["id"],
        u64::try_from(super::MAX_STACK_FRAMES + 1).unwrap(),
        "frame ids stay stable across pages"
    );
    assert!(frames(&past).is_empty());
}

/// Even below `MAX_STACK_FRAMES`, frames with long function names or paths
/// cannot push one `stackTrace` response past `MAX_MESSAGE_BYTES`.
#[test]
fn stack_response_bounds_serialized_bytes_with_long_frame_names() {
    let long_name = "F".repeat(6 * 1024);
    let source_id = bn_source::SourceId(1);
    let mut state = SessionState {
        paused: true,
        frame: Some(super::DebugFrame {
            function: long_name.clone(),
            depth: super::MAX_STACK_FRAMES,
            line: 1,
            source: source_id,
            view: None,
        }),
        ..SessionState::default()
    };
    state
        .sources
        .insert(source_id, std::path::PathBuf::from("/tmp/long.bn"));
    for depth in 0..super::MAX_STACK_FRAMES {
        state.callers.push(super::DebugFrame {
            function: long_name.clone(),
            depth,
            line: 1,
            source: source_id,
            view: None,
        });
    }
    let total = state.callers.len() + 1;
    let session = Arc::new((Mutex::new(state), Condvar::new()));
    let stack = super::stack_response(&session, &json!({}));
    assert_eq!(stack["totalFrames"], total);
    let frames = stack["stackFrames"].as_array().unwrap();
    assert!(!frames.is_empty());
    assert!(
        frames.len() < super::MAX_STACK_FRAMES,
        "byte cap must trim the page before 200 x 6 KiB frames exceed 1 MiB"
    );
    let bytes = serde_json::to_vec(&stack).unwrap().len();
    assert!(
        bytes <= super::MAX_MESSAGE_BYTES - 1024,
        "serialized stackTrace page ({bytes} bytes) must fit inside MAX_MESSAGE_BYTES"
    );
}

/// Lets a paused program run to its end with no breakpoint left.
fn breakpoints_cleared_and_resumed(session: &super::SharedSession) {
    loop {
        resume_session(session, None);
        let (lock, condvar) = &**session;
        let state = lock.lock().unwrap();
        let (state, _) = condvar
            .wait_timeout_while(state, std::time::Duration::from_millis(200), |state| {
                !state.paused && !state.terminate
            })
            .unwrap();
        if !state.paused {
            return;
        }
    }
}

/// The `exitCode` of the `exited` event the session queued, if any.
fn exit_code(session: &super::SharedSession) -> Option<u64> {
    session.0.lock().unwrap().events.iter().find_map(|event| {
        (event["event"] == "exited").then(|| event["body"]["exitCode"].as_u64())?
    })
}

/// `bni dap` runs a program on the same stack and budget as `bni run`, so a
/// recursion `bni run` completes also completes under the debugger (depth
/// 300 completes under a debug `bni run`; the 2 MiB thread stopped at 50).
#[test]
fn a_launched_program_recurses_as_deep_as_bni_run() {
    let directory = std::env::temp_dir().join(format!("bn-dap-depth-{}", std::process::id()));
    std::fs::create_dir_all(&directory).unwrap();
    let entry = directory.join("main.bn");
    std::fs::write(
        &entry,
        "FUNCTION Down(n AS INTEGER) AS INTEGER\n    IF n = 0 THEN\n        RETURN 0\n    END IF\n    RETURN Down(n - 1)\nEND FUNCTION\n\nFUNCTION Start() AS INTEGER\n    RETURN Down(300)\nEND FUNCTION\n",
    )
    .unwrap();
    let program = entry.to_string_lossy().into_owned();
    let prepared =
        validate_launch(&json!({"arguments": {"program": program}})).expect("valid launch");
    let session = Arc::new((Mutex::new(SessionState::default()), Condvar::new()));
    let breakpoints = Arc::new(Mutex::new(HashMap::new()));
    super::start_program(prepared, program, Arc::clone(&session), breakpoints, None)
        .expect("the program thread starts")
        .join()
        .unwrap();
    std::fs::remove_dir_all(&directory).unwrap();
    assert_eq!(
        exit_code(&session),
        Some(0),
        "the program stopped before its end"
    );
}

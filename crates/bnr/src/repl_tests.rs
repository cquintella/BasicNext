use super::*;

#[test]
fn test_repl_helper_completion() {
    let context = Arc::new(Mutex::new(
            "CLASS Person\n    PUBLIC name AS STRING\n    PUBLIC FUNCTION Greet() AS VOID\n    END FUNCTION\n    PUBLIC FUNCTION CONSTRUCTOR()\n    END FUNCTION\nEND CLASS\nFUNCTION Start() AS VOID\n    LET p AS Person = NEW Person()\nEND FUNCTION\n".to_string(),
        ));
    let helper = ReplHelper {
        commands: vec![":quit".to_string(), ":reset".to_string()],
        keywords: vec!["PRINT".to_string()],
        context,
        workspace_root: None,
    };
    let history = rustyline::history::DefaultHistory::new();
    let rl_ctx = rustyline::Context::new(&history);

    let (pos, candidates) = helper.complete(":q", 2, &rl_ctx).expect("completion");
    assert_eq!(pos, 0);
    assert_eq!(candidates.len(), 1);
    assert_eq!(candidates[0].display, ":quit");

    let (pos, candidates) = helper.complete("p.", 2, &rl_ctx).expect("completion");
    assert_eq!(pos, 2);
    let displays: Vec<_> = candidates.iter().map(|c| c.display.as_str()).collect();
    assert!(displays.contains(&"Greet"), "{displays:?}");
    assert!(displays.contains(&"name"), "{displays:?}");

    let (pos, candidates) = helper.complete("PRI", 3, &rl_ctx).expect("completion");
    assert_eq!(pos, 0);
    let displays: Vec<_> = candidates.iter().map(|c| c.display.as_str()).collect();
    assert!(displays.contains(&"PRINT"), "{displays:?}");
}

/// Runs piped `input` in a fresh session: whether it failed, its output and
/// its error output.
fn piped(input: &str) -> (bool, String, String) {
    let (mut session, options, _) = crate::session::tests::session();
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let failed = run_piped(&mut session, &options, input.as_bytes(), &mut out, &mut err);
    let text = |bytes: Vec<u8>| String::from_utf8(bytes).expect("utf-8");
    (failed, text(out), text(err))
}

#[test]
fn piped_turns_print_values_and_output_in_order() {
    let (failed, out, err) =
        piped("1 + 1\n\nLET x AS INTEGER = 2\nIF x > 1 THEN\n    PRINT \"big\"\nEND IF\n[1, 2]\n");
    assert!(!failed, "{err}");
    assert_eq!(out, "2 : INT32\nbig\n[1, 2] : INT32[2]\n");
    assert_eq!(err, "");
}

#[test]
fn a_piped_failure_is_reported_and_the_rest_still_runs() {
    let (failed, out, err) = piped("PRINT nope\nPRINT \"after\"\n");
    assert!(failed);
    assert_eq!(out, "after\n");
    assert!(err.contains("NAME_NOT_FOUND"), "{err}");
}

#[test]
fn an_incomplete_piped_turn_at_the_end_is_checked_and_fails() {
    let (failed, out, err) = piped("IF TRUE THEN\n    PRINT 1\n");
    assert!(failed);
    assert_eq!(out, "");
    assert!(!err.is_empty());
}

#[test]
fn piped_commands_run_and_quit_ends_with_success() {
    let (failed, out, _) = piped(":type 1\n:quit\nPRINT \"never\"\n");
    assert!(!failed);
    assert_eq!(out, "INT32\n");
    let (failed, _, err) = piped(":nope\n");
    assert!(failed);
    assert!(!err.is_empty());
}

#[test]
fn a_piped_turn_that_releases_a_variable_writes_its_notice() {
    let (failed, _, err) = piped(
        "STRUCT P\n    A AS INTEGER = 0\nEND STRUCT\nLET p AS P\nSTRUCT P\n    B AS INTEGER = 0\nEND STRUCT\n",
    );
    assert!(!failed, "{err}");
    assert_eq!(err.lines().count(), 1, "{err}");
}

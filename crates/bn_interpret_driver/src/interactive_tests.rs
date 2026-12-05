use super::*;
use bn_interp::HostEnv;

fn test_environment() -> (SessionAccumulator, InteractiveSession) {
    let host = HostEnv::sandbox(Vec::new());
    let session = InteractiveSession::new(host);
    let accumulator = SessionAccumulator::new();
    (accumulator, session)
}

#[test]
fn coordinator_expression_turn_success() {
    let (mut accumulator, mut session) = test_environment();

    // Turn 1: variable declaration
    let out1 = InteractiveCoordinator::execute_turn(
        &mut accumulator,
        &mut session,
        "LET x AS INTEGER = 10",
    );
    match out1 {
        TurnOutcome::Success(res) => {
            assert_eq!(res.exit_code, 0);
            assert_eq!(res.submission_kind, SubmissionKind::Statement);
            assert_eq!(res.result_type, None);
        }
        other => panic!("expected success, got {other:?}"),
    }

    // Turn 2: expression using variable
    let out2 = InteractiveCoordinator::execute_turn(&mut accumulator, &mut session, "x + 5");
    match out2 {
        TurnOutcome::Success(res) => {
            assert_eq!(res.exit_code, 0);
            assert_eq!(res.submission_kind, SubmissionKind::Expression);
            assert_eq!(res.result_value.as_deref(), Some("15"));
            assert_eq!(res.result_type.as_deref(), Some("INT32"));
        }
        other => panic!("expected success, got {other:?}"),
    }
}

#[test]
fn coordinator_compilation_failure_leaves_accumulator_intact() {
    let (mut accumulator, mut session) = test_environment();

    let out1 = InteractiveCoordinator::execute_turn(
        &mut accumulator,
        &mut session,
        "LET val AS INTEGER = 42",
    );
    assert!(matches!(out1, TurnOutcome::Success(_)));

    // Invalid turn: syntax error
    let out2 = InteractiveCoordinator::execute_turn(
        &mut accumulator,
        &mut session,
        "LET broken AS INTEGER =",
    );
    assert!(matches!(out2, TurnOutcome::CompilationFailure(_)));

    // Subsequent turn can still read prior valid variable
    let out3 = InteractiveCoordinator::execute_turn(&mut accumulator, &mut session, "val * 2");
    match out3 {
        TurnOutcome::Success(res) => {
            assert_eq!(res.result_value.as_deref(), Some("84"));
        }
        other => panic!("expected success, got {other:?}"),
    }
}

#[test]
fn coordinator_runtime_failure_is_reported() {
    let (mut accumulator, mut session) = test_environment();

    let out = InteractiveCoordinator::execute_turn(&mut accumulator, &mut session, "10 DIV 0");
    match out {
        TurnOutcome::RuntimeFailure { diagnostic, .. } => {
            assert_eq!(diagnostic.code, "DIVISION_BY_ZERO");
        }
        other => panic!("expected runtime failure, got {other:?}"),
    }
}

#[test]
fn coordinator_captures_stdout_from_print() {
    let (mut accumulator, mut session) = test_environment();

    let out = InteractiveCoordinator::execute_turn(
        &mut accumulator,
        &mut session,
        "PRINT \"hello coordinator\"",
    );
    match out {
        TurnOutcome::Success(res) => {
            assert_eq!(res.stdout.trim(), "hello coordinator");
            assert_eq!(res.submission_kind, SubmissionKind::Statement);
        }
        other => panic!("expected success, got {other:?}"),
    }
}

#[test]
fn coordinator_expression_resets_underscore_unless_referenced() {
    let (mut accumulator, mut session) = test_environment();

    // Turn 1: 10 + 20 -> _ = 30
    let out1 = InteractiveCoordinator::execute_turn(&mut accumulator, &mut session, "10 + 20");
    match out1 {
        TurnOutcome::Success(res) => {
            assert_eq!(res.result_value.as_deref(), Some("30"));
        }
        other => panic!("expected success, got {other:?}"),
    }

    // Turn 2: references _ -> _ + 5 = 35
    let out2 = InteractiveCoordinator::execute_turn(&mut accumulator, &mut session, "_ + 5");
    match out2 {
        TurnOutcome::Success(res) => {
            assert_eq!(res.result_value.as_deref(), Some("35"));
        }
        other => panic!("expected success, got {other:?}"),
    }
}

#[test]
fn coordinator_reassignment_and_new_bindings() {
    let (mut accumulator, mut session) = test_environment();

    let out1 = InteractiveCoordinator::execute_turn(
        &mut accumulator,
        &mut session,
        "LET val AS INT32 = 42",
    );
    assert!(matches!(out1, TurnOutcome::Success(_)));
    assert_eq!(
        accumulator.variables().get("val"),
        Some(&"INT32".to_string())
    );

    // Reassign existing variable
    let out2 = InteractiveCoordinator::execute_turn(&mut accumulator, &mut session, "val = 100");
    assert!(matches!(out2, TurnOutcome::Success(_)));

    // Read updated variable
    let out3 = InteractiveCoordinator::execute_turn(&mut accumulator, &mut session, "val + 1");
    match out3 {
        TurnOutcome::Success(res) => {
            assert_eq!(res.result_value.as_deref(), Some("101"));
        }
        other => panic!("expected success, got {other:?}"),
    }

    // Introduce second variable
    let out4 = InteractiveCoordinator::execute_turn(
        &mut accumulator,
        &mut session,
        "LET greeting AS STRING = \"hello\"",
    );
    assert!(matches!(out4, TurnOutcome::Success(_)));
    assert_eq!(
        accumulator.variables().get("greeting"),
        Some(&"STRING".to_string())
    );
    assert!(accumulator.variables().contains_key("val"));
    assert!(accumulator.variables().contains_key("greeting"));
    assert!(accumulator.variables().contains_key("_"));
}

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

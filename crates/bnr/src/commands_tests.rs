// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! The `:` commands of `bnr`, checked on what they write and their action.

use super::{CommandAction, handle_meta_command_to, is_meta_command};
use crate::session::ReplSession;
use crate::session::tests::{ok, session};
use bn_cli::options::Options;
use bn_interpret_driver::options::InterpreterOptions;

/// Runs `line` and returns its action, its output and its error output.
fn run(
    line: &str,
    session: &mut ReplSession,
    options: &Options,
    interpreter: &InterpreterOptions,
) -> (CommandAction, String, String) {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let action = handle_meta_command_to(line, session, options, interpreter, &mut out, &mut err);
    let text = |bytes: Vec<u8>| String::from_utf8(bytes).expect("utf-8");
    (action, text(out), text(err))
}

fn text(key: &str) -> String {
    format!("{}\n", bn_catalog::text("cli", key))
}

#[test]
fn a_line_is_a_command_when_it_starts_with_a_colon() {
    assert!(is_meta_command("  :help"));
    assert!(!is_meta_command("PRINT \":x\""));
}

#[test]
fn help_quit_and_an_unknown_command() {
    let (mut session, options, interpreter) = session();
    let (action, out, err) = run(":help", &mut session, &options, &interpreter);
    assert_eq!(
        (action, out, err),
        (
            CommandAction::Continue,
            text("msg.bnr_help_text"),
            String::new()
        )
    );
    assert_eq!(
        run(":q", &mut session, &options, &interpreter).0,
        CommandAction::Quit
    );
    assert_eq!(
        run(":quit", &mut session, &options, &interpreter).0,
        CommandAction::Quit
    );
    let (action, out, err) = run(":nope 1", &mut session, &options, &interpreter);
    assert_eq!(action, CommandAction::Failure);
    assert_eq!(out, "");
    assert_eq!(
        err,
        format!(
            "{}\n",
            bn_catalog::fill("cli", "msg.bnr_unknown_command", &[("command", &":nope")])
        )
    );
}

#[test]
fn bindings_lists_each_carried_variable_and_reset_empties_them() {
    let (mut session, options, interpreter) = session();
    let (_, out, _) = run(":bindings", &mut session, &options, &interpreter);
    assert_eq!(out, text("msg.bnr_empty_bindings"));
    ok(&mut session, &options, "LET n AS INTEGER = 1\n");
    let (action, out, _) = run(":vars", &mut session, &options, &interpreter);
    assert_eq!(action, CommandAction::Continue);
    let item = bn_catalog::fill(
        "cli",
        "msg.bnr_binding_item",
        &[("name", &"n"), ("type", &"INT32"), ("status", &"ALIVE")],
    );
    assert_eq!(out, format!("{}{item}\n", text("msg.bnr_active_bindings")));
    let (action, out, _) = run(":reset", &mut session, &options, &interpreter);
    assert_eq!(
        (action, out),
        (CommandAction::Continue, text("msg.bnr_reset_done"))
    );
    assert!(session.bindings().is_empty());
}

#[test]
fn type_names_the_type_or_reports_the_error() {
    let (mut session, options, interpreter) = session();
    assert_eq!(
        run(":type 1.5 * 2", &mut session, &options, &interpreter),
        (
            CommandAction::Continue,
            "FLOAT64\n".to_owned(),
            String::new()
        )
    );
    let (action, _, err) = run(":type", &mut session, &options, &interpreter);
    assert_eq!(
        (action, err),
        (CommandAction::Failure, text("msg.bnr_type_missing_expr"))
    );
    let (action, _, err) = run(":type missing", &mut session, &options, &interpreter);
    assert_eq!(action, CommandAction::Failure);
    assert!(err.contains("NAME_NOT_FOUND"), "{err}");
}

#[test]
fn policy_shows_the_active_settings() {
    let (mut session, options, interpreter) = session();
    let (action, out, _) = run(":policy", &mut session, &options, &interpreter);
    assert_eq!(action, CommandAction::Continue);
    assert!(out.starts_with(&text("msg.bnr_active_policy")), "{out}");
    let label = |key: &str| format!("  {}: ", bn_catalog::text("cli", key));
    for key in [
        "msg.bnr_sandbox",
        "msg.bnr_filesystem",
        "msg.bnr_read_roots",
        "msg.bnr_write_roots",
        "msg.bnr_module_paths",
        "msg.bnr_ffi_paths",
    ] {
        assert!(out.contains(&label(key)), "{key}: {out}");
    }
    assert_eq!(out.lines().count(), 7);
}

#[test]
fn arc_shows_live_objects_filtered_by_class() {
    let (mut session, options, interpreter) = session();
    ok(
        &mut session,
        &options,
        "CLASS Box\n    PUBLIC FUNCTION CONSTRUCTOR()\n    END FUNCTION\nEND CLASS\n",
    );
    ok(&mut session, &options, "LET b AS Box = NEW Box()\n");
    let inspection = session.arc_inspection();
    let panel = bn_catalog::fill(
        "cli",
        "msg.bnr_arc_panel",
        &[
            ("objects", &inspection.total_live_objects.to_string()),
            (
                "allocations",
                &inspection.live_memory_allocations.to_string(),
            ),
            ("instances", &inspection.live_instances.to_string()),
        ],
    );
    let (action, out, _) = run(":arc", &mut session, &options, &interpreter);
    assert_eq!(action, CommandAction::Continue);
    // One row per live object, its columns under the header's.
    let object = inspection.live_objects.first().expect("the Box is live");
    let row = format!(
        "  #{:<6} {:<15} {:<7} ALIVE\n",
        object.id.bits(),
        "Box",
        object.strong
    );
    assert_eq!(out, format!("{panel}\n{}{row}", text("msg.bnr_arc_header")));
    let (_, filtered, _) = run(":arc Nothing", &mut session, &options, &interpreter);
    assert_eq!(filtered, format!("{panel}\n{}", text("msg.bnr_arc_header")));
}

#[test]
fn ir_and_cfg_print_their_header_and_listing() {
    let (mut session, options, interpreter) = session();
    let (action, out, _) = run(":ir PRINT 1", &mut session, &options, &interpreter);
    assert_eq!(action, CommandAction::Continue);
    assert!(out.starts_with(&text("msg.bnr_ir_header")));
    assert!(out.len() > text("msg.bnr_ir_header").len() + 1);
    let (_, out, _) = run(":cfg PRINT 1", &mut session, &options, &interpreter);
    assert!(
        out.starts_with(&format!("{}  block #", text("msg.bnr_cfg_header"))),
        "{out}"
    );
}

#[test]
fn bench_reports_its_statistics_or_its_error() {
    let (mut session, options, interpreter) = session();
    let (action, out, err) = run(":bench 2 * 3", &mut session, &options, &interpreter);
    assert_eq!((action, err.as_str()), (CommandAction::Continue, ""));
    let expected_start = bn_catalog::fill(
        "cli",
        "msg.bnr_bench_results",
        &[
            ("expr", &"2 * 3"),
            ("iterations", &"100"),
            ("min", &"\u{0}"),
            ("median", &""),
            ("mean", &""),
            ("alloc_delta", &""),
        ],
    );
    let prefix = expected_start.split('\u{0}').next().unwrap_or_default();
    assert!(out.starts_with(prefix), "{out}");
    let (_, _, err) = run(":bench", &mut session, &options, &interpreter);
    assert_eq!(err, text("msg.bnr_bench_missing_expr"));
    let (_, _, err) = run(":bench missing", &mut session, &options, &interpreter);
    assert!(err.contains("NAME_NOT_FOUND"), "{err}");
}

#[test]
fn doc_lists_members_or_reports_a_missing_symbol() {
    let (mut session, options, interpreter) = session();
    let (action, out, _) = run(":doc HOST.Exec", &mut session, &options, &interpreter);
    assert_eq!(action, CommandAction::Continue);
    assert!(
        out.lines().all(|line| line.starts_with("  ")) && !out.is_empty(),
        "{out}"
    );
    let (action, _, err) = run(":doc", &mut session, &options, &interpreter);
    assert_eq!(
        (action, err),
        (CommandAction::Failure, text("msg.bnr_doc_missing_symbol"))
    );
    let (action, _, err) = run(":doc NoSuchThing", &mut session, &options, &interpreter);
    assert_eq!(action, CommandAction::Failure);
    assert_eq!(
        err,
        format!(
            "{}\n",
            bn_catalog::fill(
                "cli",
                "msg.bnr_symbol_not_found",
                &[("symbol", &"NoSuchThing")]
            )
        )
    );
}

#[test]
fn export_writes_the_session_and_load_runs_a_file() {
    let (mut session, options, interpreter) = session();
    ok(&mut session, &options, "LET k AS INTEGER = 3\n");
    let directory = std::env::temp_dir().join(format!("bnr_commands_{}", std::process::id()));
    std::fs::create_dir_all(&directory).expect("directory");
    let exported = directory.join("session.bn");
    let path = exported.to_str().expect("utf-8 path");
    let (action, out, export_err) = run(
        &format!(":export {path}"),
        &mut session,
        &options,
        &interpreter,
    );
    assert_eq!(action, CommandAction::Continue, "{export_err}");
    assert_eq!(
        out,
        format!(
            "{}\n",
            bn_catalog::fill("cli", "msg.bnr_export_success", &[("path", &path)])
        )
    );
    assert!(
        std::fs::read_to_string(&exported)
            .expect("exported")
            .contains("LET k AS INTEGER = 3")
    );

    let script = directory.join("turn.bn");
    std::fs::write(&script, "PRINT k + 1\n").expect("write the turn");
    let (action, out, _) = run(
        &format!(":load {}", script.display()),
        &mut session,
        &options,
        &interpreter,
    );
    assert_eq!((action, out.as_str()), (CommandAction::Continue, "4\n"));
    std::fs::write(&script, "PRINT \"x\"\nPRINT nope\n").expect("write the turn");
    let (action, _, err) = run(
        &format!(":load {}", script.display()),
        &mut session,
        &options,
        &interpreter,
    );
    assert_eq!(action, CommandAction::Failure);
    assert!(err.contains("NAME_NOT_FOUND"), "{err}");
    std::fs::remove_dir_all(&directory).expect("clean up");

    let missing = directory.join("missing.bn");
    let (action, _, err) = run(
        &format!(":load {}", missing.display()),
        &mut session,
        &options,
        &interpreter,
    );
    assert_eq!(action, CommandAction::Failure);
    assert!(!err.is_empty());
    let (action, _, err) = run(
        &format!(":export {}", missing.display()),
        &mut session,
        &options,
        &interpreter,
    );
    assert_eq!(action, CommandAction::Failure);
    assert!(!err.is_empty());
    for (line, key) in [
        (":export", "msg.bnr_export_missing_path"),
        (":load", "msg.bnr_load_missing_path"),
    ] {
        let (action, _, err) = run(line, &mut session, &options, &interpreter);
        assert_eq!((action, err), (CommandAction::Failure, text(key)));
    }
}

#[test]
fn clear_writes_the_terminal_clear_sequence() {
    let (mut session, options, interpreter) = session();
    assert_eq!(
        run(":clear", &mut session, &options, &interpreter),
        (
            CommandAction::Continue,
            "\u{1b}[2J\u{1b}[H".to_owned(),
            String::new()
        )
    );
}

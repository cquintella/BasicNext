// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! A turn that used `HOST.Keyboard` gives the terminal back when it ends, not
//! only when the session does. The line editor holds the terminal in a mode of
//! its own between turns, so the session runs here without it: this program
//! starts itself again with a terminal as standard input.

#![cfg(unix)]
#![allow(
    clippy::expect_used,
    clippy::panic,
    unreachable_pub,
    reason = "integration test"
)]

#[path = "../../../tests/support/pty.rs"]
mod pty;

use std::fs::File;
use std::os::fd::AsFd as _;
use std::process::{Command, Stdio};

use bnr::session::{ExecutionOutcome, ReplSession};

const ON_A_TERMINAL: &str = "BNR_TEST_ON_A_TERMINAL";
const TEST: &str = "a_turn_gives_the_keyboard_back_when_it_ends";
/// Prints TRUE only when the turn took the keyboard: without a terminal, or
/// when its mode cannot change, the answer is an `Error`.
const READ_A_KEY: &str = "PRINT KB.KeyAvailable() IS BOOLEAN";

#[test]
fn a_turn_gives_the_keyboard_back_when_it_ends() {
    if std::env::var_os(ON_A_TERMINAL).is_some() {
        run_turns();
        return;
    }
    let (_master, slave) = pty::open_pair();
    let output = Command::new(std::env::current_exe().expect("this program"))
        .args(["--exact", TEST, "--nocapture"])
        .env(ON_A_TERMINAL, "1")
        .env_remove("BN_KEYBOARD_KITTY")
        .stdin(Stdio::from(slave))
        .output()
        .expect("run the turns on a terminal");
    assert!(
        output.status.success(),
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

fn run_turns() {
    let terminal = std::io::stdin().as_fd().try_clone_to_owned();
    let terminal = File::from(terminal.expect("clone standard input"));
    let mut interpreter = bn_interpret_driver::options::InterpreterOptions::default();
    let options =
        bn_cli::options::parse_options(["<repl>".to_owned()].into_iter(), &mut interpreter)
            .expect("parse options");
    let mut session = ReplSession::new(&options, &interpreter).expect("session");
    let mut turn = |source: &str| {
        assert!(pty::is_canonical_with_echo(&terminal), "before {source:?}");
        let outcome = session.execute(source, &options);
        assert!(
            pty::is_canonical_with_echo(&terminal),
            "{source:?} kept the keyboard: {outcome:?}"
        );
        outcome
    };
    let printed = |outcome: ExecutionOutcome| match outcome {
        ExecutionOutcome::Success { stdout, .. } => stdout,
        ExecutionOutcome::Failure { diagnostic, .. } => panic!("{diagnostic:?}"),
    };
    printed(turn("IMPORT HOST.Keyboard AS KB"));
    // The second turn takes the keyboard again.
    for _ in 0..2 {
        assert_eq!(printed(turn(READ_A_KEY)), "TRUE\n", "the turn read no key");
    }
    let ExecutionOutcome::Failure { stdout, diagnostic } =
        turn(&format!("{READ_A_KEY}\nPRINT 1 DIV 0"))
    else {
        panic!("a division by zero stops the turn");
    };
    assert_eq!(stdout, "TRUE\n", "the turn that stops read no key");
    let diagnostic = diagnostic.expect("a diagnostic");
    assert!(diagnostic.contains("DIVISION_BY_ZERO"), "{diagnostic}");
}

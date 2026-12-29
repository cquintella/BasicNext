// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! A task runs on the validated module of its program: starting one neither
//! copies nor validates the module again, and each still has its own state.

#![allow(
    clippy::expect_used,
    clippy::format_push_string,
    reason = "integration test"
)]

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use bn_frontend::frontend_session::FrontendSession;
use bn_frontend::lowering::lower_graph_validated;
use bn_frontend::module_graph::load_with_overlays;
use bn_frontend::semantic::analyze_modules;
use bn_interp::{HostEnv, execute_validated_with_host};
use bn_ir::{ValidatedModule, validate_module};

const TASKS: usize = 200;
/// Functions no one calls: they only make the module large.
const IDLE_FUNCTIONS: usize = 1_500;
/// The fastest of these runs is the least disturbed by the rest of the machine.
const RUNS: usize = 3;

fn program(idle: usize) -> String {
    let mut text = String::from(
        "CLASS State\n    PUBLIC STATIC hits AS INTEGER = 0\nEND CLASS\n\n\
         FUNCTION Hit() AS INTEGER\n    State.hits = State.hits + 1\n    RETURN State.hits\nEND FUNCTION\n\n",
    );
    for index in 0..idle {
        text.push_str(&format!(
            "FUNCTION Idle{index}(a AS INTEGER) AS INTEGER\n    IF a > {index} THEN\n        \
             RETURN a * 2 + {index}\n    END IF\n    RETURN a - 1\nEND FUNCTION\n\n"
        ));
    }
    text.push_str(&format!(
        "FUNCTION Done(ticket AS Task OR Error) AS INTEGER\n    IF ticket IS Error THEN\n        RETURN 0\n    END IF\n    \
         LET hit AS INTEGER OR Error = AWAIT(ticket, 60000)\n    IF hit IS Error THEN\n        RETURN 0\n    END IF\n    \
         RETURN hit\nEND FUNCTION\n\n\
         FUNCTION Start() AS VOID\n    LET sum AS INTEGER = 0\n    FOR n AS INTEGER = 1 TO {TASKS}\n        \
         sum = sum + Done(ASYNC Hit())\n    END FOR\n    \
         PRINT sum, State.hits\nEND FUNCTION\n"
    ));
    text
}

fn compile(source: String) -> ValidatedModule {
    let entry = PathBuf::from("/virtual/main.bn");
    let overlays = BTreeMap::from([(entry.clone(), source)]);
    let mut session = FrontendSession::default();
    let graph = load_with_overlays(&entry, &mut session, &overlays).expect("load the program");
    let models = analyze_modules(&graph).expect("analyze the program");
    lower_graph_validated(&graph, &models).expect("lower the program")
}

fn fastest(mut run: impl FnMut()) -> Duration {
    (0..RUNS)
        .map(|_| {
            let begun = Instant::now();
            run();
            begun.elapsed()
        })
        .min()
        .expect("some run")
}

/// Runs the program; every task counts from the start.
fn run(module: &ValidatedModule) {
    let host = HostEnv::sandbox(Vec::new());
    let mut output = Vec::new();
    let status = execute_validated_with_host(module, &mut [].as_slice(), &mut output, &host);
    assert_eq!(status.expect("the program runs"), 0, "the exit status");
    assert_eq!(
        String::from_utf8_lossy(&output),
        format!("{TASKS} 0\n"),
        "each task has its own STATIC fields"
    );
}

#[test]
fn tasks_share_the_validated_module() {
    let small = compile(program(0));
    let large = compile(program(IDLE_FUNCTIONS));
    let one_validation = fastest(|| {
        drop(validate_module(large.as_module().clone()).expect("a valid module"));
    });
    let small = fastest(|| run(&small));
    let large = fastest(|| run(&large));
    // One validation for each task would cost `TASKS` times this much.
    let most = small * 2 + one_validation * 20;
    assert!(
        large <= most,
        "{TASKS} tasks took {small:?} on a small module and {large:?} on a large one, \
         whose validation takes {one_validation:?}"
    );
}

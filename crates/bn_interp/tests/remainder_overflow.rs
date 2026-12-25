// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! `%` of the INT64 minimum by -1 is 0 on both interpreter loops: the one a
//! plain run takes and the one an observed run (events, profile, debugger)
//! takes. The quotient does not fit INT64, so a 64-bit remainder overflows.

#![allow(clippy::expect_used, reason = "integration test")]

use std::collections::BTreeMap;
use std::path::PathBuf;

use bn_frontend::frontend_session::FrontendSession;
use bn_frontend::lowering::lower_graph_validated;
use bn_frontend::module_graph::load_with_overlays;
use bn_frontend::semantic::analyze_modules;
use bn_interp::{HostEnv, execute_validated_with_host, execute_with_host_debug};

/// The operands are parameters, so no constant folding computes the result.
const PROGRAM: &str = "\
FUNCTION Rest(a AS INT64, b AS INT64) AS INT64
    RETURN a % b
END FUNCTION

FUNCTION Start() AS VOID
    LET least AS INT64 = -9223372036854775807 - 1
    PRINT Rest(least, -1), Rest(least, 3), Rest(-7, 3), Rest(-7, -3), Rest(7, -3)
END FUNCTION
";
const EXPECTED: &str = "0 1 2 2 1\n";

fn compile() -> bn_ir::ValidatedModule {
    let entry = PathBuf::from("/virtual/main.bn");
    let overlays = BTreeMap::from([(entry.clone(), PROGRAM.to_string())]);
    let mut session = FrontendSession::default();
    let graph = load_with_overlays(&entry, &mut session, &overlays).expect("load the program");
    let models = analyze_modules(&graph).expect("analyze the program");
    lower_graph_validated(&graph, &models).expect("lower the program")
}

#[test]
fn the_int64_minimum_modulo_minus_one_is_zero_on_every_path() {
    let module = compile();
    let host = HostEnv::sandbox(Vec::new());

    let mut plain = Vec::new();
    let status = execute_validated_with_host(&module, &mut [].as_slice(), &mut plain, &host);
    assert_eq!(status.expect("plain run"), 0);
    assert_eq!(String::from_utf8_lossy(&plain), EXPECTED);

    let mut observed = Vec::new();
    let mut steps = 0_usize;
    let mut hook = |_: &str, _: bn_source::Span| steps += 1;
    let status = execute_with_host_debug(
        module.as_module(),
        &mut [].as_slice(),
        &mut observed,
        &host,
        &mut hook,
    );
    assert_eq!(status.expect("observed run"), 0);
    assert!(steps > 0, "the debug hook saw no step");
    assert_eq!(String::from_utf8_lossy(&observed), EXPECTED);
}

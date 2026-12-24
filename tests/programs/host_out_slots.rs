// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! A compiled HOST call reserves its out-slot once, in the entry block of the
//! function, so a loop of calls keeps a flat stack and `bnc` matches
//! `bni`. Every HOST fixture's LLVM IR keeps fixed allocas in the entry block.

use super::support::{TestDir, bnc, bni, compile_native, run, workspace_root};
use std::fs;
use std::process::Command;
use std::time::Duration;

const PROCESS_TIMEOUT: Duration = Duration::from_secs(120);
/// Enough iterations to exhaust an 8 MiB stack at one slot per iteration: a slot
/// allocated inside a loop takes at least 16 bytes, so 524,288 are enough. More
/// only adds time: on Linux each `HOST.NumProcs` reads the limits of the system.
const ITERATIONS: u32 = 600_000;
/// The interpreter keeps no native slot per call, so the same program with
/// fewer iterations checks that both backends compute the same result without
/// a debug `bni` taking minutes on a slow host.
const INTERPRETED_ITERATIONS: u32 = 30_000;

const LOOP_PROGRAM: &str = "FUNCTION Start() AS VOID
    LET i AS INTEGER = 0
    LET hits AS INTEGER = 0
    WHILE i < __ITERATIONS__
        LET has AS BOOLEAN OR Error = HOST.Env.Has(\"BN_OUT_SLOT_PROBE\")
        IF has IS BOOLEAN THEN
            IF has THEN
                hits += 1
            END IF
        END IF
        LET value AS STRING OR Error = HOST.Env.Get(\"BN_OUT_SLOT_PROBE\")
        IF value IS STRING THEN
            hits += 1
        END IF
        LET procs AS INTEGER OR Error = HOST.NumProcs()
        IF procs IS INTEGER THEN
            hits += 1
        END IF
        i += 1
    END WHILE
    PRINT \"DONE\", hits
END FUNCTION
";

/// Allocas after the first terminator of a function are outside its entry block.
fn allocas_outside_entry_block(ir: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut function: Option<&str> = None;
    let mut entry_closed = false;
    for line in ir.lines() {
        if line.starts_with("define ") {
            function = Some(line);
            entry_closed = false;
            continue;
        }
        if line.starts_with('}') {
            function = None;
            continue;
        }
        let Some(header) = function else { continue };
        let instruction = line.trim_start();
        let body = instruction
            .split_once(" = ")
            .map_or(instruction, |(_, rest)| rest);
        if entry_closed && body.starts_with("alloca ") {
            found.push(format!("{header}: {instruction}"));
        }
        if ["br ", "ret ", "switch ", "unreachable", "resume "]
            .iter()
            .any(|terminator| body.starts_with(terminator))
            || body == "ret void"
        {
            entry_closed = true;
        }
    }
    found
}

#[test]
fn a_compiled_loop_of_host_calls_keeps_a_flat_stack_on_both_backends() {
    let directory = TestDir::new("host-out-slot-loop").expect("directory");
    let write_loop = |name: &str, iterations: u32| {
        let path = directory.join(name);
        fs::write(
            &path,
            LOOP_PROGRAM.replace("__ITERATIONS__", &iterations.to_string()),
        )
        .expect("source");
        path
    };
    let interpreted_source = write_loop("interpreted.bn", INTERPRETED_ITERATIONS);
    let source = write_loop("loop.bn", ITERATIONS);
    let interpreted_expected = format!("DONE {}\n", u64::from(INTERPRETED_ITERATIONS) * 3);
    let expected = format!("DONE {}\n", u64::from(ITERATIONS) * 3);
    let interpreted = run(
        bni()
            .arg("run")
            .arg(&interpreted_source)
            .env("BN_OUT_SLOT_PROBE", "1"),
        None,
        PROCESS_TIMEOUT,
    )
    .expect("run bni");
    assert!(
        interpreted.status.success(),
        "{}",
        String::from_utf8_lossy(&interpreted.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&interpreted.stdout),
        interpreted_expected
    );
    let artifact = compile_native(&source, &directory);
    let compiled = run(
        Command::new(&artifact).env("BN_OUT_SLOT_PROBE", "1"),
        None,
        PROCESS_TIMEOUT,
    )
    .expect("run artifact");
    assert!(
        compiled.status.success(),
        "compiled HOST loop crashed (out-slot alloca inside the loop): {:?}\n{}",
        compiled.status,
        String::from_utf8_lossy(&compiled.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&compiled.stdout), expected);
}

#[test]
fn every_host_fixture_keeps_fixed_allocas_in_the_entry_block() {
    let fixtures = workspace_root().join("tests/host");
    let mut sources = fs::read_dir(&fixtures)
        .expect("tests/host")
        .map(|entry| entry.expect("entry").path())
        .filter(|path| path.extension().is_some_and(|extension| extension == "bn"))
        .collect::<Vec<_>>();
    sources.sort();
    assert!(!sources.is_empty(), "no HOST fixtures");
    let mut violations = Vec::new();
    for source in &sources {
        let output = run(
            bnc().args(["--emit", "llvm"]).arg(source),
            None,
            PROCESS_TIMEOUT,
        )
        .expect("run bnc --emit llvm");
        if !output.status.success() {
            continue;
        }
        for violation in allocas_outside_entry_block(&String::from_utf8_lossy(&output.stdout)) {
            violations.push(format!("{}: {violation}", source.display()));
        }
    }
    assert!(
        violations.is_empty(),
        "allocas outside the entry block:\n{}",
        violations.join("\n")
    );
}

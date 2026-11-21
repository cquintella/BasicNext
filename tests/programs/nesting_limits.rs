// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Input that is deep or long is a diagnostic or a result, never a stack
//! overflow. Nesting of source text (parentheses, brackets, blocks) is
//! limited to `bn_limits::source::NESTING_DEPTH` levels and reported as
//! `NESTING_TOO_DEEP`; a long chain of binary operators is not nesting and
//! has no limit of its own.

use super::support::{TestDir, bnc, bni, run};
use std::fmt::Write as _;
use std::fs;
use std::path::Path;
use std::process::Command;
use std::time::Duration;

const LIMIT: usize = bn_limits::source::NESTING_DEPTH;
const NESTING_CODE: &str = "NESTING_TOO_DEEP";
const CHAIN_TERMS: usize = 100_000;
const TIMEOUT: Duration = Duration::from_secs(300);
/// The exit status of a process that a signal ended (an abort on stack
/// overflow) is not a code; a diagnostic exits with a code.
const NO_EXIT_CODE: Option<i32> = None;

fn parenthesized(depth: usize) -> String {
    format!(
        "FUNCTION Start() AS INTEGER\n    PRINT {}1{}\n    RETURN 0\nEND FUNCTION\n",
        "(".repeat(depth),
        ")".repeat(depth)
    )
}

/// `depth` nested `IF` blocks: the function body is level one.
fn nested_blocks(depth: usize) -> String {
    let mut text = String::from("FUNCTION Start() AS INTEGER\n");
    for _ in 1..depth {
        text.push_str("IF TRUE THEN\n");
    }
    text.push_str("PRINT 1\n");
    for _ in 1..depth {
        text.push_str("END IF\n");
    }
    text.push_str("RETURN 0\nEND FUNCTION\n");
    text
}

/// Blocks and parentheses together count as one nesting depth.
fn mixed(blocks: usize, parentheses: usize) -> String {
    let mut text = String::from("FUNCTION Start() AS INTEGER\n");
    for _ in 1..blocks {
        text.push_str("IF TRUE THEN\n");
    }
    let _ = writeln!(
        text,
        "PRINT {}1{}",
        "(".repeat(parentheses),
        ")".repeat(parentheses)
    );
    for _ in 1..blocks {
        text.push_str("END IF\n");
    }
    text.push_str("RETURN 0\nEND FUNCTION\n");
    text
}

fn chain(terms: usize) -> String {
    format!(
        "FUNCTION Start() AS INTEGER\n    PRINT 1{}\n    RETURN 0\nEND FUNCTION\n",
        " + 1".repeat(terms - 1)
    )
}

fn write(directory: &TestDir, name: &str, text: &str) -> std::path::PathBuf {
    let path = directory.join(name);
    fs::write(&path, text).expect("write program");
    path
}

fn check(path: &Path) -> super::support::ProcessOutput {
    run(bni().arg("check").arg(path), None, TIMEOUT).expect("run bni check")
}

fn assert_accepted(path: &Path) {
    let output = check(path);
    assert!(
        output.status.success(),
        "{} must pass `bni check`: {}",
        path.display(),
        String::from_utf8_lossy(&output.stderr)
    );
}

fn assert_too_deep(mut output: super::support::ProcessOutput, what: &str) {
    output.accept_expected_status();
    assert_ne!(
        output.status.code(),
        NO_EXIT_CODE,
        "{what}: the process was killed by a signal (stack overflow?)"
    );
    assert!(!output.status.success(), "{what} must be refused");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains(NESTING_CODE),
        "{what} must report {NESTING_CODE}: {stderr}"
    );
}

#[test]
fn nesting_at_the_limit_is_accepted() {
    let directory = TestDir::new("nesting-at-limit").expect("directory");
    // Inside `Start` a `PRINT` argument sits one level below the body.
    assert_accepted(&write(&directory, "parens.bn", &parenthesized(LIMIT - 1)));
    assert_accepted(&write(&directory, "blocks.bn", &nested_blocks(LIMIT)));
    assert_accepted(&write(
        &directory,
        "mixed.bn",
        &mixed(LIMIT / 2, LIMIT / 2 - 1),
    ));
}

#[test]
fn nesting_past_the_limit_is_a_diagnostic_on_both_backends() {
    let directory = TestDir::new("nesting-past-limit").expect("directory");
    let cases = [
        ("parens.bn", parenthesized(LIMIT + 1)),
        ("blocks.bn", nested_blocks(LIMIT + 1)),
        ("mixed.bn", mixed(LIMIT / 2 + 1, LIMIT / 2 + 1)),
        // Far past the limit, where the parser used to overflow its stack.
        ("deep-parens.bn", parenthesized(20_000)),
        ("deep-blocks.bn", nested_blocks(20_000)),
    ];
    for (name, text) in cases {
        let path = write(&directory, name, &text);
        assert_too_deep(check(&path), &format!("bni check {name}"));
        let artifact = directory.join(format!("{name}.out"));
        let built = run(bnc().arg(&path).arg("-o").arg(&artifact), None, TIMEOUT).expect("run bnc");
        assert_too_deep(built, &format!("bnc {name}"));
    }
}

#[test]
fn a_long_operator_chain_is_not_nesting_and_runs_on_both_backends() {
    let directory = TestDir::new("operator-chain").expect("directory");
    let path = write(&directory, "chain.bn", &chain(CHAIN_TERMS));
    let expected = format!("{CHAIN_TERMS}\n");
    assert_accepted(&path);
    let interpreted = run(bni().arg("run").arg(&path), None, TIMEOUT).expect("run bni");
    assert!(
        interpreted.status.success(),
        "bni run: {}",
        String::from_utf8_lossy(&interpreted.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&interpreted.stdout), expected);
    let artifact = directory.join("chain.out");
    let built = run(bnc().arg(&path).arg("-o").arg(&artifact), None, TIMEOUT).expect("run bnc");
    assert!(
        built.status.success(),
        "bnc: {}",
        String::from_utf8_lossy(&built.stderr)
    );
    let compiled = run(&mut Command::new(&artifact), None, TIMEOUT).expect("run artifact");
    assert_eq!(String::from_utf8_lossy(&compiled.stdout), expected);
}

#[test]
fn a_long_postfix_chain_does_not_overflow_the_stack() {
    let directory = TestDir::new("postfix-chain").expect("directory");
    let cast_chain = format!(
        "FUNCTION Start() AS INTEGER\n    PRINT 1{}\n    RETURN 0\nEND FUNCTION\n",
        " AS INT32".repeat(50_000)
    );
    let cast_path = write(&directory, "cast-chain.bn", &cast_chain);
    assert_accepted(&cast_path);

    let member_chain = format!(
        "CLASS Node\n    PUBLIC FIELD next AS Node\nEND CLASS\nFUNCTION Start() AS INTEGER\n    LET n AS Node = NEW Node()\n    PRINT n{}\n    RETURN 0\nEND FUNCTION\n",
        ".next".repeat(50_000)
    );
    let member_path = write(&directory, "member-chain.bn", &member_chain);
    let mut output = check(&member_path);
    output.accept_expected_status();
    assert_ne!(
        output.status.code(),
        NO_EXIT_CODE,
        "member postfix chain must not overflow the stack"
    );
}

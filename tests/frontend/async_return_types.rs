// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! The result `T` of an `ASYNC FUNCTION` (`T OR Error`) is one of the
//! primitive scalar MVP set: `VOID`, `INTEGER` (`INT32`), `FLOAT`
//! (`FLOAT64`), `STRING`, `BOOLEAN`. Any other result, a native library
//! handle included, is `ASYNC_RETURN_TYPE` before execution on every
//! backend; no backend panics on it.

use std::fs;
use std::time::Duration;

use super::support::{TestDir, bnc, bni, run, workspace_root};

const TOOL_TIMEOUT: Duration = Duration::from_secs(60);
const DIAGNOSTIC: &str = "ASYNC_RETURN_TYPE";

/// A program with `ASYNC FUNCTION W() AS <result>` whose body returns `body`.
fn program(prelude: &str, result: &str, body: &str) -> String {
    format!(
        "{prelude}\nASYNC FUNCTION W() AS {result}\n{body}\nEND FUNCTION\n\
FUNCTION Start() AS VOID\n    LET t AS Task OR Error = ASYNC W()\n    \
IF t IS Error THEN\n        PRINT \"submit failed\"\n    END IF\n    PRINT \"ok\"\nEND FUNCTION\n"
    )
}

/// A directory holding `main.bn` and the `BNAbiShapes` native library.
fn directory_with(name: &str, source: &str) -> TestDir {
    let directory = TestDir::new(name).expect("create test directory");
    let library = directory.join("modules/bn");
    fs::create_dir_all(&library).expect("create modules/bn");
    let fixtures = workspace_root().join("libraries/bn_distribution/fixtures");
    fs::copy(
        fixtures.join("BNAbiShapes.bn"),
        library.join("BNAbiShapes.bn"),
    )
    .expect("copy BNAbiShapes.bn");
    fs::copy(
        fixtures.join("abi_shapes.binding"),
        library.join("BNAbiShapes.binding"),
    )
    .expect("copy BNAbiShapes.binding");
    fs::write(directory.join("main.bn"), source).expect("write main.bn");
    directory
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

#[test]
fn async_native_handle_result_rejected_on_every_backend() {
    let cases = [
        (
            "native-handle",
            program(
                "IMPORT BNAbiShapes AS S",
                "S.Counter OR Error",
                "    RETURN NEW S.Counter(12)",
            ),
        ),
        (
            "class",
            program(
                "CLASS Box\n    PUBLIC FUNCTION CONSTRUCTOR()\n    END FUNCTION\nEND CLASS",
                "Box OR Error",
                "    RETURN NEW Box()",
            ),
        ),
        (
            "struct",
            program(
                "STRUCT Point\n    X AS INTEGER = 0\nEND STRUCT",
                "Point OR Error",
                "    LET p AS Point\n    PRINT p.X\n    RETURN p",
            ),
        ),
        (
            "int64",
            program("", "INT64 OR Error", "    LET x AS INT64 = 1\n    RETURN x"),
        ),
        (
            "float32",
            program(
                "",
                "FLOAT32 OR Error",
                "    LET x AS FLOAT32 = 1.5\n    RETURN x",
            ),
        ),
        (
            "task",
            program(
                "ASYNC FUNCTION Inner() AS VOID\nEND FUNCTION",
                "Task OR Error",
                "    RETURN ASYNC Inner()",
            ),
        ),
    ];
    for (name, source) in cases {
        let directory = directory_with(name, &source);
        let entry = directory.join("main.bn");

        let checked = run(
            bni().arg("check").arg(&entry).current_dir(directory.path()),
            None,
            TOOL_TIMEOUT,
        )
        .expect("run bni check");
        let stderr = text(&checked.stderr);
        assert!(!checked.status.success(), "{name}: bni check accepted it");
        assert!(stderr.contains(DIAGNOSTIC), "{name}: bni check: {stderr}");

        let ran = run(
            bni().arg("run").arg(&entry).current_dir(directory.path()),
            None,
            TOOL_TIMEOUT,
        )
        .expect("run bni run");
        let stderr = text(&ran.stderr);
        assert!(ran.stdout.is_empty(), "{name}: bni ran it");
        assert!(stderr.contains(DIAGNOSTIC), "{name}: bni run: {stderr}");

        let artifact = directory.join(format!("program{}", std::env::consts::EXE_SUFFIX));
        let compiled = run(
            bnc()
                .arg(&entry)
                .arg("-o")
                .arg(&artifact)
                .current_dir(directory.path()),
            None,
            TOOL_TIMEOUT,
        )
        .expect("run bnc");
        let stderr = text(&compiled.stderr);
        assert!(!compiled.status.success(), "{name}: bnc compiled it");
        assert!(
            !stderr.contains("panicked"),
            "{name}: bnc panicked: {stderr}"
        );
        assert!(stderr.contains(DIAGNOSTIC), "{name}: bnc: {stderr}");
        assert!(!artifact.exists(), "{name}: bnc wrote a program");
    }
}

#[test]
fn async_scalar_results_are_accepted_on_every_backend() {
    let cases = [
        ("void", "VOID", "    LET unused AS INTEGER = 0"),
        (
            "void-or-error",
            "VOID OR Error",
            "    LET unused AS INTEGER = 0",
        ),
        ("integer", "INTEGER OR Error", "    RETURN 1"),
        ("int32", "INT32 OR Error", "    RETURN 1"),
        ("float", "FLOAT OR Error", "    RETURN 1.5"),
        ("float64", "FLOAT64 OR Error", "    RETURN 1.5"),
        ("string", "STRING OR Error", "    RETURN \"s\""),
        ("boolean", "BOOLEAN OR Error", "    RETURN TRUE"),
    ];
    for (name, result, body) in cases {
        let directory = directory_with(name, &program("", result, body));
        let entry = directory.join("main.bn");

        let ran = run(
            bni().arg("run").arg(&entry).current_dir(directory.path()),
            None,
            TOOL_TIMEOUT,
        )
        .expect("run bni run");
        assert!(ran.status.success(), "{name}: bni: {}", text(&ran.stderr));
        assert!(text(&ran.stdout).ends_with("ok\n"), "{name}: bni output");

        let artifact = directory.join(format!("program{}", std::env::consts::EXE_SUFFIX));
        let compiled = run(
            bnc()
                .arg(&entry)
                .arg("-o")
                .arg(&artifact)
                .current_dir(directory.path()),
            None,
            TOOL_TIMEOUT,
        )
        .expect("run bnc");
        assert!(
            compiled.status.success(),
            "{name}: bnc: {}",
            text(&compiled.stderr)
        );
        let native = run(
            &mut std::process::Command::new(&artifact),
            None,
            TOOL_TIMEOUT,
        )
        .expect("run the program");
        assert!(native.status.success(), "{name}: native run failed");
        assert!(
            text(&native.stdout).ends_with("ok\n"),
            "{name}: native output"
        );
    }
}

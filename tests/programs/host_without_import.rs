// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! `HOST` with or without `IMPORT`, and `HOST.Args` / `HOST.Env` reads only
//! in the body of `Start` (language/0.7/0.7.md, "Host capabilities"): a
//! capability is reached as `HOST.<capability>` with no import, an alias
//! names the same capability, availability and policy follow use, and `bnc`
//! links what the program uses.

use super::support::{ProcessOutput, TestDir, bnc, bni, run};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

const TIMEOUT: Duration = Duration::from_secs(60);
/// `HOST.FileSystem.POLICY_DENIED` (host.md, "File system").
const POLICY_DENIED: &str = "9";

/// `Clock`, `Random`, `Env` and `FileSystem` reached through `HOST.` alone.
const QUALIFIED: &str = "FUNCTION Start() AS VOID
    HOST.Random.Seed(7)
    LET unit AS FLOAT = HOST.Random.Random()
    PRINT unit >= 0.0 AND unit < 1.0
    PRINT HOST.Clock.Timer() >= 0
    PRINT HOST.Env.Has(\"BN_HOST_WITHOUT_IMPORT\")
    PRINT HOST.FileSystem.IsDirectory(\".\")
END FUNCTION
";

/// The same program through aliases.
const ALIASED: &str = "IMPORT HOST.Random AS R
IMPORT HOST.Clock AS Clock
IMPORT HOST.Env AS Env
IMPORT HOST.FileSystem AS FS

FUNCTION Start() AS VOID
    R.Seed(7)
    LET unit AS FLOAT = R.Random()
    PRINT unit >= 0.0 AND unit < 1.0
    PRINT Clock.Timer() >= 0
    PRINT Env.Has(\"BN_HOST_WITHOUT_IMPORT\")
    PRINT FS.IsDirectory(\".\")
END FUNCTION
";

const EXPECTED: &str = "TRUE\nTRUE\nTRUE\nTRUE\n";

/// One filesystem read with no import, printing its code under a policy.
const DENIED_READ: &str = "FUNCTION Start() AS VOID
    LET found AS BOOLEAN OR Error = HOST.FileSystem.IsDirectory(\".\")
    IF found IS Error THEN
        PRINT found.Code
    ELSE
        PRINT found
    END IF
END FUNCTION
";

fn source(directory: &TestDir, name: &str, text: &str) -> PathBuf {
    let path = directory.join(name);
    fs::write(&path, text).expect("write source");
    path
}

/// The environment every run gets: a set variable and, with `deny`, a HOST
/// configuration that denies the filesystem.
fn environment(command: &mut Command, directory: &TestDir, deny: bool) {
    command
        .current_dir(directory.path())
        .env("BN_HOST_WITHOUT_IMPORT", "1")
        .env_remove("BN_HOST_CONFIG");
    if deny {
        let config = directory.join("bnconfig.toml");
        fs::write(&config, "[host.filesystem]\nmode = \"deny\"\n").expect("write policy");
        command.env("BN_HOST_CONFIG", config);
    }
}

fn stdout(output: &ProcessOutput, context: &str) -> String {
    assert!(
        output.status.success() && !output.timed_out,
        "{context}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn interpreted(directory: &TestDir, path: &Path, deny: bool) -> String {
    let mut command = bni();
    command.arg("run").arg(path);
    environment(&mut command, directory, deny);
    let output = run(&mut command, None, TIMEOUT).expect("run bni");
    stdout(&output, &format!("bni {}", path.display()))
}

fn compiled(directory: &TestDir, path: &Path, deny: bool) -> String {
    let artifact = directory.join(format!(
        "{}{}",
        path.file_stem()
            .and_then(|stem| stem.to_str())
            .expect("stem"),
        std::env::consts::EXE_SUFFIX
    ));
    let built = bnc()
        .arg(path)
        .arg("-o")
        .arg(&artifact)
        .output()
        .expect("run bnc");
    assert!(
        built.status.success(),
        "bnc {}: {}",
        path.display(),
        String::from_utf8_lossy(&built.stderr)
    );
    let mut command = Command::new(&artifact);
    environment(&mut command, directory, deny);
    let output = run(&mut command, None, TIMEOUT).expect("run artifact");
    stdout(&output, &format!("bnc {}", path.display()))
}

#[test]
fn a_capability_runs_without_an_import_on_both_backends() {
    let directory = TestDir::new("host-without-import").expect("directory");
    let path = source(&directory, "qualified.bn", QUALIFIED);
    assert_eq!(interpreted(&directory, &path, false), EXPECTED);
    assert_eq!(compiled(&directory, &path, false), EXPECTED);
}

#[test]
fn an_aliased_import_runs_the_same() {
    let directory = TestDir::new("host-aliased-import").expect("directory");
    let path = source(&directory, "aliased.bn", ALIASED);
    assert_eq!(interpreted(&directory, &path, false), EXPECTED);
    assert_eq!(compiled(&directory, &path, false), EXPECTED);
}

#[test]
fn a_policy_denies_a_capability_used_without_an_import() {
    let directory = TestDir::new("host-denied-without-import").expect("directory");
    let path = source(&directory, "denied.bn", DENIED_READ);
    let expected = format!("{POLICY_DENIED}\n");
    assert_eq!(interpreted(&directory, &path, true), expected);
    assert_eq!(compiled(&directory, &path, true), expected);
    // A directory of its own: the policy file above stays in this one.
    let open = TestDir::new("host-allowed-without-import").expect("directory");
    let path = source(&open, "allowed.bn", DENIED_READ);
    assert_eq!(interpreted(&open, &path, false), "TRUE\n");
}

/// `bni run --no-filesystem`: a host without the filesystem.
fn without_filesystem(directory: &TestDir, path: &Path) -> ProcessOutput {
    let mut command = bni();
    command.arg("run").arg("--no-filesystem").arg(path);
    environment(&mut command, directory, false);
    run(&mut command, None, TIMEOUT).expect("run bni")
}

#[test]
fn availability_follows_use_not_import() {
    let directory = TestDir::new("host-availability-use").expect("directory");
    let unused = source(
        &directory,
        "unused.bn",
        "IMPORT HOST.FileSystem AS FS\n\nFUNCTION Start() AS VOID\n    PRINT 1\nEND FUNCTION\n",
    );
    let output = without_filesystem(&directory, &unused);
    assert_eq!(stdout(&output, "unused import"), "1\n");
    let used = source(&directory, "used.bn", DENIED_READ);
    let output = without_filesystem(&directory, &used);
    assert!(
        !output.status.success(),
        "a used filesystem must be refused"
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("HOST_CAPABILITY_UNAVAILABLE"), "{stderr}");
    assert!(output.stdout.is_empty(), "nothing runs before Start");
}

#[test]
fn a_native_handle_base_needs_no_import() {
    let directory = TestDir::new("host-native-handle").expect("directory");
    let path = source(
        &directory,
        "handle.bn",
        "CLASS Handle EXTENDS HOST.NativeHandle\nEND CLASS\n\nFUNCTION Start() AS VOID\n    PRINT 1\nEND FUNCTION\n",
    );
    let output = run(bni().arg("check").arg(&path), None, TIMEOUT).expect("run bni check");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

/// `bni check` of `text`: the diagnostic code it reports, or `None`.
fn checked(directory: &TestDir, name: &str, text: &str) -> Option<String> {
    let path = source(directory, name, text);
    let output = run(bni().arg("check").arg(&path), None, TIMEOUT).expect("run bni check");
    if output.status.success() {
        return None;
    }
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    let code = stderr
        .lines()
        .find_map(|line| {
            let open = line.find("error[")?;
            let rest = &line[open + "error[".len()..];
            rest.find(']').map(|close| rest[..close].to_owned())
        })
        .unwrap_or_else(|| panic!("no error code in:\n{stderr}"));
    Some(code)
}

#[test]
fn args_and_env_reads_outside_start_are_refused() {
    let directory = TestDir::new("host-start-scope").expect("directory");
    let refused = [
        (
            "args_in_helper",
            "FUNCTION First() AS STRING\n    RETURN HOST.Args[0]\nEND FUNCTION\n\nFUNCTION Start() AS VOID\n    PRINT First()\nEND FUNCTION\n",
        ),
        (
            "args_length_in_helper",
            "FUNCTION Count() AS INTEGER\n    RETURN LEN(HOST.Args)\nEND FUNCTION\n\nFUNCTION Start() AS VOID\n    PRINT Count()\nEND FUNCTION\n",
        ),
        (
            "env_in_helper",
            "FUNCTION Home() AS BOOLEAN OR Error\n    RETURN HOST.Env.Has(\"HOME\")\nEND FUNCTION\n\nFUNCTION Start() AS VOID\n    PRINT Home()\nEND FUNCTION\n",
        ),
        (
            "env_alias_in_helper",
            "IMPORT HOST.Env AS Env\n\nFUNCTION Home() AS STRING OR Error\n    RETURN Env.Get(\"HOME\")\nEND FUNCTION\n\nFUNCTION Start() AS VOID\n    PRINT Home()\nEND FUNCTION\n",
        ),
        (
            "args_in_method",
            "CLASS Reader\n    PUBLIC FUNCTION First() AS STRING\n        RETURN HOST.Args[0]\n    END FUNCTION\nEND CLASS\n\nFUNCTION Start() AS VOID\n    LET reader AS Reader = NEW Reader()\n    PRINT reader.First()\nEND FUNCTION\n",
        ),
    ];
    for (name, text) in refused {
        let filename = format!("{name}.bn");
        assert_eq!(
            checked(&directory, &filename, text).as_deref(),
            Some("HOST_START_SCOPE"),
            "{name}"
        );
        let mut output = run(
            bnc()
                .arg(directory.join(filename))
                .arg("-o")
                .arg(directory.join(format!("{name}{}", std::env::consts::EXE_SUFFIX))),
            None,
            TIMEOUT,
        )
        .expect("run bnc");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            !output.status.success() && !output.timed_out,
            "{name}: {stderr}"
        );
        assert!(
            stderr.contains("error[HOST_START_SCOPE]"),
            "{name}: {stderr}"
        );
        output.accept_expected_status();
    }
    let accepted = [
        (
            "reads_in_start",
            "IMPORT HOST.Env AS Env\n\nFUNCTION Start() AS VOID\n    PRINT LEN(HOST.Args), HOST.Args[0]\n    PRINT HOST.Env.Has(\"HOME\"), Env.Get(\"HOME\")\n    IF TRUE THEN\n        PRINT LEN(HOST.Args)\n    END IF\nEND FUNCTION\n",
        ),
        (
            "env_constant_in_helper",
            "IMPORT HOST.Env AS Env\n\nFUNCTION Unset(code AS INTEGER) AS BOOLEAN\n    RETURN code = Env.NOT_SET OR code = HOST.Env.INVALID_NAME\nEND FUNCTION\n\nFUNCTION Start() AS VOID\n    PRINT Unset(1)\nEND FUNCTION\n",
        ),
    ];
    for (name, text) in accepted {
        assert_eq!(
            checked(&directory, &format!("{name}.bn"), text),
            None,
            "{name}"
        );
    }
}

/// One `bni eval --session` exchange: the answer line of each request.
fn session(requests: &[&str]) -> Vec<serde_json::Value> {
    let mut input = requests.join("\n");
    input.push('\n');
    let output = run(
        bni().args(["eval", "--session", "--format", "json"]),
        Some(input.as_bytes()),
        TIMEOUT,
    )
    .expect("run bni eval --session");
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(|line| serde_json::from_str(line).expect("JSON answer"))
        .collect()
}

#[test]
fn a_session_turn_counts_as_the_body_of_start() {
    let answers = session(&[
        r#"{"action":"submit","source":"PRINT LEN(HOST.Args) >= 0, HOST.Env.Has(\"HOME\") IS BOOLEAN"}"#,
        r#"{"action":"submit","source":"FUNCTION Count() AS INTEGER\n    RETURN LEN(HOST.Args)\nEND FUNCTION"}"#,
    ]);
    assert_eq!(answers.len(), 2, "{answers:?}");
    assert_eq!(answers[0]["ok"], true, "{}", answers[0]);
    assert_eq!(answers[0]["stdout"], "TRUE TRUE\n", "{}", answers[0]);
    assert_eq!(answers[1]["ok"], false, "{}", answers[1]);
    assert_eq!(
        answers[1]["diagnostics"][0]["code"], "HOST_START_SCOPE",
        "{}",
        answers[1]
    );
}

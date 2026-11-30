//! Configuration registry write conformance in both backends.

use std::{fs, path::Path, process::Command, sync::Barrier, thread, time::Duration};

use crate::support::{TestDir, bnc, bni, compile_native, run, workspace_root};

const CONFIG: &str = "# operator comment\n[host.env]\nmode = 'deny' # keep restriction\n";
const WRITE: &str = "[host.registry]\nwrite = true\n";
const DEADLINE: Duration = Duration::from_secs(20);

fn assert_set(command: &mut Command, key: &str, value: &str, expected: &[u8]) {
    let output = run(command.arg(key).arg(value), None, DEADLINE).expect("run registry writer");
    assert_eq!(
        output.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        output.stdout, expected,
        "registry writer result for {key:?}"
    );
}

fn interpreted(source: &Path) -> Command {
    let mut command = bni();
    command.arg("run").arg(source).arg("--");
    command
}

#[test]
fn host_config_registry_set_requires_explicit_selection_and_write_permission() {
    let directory = TestDir::new("registry-permissions").expect("create directory");
    let source = workspace_root().join("tests/host/config_registry_set.bn");
    let artifact = compile_native(&source, &directory);
    let config = directory.join("bnconfig.toml");
    let enabled = format!("{CONFIG}{WRITE}");
    let disabled = format!("{CONFIG}[host.registry]\nwrite = false\n");
    let read_only = format!("{enabled}[host.filesystem]\nmode = 'read-only'\n");
    for (explicit, original) in [
        (true, CONFIG),
        (true, &disabled),
        (true, &read_only),
        (false, &enabled),
    ] {
        fs::write(&config, original).expect("write registry policy");
        for mut command in [interpreted(&source), Command::new(&artifact)] {
            command.current_dir(directory.path());
            if explicit {
                command.env("BN_HOST_CONFIG", &config);
            } else {
                command.env_remove("BN_HOST_CONFIG");
            }
            assert_set(&mut command, "key", "value", b"denied\n");
            assert_eq!(
                fs::read_to_string(&config).expect("read registry"),
                original
            );
        }
    }

    let sandbox = directory.join(format!("sandbox{}", std::env::consts::EXE_SUFFIX));
    let built = run(
        bnc().arg("--sandbox").arg(&source).arg("-o").arg(&sandbox),
        None,
        DEADLINE,
    )
    .expect("compile sandboxed writer");
    assert!(
        built.status.success(),
        "{}",
        String::from_utf8_lossy(&built.stderr)
    );
    let mut restricted = bni();
    restricted
        .args(["run", "--no-filesystem"])
        .arg(&source)
        .arg("--");
    for mut command in [restricted, Command::new(&sandbox)] {
        assert_set(
            command.env("BN_HOST_CONFIG", &config),
            "key",
            "value",
            b"denied\n",
        );
        assert_eq!(fs::read_to_string(&config).expect("read registry"), enabled);
    }
    for mut command in [interpreted(&source), Command::new(&artifact)] {
        assert_set(
            command.env("BN_HOST_CONFIG", &config),
            "",
            "value",
            b"invalid key\n",
        );
        assert_eq!(fs::read_to_string(&config).expect("read registry"), enabled);
    }
}

#[test]
fn host_config_registry_set_keeps_concurrent_updates_and_host_settings() {
    let directory = TestDir::new("registry-concurrent-writers").expect("create directory");
    let source = workspace_root().join("tests/host/config_registry_set.bn");
    let artifact = compile_native(&source, &directory);
    let config = directory.join("selected.toml");
    let original = format!("{CONFIG}{WRITE}\n[registry]\nexisting = 'original' # keep value\n");
    fs::write(&config, &original).expect("write registry policy");

    let start = Barrier::new(2);
    thread::scope(|scope| {
        scope.spawn(|| {
            start.wait();
            assert_set(
                interpreted(&source).env("BN_HOST_CONFIG", &config),
                "first.key",
                "one",
                b"one\n",
            );
        });
        scope.spawn(|| {
            start.wait();
            assert_set(
                Command::new(&artifact).env("BN_HOST_CONFIG", &config),
                "second.key",
                "two",
                b"two\n",
            );
        });
    });

    let committed = fs::read_to_string(&config).expect("read committed registry");
    assert!(committed.contains(&original), "{committed}");
    for (key, expected) in [("first.key", &b"one\n"[..]), ("second.key", &b"two\n"[..])] {
        for mut command in [interpreted(&source), Command::new(&artifact)] {
            let output = run(
                command.arg(key).env("BN_HOST_CONFIG", &config),
                None,
                DEADLINE,
            )
            .expect("read the committed key in another process");
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
            assert_eq!(output.stdout, expected);
        }
    }
    for (value, mut command) in [
        ("interpreter", interpreted(&source)),
        ("native", Command::new(&artifact)),
    ] {
        let expected = format!("{value}\n");
        assert_set(
            command.env("BN_HOST_CONFIG", &config),
            "existing",
            value,
            expected.as_bytes(),
        );
        let updated = fs::read_to_string(&config).expect("read replacement");
        assert!(updated.contains(CONFIG), "{updated}");
        assert!(updated.contains("# keep value"), "{updated}");
    }
}

#[cfg(unix)]
#[test]
fn host_config_registry_set_checks_the_resolved_symlink_target() {
    let directory = TestDir::new("registry-link").expect("create link directory");
    let outside = TestDir::new("registry-link-destination").expect("create destination directory");
    let source = workspace_root().join("tests/host/config_registry_set.bn");
    let artifact = compile_native(&source, &directory);
    let target = outside.join("actual.toml");
    let selector = directory.join("selected.toml");
    let original = format!("{CONFIG}{WRITE}");
    std::os::unix::fs::symlink(&target, &selector).expect("link to configuration");
    for mut command in [interpreted(&source), Command::new(&artifact)] {
        fs::write(&target, &original).expect("write registry policy");
        assert_set(
            command.env("BN_HOST_CONFIG", &selector),
            "key",
            "value",
            b"value\n",
        );
        assert_eq!(
            fs::read_link(&selector).expect("preserve symbolic link"),
            target
        );
    }

    for (root, expected) in [
        (directory.path(), &b"denied\n"[..]),
        (outside.path(), &b"value\n"[..]),
    ] {
        let sandbox = directory.join("sandbox");
        let built = run(
            bnc()
                .args(["--sandbox", "--write-root"])
                .arg(root)
                .arg(&source)
                .arg("-o")
                .arg(&sandbox),
            None,
            DEADLINE,
        )
        .expect("compile sandboxed registry writer");
        assert!(
            built.status.success(),
            "{}",
            String::from_utf8_lossy(&built.stderr)
        );
        let mut restricted = bni();
        restricted
            .args(["run", "--sandbox", "--write-root"])
            .arg(root)
            .arg(&source)
            .arg("--");
        for mut command in [restricted, Command::new(&sandbox)] {
            fs::write(&target, &original).expect("reset registry policy");
            assert_set(
                command.env("BN_HOST_CONFIG", &selector),
                "key",
                "value",
                expected,
            );
            if expected == b"denied\n" {
                assert_eq!(
                    fs::read_to_string(&target).expect("read destination"),
                    original
                );
            }
            assert_eq!(
                fs::read_link(&selector).expect("preserve symbolic link"),
                target
            );
        }
    }
}

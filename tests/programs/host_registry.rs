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

    // Under `--sandbox` the directory of the program is open to it, so the registry is in another.
    let folder = TestDir::new("registry-sandbox").expect("create directory");
    let sandbox = folder.join(format!("sandbox{}", std::env::consts::EXE_SUFFIX));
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

fn invalid_directory_cases(
    key: &str,
    config_dir: &Path,
    valid_absolute: &Path,
    regular_file: &Path,
) -> Vec<(&'static str, String)> {
    let missing_dir = config_dir.join("missing_root");
    let missing_escaped = missing_dir.display().to_string().replace('\\', "\\\\");
    let file_escaped = regular_file.display().to_string().replace('\\', "\\\\");
    let base_cases: Vec<(&'static str, String)> = vec![
        (
            "libraries not a table",
            "[host]\nlibraries = 1\n".to_owned(),
        ),
        (
            "not an array",
            format!("[host.libraries]\n{key} = \"providers\"\n"),
        ),
        (
            "non-string element",
            format!("[host.libraries]\n{key} = [123]\n"),
        ),
        (
            "empty string element",
            format!("[host.libraries]\n{key} = [\"\"]\n"),
        ),
        (
            "missing relative root",
            format!("[host.libraries]\n{key} = [\"does_not_exist\"]\n"),
        ),
        (
            "missing absolute root",
            format!("[host.libraries]\n{key} = [\"{missing_escaped}\"]\n"),
        ),
        (
            "regular file root",
            format!("[host.libraries]\n{key} = [\"{file_escaped}\"]\n"),
        ),
    ];

    #[cfg(unix)]
    {
        let mut invalid_cases = base_cases;
        let link_root = config_dir.join("linked_providers");
        if !link_root.is_symlink() {
            std::os::unix::fs::symlink(valid_absolute, &link_root).expect("create symlink root");
        }
        let link_escaped = link_root.display().to_string().replace('\\', "\\\\");
        invalid_cases.push((
            "symlink root",
            format!("[host.libraries]\n{key} = [\"linked_providers\"]\n"),
        ));
        invalid_cases.push((
            "symlink root with trailing slash",
            format!("[host.libraries]\n{key} = [\"{link_escaped}/\"]\n"),
        ));
        invalid_cases.push((
            "symlink root with trailing dot",
            format!("[host.libraries]\n{key} = [\"{link_escaped}/.\"]\n"),
        ));
        invalid_cases
    }
    #[cfg(not(unix))]
    {
        let _ = valid_absolute;
        base_cases
    }
}

#[test]
#[allow(
    clippy::too_many_lines,
    reason = "one configuration, one case per refusal"
)]
fn host_config_libraries_key_validates_native_roots_before_start() {
    let directory = TestDir::new("host-config-libraries-key").expect("create test directory");
    let source = directory.join("main.bn");
    fs::write(
        &source,
        "FUNCTION Start() AS VOID\n    PRINT \"started\"\nEND FUNCTION\n",
    )
    .expect("write program");
    let artifact = compile_native(&source, &directory);

    let config_dir = directory.join("cfg");
    let valid_relative = config_dir.join("providers");
    let valid_absolute = directory.join("abs_providers");
    let regular_file = config_dir.join("not_a_dir.txt");
    fs::create_dir_all(&valid_relative).expect("create relative provider root");
    fs::create_dir_all(&valid_absolute).expect("create absolute provider root");
    fs::write(&regular_file, "file").expect("write regular file");

    let config = config_dir.join("bnconfig.toml");
    let abs_escaped = valid_absolute.display().to_string().replace('\\', "\\\\");
    fs::write(
        &config,
        format!(
            "[host.libraries]\nnative_roots = [\"providers\", \"{abs_escaped}\"]\n\
             ffi_paths = [\"providers\", \"{abs_escaped}\"]\n"
        ),
    )
    .expect("write valid native_roots");
    for mut command in [interpreted(&source), Command::new(&artifact)] {
        let output = run(command.env("BN_HOST_CONFIG", &config), None, DEADLINE)
            .expect("run with valid native_roots");
        assert_eq!(
            output.status.code(),
            Some(0),
            "valid native_roots must succeed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(output.stdout, b"started\n");
    }

    let cases = ["native_roots", "ffi_paths"].into_iter().flat_map(|key| {
        invalid_directory_cases(key, &config_dir, &valid_absolute, &regular_file)
            .into_iter()
            .map(move |(label, text)| (key, label, text))
    });
    for (key, label, text) in cases {
        fs::write(&config, &text).expect("write invalid native_roots");
        for (backend, mut command) in [
            ("bni", interpreted(&source)),
            ("bnc", Command::new(&artifact)),
        ] {
            let mut output = run(command.env("BN_HOST_CONFIG", &config), None, DEADLINE)
                .expect("run invalid native_roots");
            output.accept_expected_status();
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert_eq!(
                output.status.code(),
                Some(2),
                "{backend} {key} ({label}) expected exit 2, got {:?}: {stderr}",
                output.status.code()
            );
            assert!(
                output.stdout.is_empty(),
                "{backend} {key} ({label}) must stop before Start, stdout: {:?}",
                String::from_utf8_lossy(&output.stdout)
            );
            assert!(
                stderr.contains("CONFIG_INVALID")
                    && stderr.contains(&format!("host.libraries.{key}"))
                    || (label == "libraries not a table"
                        && stderr.contains("CONFIG_INVALID")
                        && stderr.contains("host.libraries")),
                "{backend} {key} ({label}) unexpected stderr: {stderr}"
            );
        }
    }

    #[cfg(unix)]
    {
        let dot_config = valid_absolute.join("dot-bnconfig.toml");
        fs::write(&dot_config, "[host.libraries]\nnative_roots = [\".\"]\n")
            .expect("write dot native_roots");
        let symlinked_cfg_path = config_dir
            .join("linked_providers")
            .join("dot-bnconfig.toml");
        for (backend, mut command) in [
            ("bni", interpreted(&source)),
            ("bnc", Command::new(&artifact)),
        ] {
            let mut output = run(
                command.env("BN_HOST_CONFIG", &symlinked_cfg_path),
                None,
                DEADLINE,
            )
            .expect("run dot root under symlink config dir");
            output.accept_expected_status();
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert_eq!(
                output.status.code(),
                Some(2),
                "{backend} (dot under symlink config dir) expected exit 2: {stderr}"
            );
            assert!(
                stderr.contains("CONFIG_INVALID") && stderr.contains("host.libraries.native_roots"),
                "{backend} (dot under symlink config dir) unexpected stderr: {stderr}"
            );
        }
    }
}

/// A group of this user that new files in `directory` do not get, when it has one.
#[cfg(unix)]
fn another_group(directory: &Path) -> Option<u32> {
    use std::os::unix::fs::MetadataExt as _;
    let probe = directory.join("probe");
    fs::write(&probe, "").expect("write probe");
    let usual = fs::metadata(&probe).expect("read probe").gid();
    let groups = Command::new("id").arg("-G").output().expect("run id");
    String::from_utf8_lossy(&groups.stdout)
        .split_whitespace()
        .filter_map(|group| group.parse().ok())
        .find(|group| *group != usual)
}

/// The lock follows the file: private for a file of its owner, and open to the
/// group of a file that the group can write. The file keeps its group.
#[cfg(unix)]
#[test]
fn config_shared_lock_follows_the_group_and_mode_of_the_file() {
    use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _, chown};
    let directory = TestDir::new("registry-shared-lock").expect("create directory");
    let source = workspace_root().join("tests/host/config_registry_set.bn");
    let artifact = compile_native(&source, &directory);
    let config = directory.join("shared.toml");
    let lock = directory.join("shared.toml.bn-registry.lock");
    let group = another_group(directory.path());
    let access = |path: &Path| {
        let metadata = fs::metadata(path).expect("read access");
        (metadata.gid(), metadata.mode() & 0o777)
    };
    let backends: [&dyn Fn() -> Command; 2] =
        [&|| interpreted(&source), &|| Command::new(&artifact)];
    for backend in backends {
        let set = |expected: &[u8]| {
            let mut command = backend();
            assert_set(
                command.env("BN_HOST_CONFIG", &config),
                "key",
                "one",
                expected,
            );
        };
        fs::write(&config, format!("{CONFIG}{WRITE}")).expect("write registry policy");
        chown(&config, None, group).expect("give the file to the group");
        // The same lock serves a file that becomes shared, and private again.
        for (mode, lock_mode) in [
            (0o640, 0o600),
            (0o660, 0o660),
            (0o664, 0o664),
            (0o600, 0o600),
        ] {
            fs::set_permissions(&config, fs::Permissions::from_mode(mode)).expect("set mode");
            let before = access(&config);
            set(b"one\n");
            if mode & 0o020 != 0 {
                assert_eq!(
                    access(&config),
                    before,
                    "{mode:o}: the file is still shared"
                );
                assert_eq!(access(&lock), (before.0, lock_mode), "{mode:o}: the lock");
            } else {
                assert_eq!(access(&config).1, mode, "{mode:o}: the mode of the file");
                assert_eq!(access(&lock).1, lock_mode, "{mode:o}: the lock");
            }
            if mode == 0o660 {
                fs::remove_file(&lock).expect("the next case creates its lock");
            }
        }
        fs::remove_file(&lock).expect("remove the lock");
    }
}

/// The name of the lock may lead to another file of the writer, by a hard link that
/// another member of the group made: it stays private.
#[cfg(unix)]
#[test]
fn config_shared_lock_leaves_another_private_file_private() {
    use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _};
    let directory = TestDir::new("registry-linked-lock").expect("create directory");
    let source = workspace_root().join("tests/host/config_registry_set.bn");
    let artifact = compile_native(&source, &directory);
    let config = directory.join("shared.toml");
    let lock = directory.join("shared.toml.bn-registry.lock");
    let private = directory.join("private.txt");
    for content in ["", "private"] {
        fs::write(&private, content).expect("write the private file");
        fs::set_permissions(&private, fs::Permissions::from_mode(0o600)).expect("set mode");
        fs::hard_link(&private, &lock).expect("link the lock");
        for mut command in [interpreted(&source), Command::new(&artifact)] {
            fs::write(&config, format!("{CONFIG}{WRITE}")).expect("write registry policy");
            fs::set_permissions(&config, fs::Permissions::from_mode(0o660)).expect("set mode");
            assert_set(
                command.env("BN_HOST_CONFIG", &config),
                "key",
                "one",
                b"one\n",
            );
            let mode = fs::metadata(&private).expect("read access").mode() & 0o777;
            assert_eq!(mode, 0o600, "{command:?}");
        }
        fs::remove_file(&lock).expect("remove the link");
    }
}

/// What the operating system refuses is an I/O failure; `POLICY_DENIED` is for
/// what the policy of the host refuses.
#[cfg(unix)]
#[test]
fn config_shared_lock_that_cannot_be_opened_is_an_io_error() {
    use std::os::unix::fs::PermissionsExt as _;
    let user = Command::new("id").arg("-u").output().expect("run id");
    if user.stdout == b"0\n" {
        return; // The system refuses nothing to root.
    }
    let directory = TestDir::new("registry-closed-lock").expect("create directory");
    let source = workspace_root().join("tests/host/config_registry_set.bn");
    let artifact = compile_native(&source, &directory);
    let folder = directory.join("closed");
    fs::create_dir(&folder).expect("create folder");
    let config = folder.join("shared.toml");
    let lock = folder.join("shared.toml.bn-registry.lock");
    let original = format!("{CONFIG}{WRITE}");
    fs::write(&config, &original).expect("write registry policy");
    let allow = |path: &Path, mode| {
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).expect("set mode");
    };
    for (lock_mode, folder_mode) in [(Some(0o000), 0o700), (Some(0o600), 0o500), (None, 0o500)] {
        if let Some(mode) = lock_mode {
            fs::write(&lock, "").expect("write lock");
            allow(&lock, mode);
        }
        allow(&folder, folder_mode);
        for mut command in [interpreted(&source), Command::new(&artifact)] {
            assert_set(command.env("BN_HOST_CONFIG", &config), "key", "one", b"3\n");
            assert_eq!(
                fs::read_to_string(&config).expect("read registry"),
                original
            );
        }
        allow(&folder, 0o700);
        if lock_mode.is_some() {
            fs::remove_file(&lock).expect("remove lock");
        }
    }
}

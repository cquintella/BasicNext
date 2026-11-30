use super::*;

#[test]
fn policy_masks_are_versioned_and_bounded() {
    assert_eq!(POLICY_VERSION, 1);
    assert_ne!(POLICY_ALL & POLICY_CONSOLE, 0);
    assert_eq!(
        install_artifact_policy(POLICY_VERSION, 1 << 63),
        POLICY_INVALID
    );
}

#[test]
fn policy_intersection_cannot_widen_an_existing_restriction() {
    let mut policy = Policy::unrestricted();
    policy.restrict(POLICY_CONSOLE);
    policy.install_ceiling(CapabilitySet::ALL);
    assert_eq!(policy.ceiling.bits(), POLICY_ALL);
    assert_eq!(policy.effective.bits(), POLICY_CONSOLE);
    policy.restrict(POLICY_ALL);
    assert_eq!(policy.effective.bits(), POLICY_CONSOLE);
    policy.install_ceiling(CapabilitySet::EMPTY.with(bn_capability::Capability::Net));
    assert_eq!(policy.effective.bits(), 0);
    assert!(!policy.allows(POLICY_CONSOLE));
}

#[test]
fn exec_ceilings_only_tighten() {
    let mut policy = Policy::unrestricted();
    policy.reduce_exec_timeout(Duration::from_secs(90));
    policy.reduce_exec_capture_limit(EXEC_CAPTURE_DEFAULT * 2);
    assert_eq!(policy.exec().timeout, EXEC_TIMEOUT_DEFAULT);
    assert_eq!(policy.exec().capture_limit, EXEC_CAPTURE_DEFAULT);
    policy.reduce_exec_timeout(Duration::from_millis(5));
    policy.reduce_exec_capture_limit(7);
    policy.reduce_exec_timeout(Duration::from_secs(1));
    assert_eq!(policy.exec().timeout, Duration::from_millis(5));
    assert_eq!(policy.exec().capture_limit, 7);
    assert!(policy.exec().allowed);
    policy.deny_exec();
    assert!(!policy.exec().allowed);
}

fn parse_config(text: &str) -> Result<startup::HostConfig, startup::ConfigErrorKind> {
    let parsed = toml_edit::Document::parse(text).map_err(|_| startup::ConfigErrorKind::Syntax)?;
    startup::parse_settings(parsed.as_table())
}

#[test]
fn startup_policy_parses_each_field_and_only_narrows() {
    let invalid = [
        ("[host.filesystem]\nmode = 'bogus'", "host.filesystem.mode"),
        ("[host.exec]\nmode = true", "host.exec.mode"),
        (
            "[host.exec]\ncapture_limit_bytes = -1",
            "host.exec.capture_limit_bytes",
        ),
        ("[host.exec]\ntimeout_ms = '5'", "host.exec.timeout_ms"),
        ("[host.env]\nmode = 'read-only'", "host.env.mode"),
        ("[host.net]\nmode = 'bogus'", "host.net.mode"),
        ("registry = true", "registry"),
        ("[registry]\nnumber = 1", "registry"),
        ("[registry]\n'' = 'empty key'", "registry"),
        ("[registry.nested]\nword = 'value'", "registry"),
    ];
    for (text, key) in invalid {
        assert!(matches!(
            parse_config(text),
            Err(startup::ConfigErrorKind::Field(field)) if field == key
        ));
    }

    let mut policy = Policy::unrestricted();
    parse_config("[registry]\n'project.name' = ''").expect("literal registry string key");
    policy.apply_config(&parse_config("").expect("empty configuration"));
    assert!(policy.allows(POLICY_ALL));
    assert_eq!(policy.exec().capture_limit, EXEC_CAPTURE_DEFAULT);

    policy.apply_config(
        &parse_config(
            "[host.filesystem]\nmode = 'read-only'\n\
             [host.exec]\nmode = 'deny'\ncapture_limit_bytes = 1024\ntimeout_ms = 200\n\
             [host.env]\nmode = 'deny'\n[host.net]\nmode = 'deny'",
        )
        .expect("restrictive configuration"),
    );
    assert!(!policy.allows(POLICY_EXEC));
    assert!(!policy.allows(POLICY_ENV));
    assert!(!policy.allows(POLICY_NET));
    assert!(policy.allows(POLICY_FILESYSTEM));
    assert!(!policy.fs().allows_path(Path::new("/"), true));
    assert!(policy.fs().allows_path(Path::new("/"), false));
    assert_eq!(policy.exec().capture_limit, 1024);
    assert_eq!(policy.exec().timeout, Duration::from_millis(200));

    policy.apply_config(
        &parse_config(
            "[host.filesystem]\nmode = 'allow'\n\
             [host.exec]\nmode = 'allow'\ncapture_limit_bytes = 4096\ntimeout_ms = 9000\n\
             [host.env]\nmode = 'allow'\n[host.net]\nmode = 'allow'",
        )
        .expect("permissive configuration"),
    );
    assert!(!policy.allows(POLICY_EXEC));
    assert!(!policy.allows(POLICY_ENV));
    assert!(!policy.allows(POLICY_NET));
    assert!(!policy.fs().allows_path(Path::new("/"), true));
    assert_eq!(policy.exec().capture_limit, 1024);
    assert_eq!(policy.exec().timeout, Duration::from_millis(200));

    policy.apply_config(&parse_config("[host.filesystem]\nmode = 'deny'").expect("deny policy"));
    assert!(
        policy.allows(POLICY_FILESYSTEM),
        "deny keeps the capability"
    );
    assert!(!policy.fs().allows_capability());
    assert!(!policy.fs().allows_path(Path::new("/"), false));
}

#[test]
fn host_config_network_allow_preserves_a_host_ceiling() {
    let ceiling = CapabilitySet::ALL.intersect_mask(!POLICY_NET);
    let allow = parse_config("[host.net]\nmode = 'allow'").expect("network allow policy");

    let mut native = Policy::unrestricted();
    native.install_ceiling(ceiling);
    native.apply_config(&allow);
    assert!(!native.allows(POLICY_NET));

    let mut interpreted = Policy::unrestricted();
    interpreted.restrict(ceiling.bits());
    interpreted.apply_config(&allow);
    assert!(!interpreted.allows(POLICY_NET));
}

#[test]
fn registry_read_observes_committed_changes_and_io_failures() {
    let directory = std::env::temp_dir().join(format!("bn-registry-read-{}", std::process::id()));
    std::fs::create_dir(&directory).expect("create registry directory");
    let path = directory.join("selected.toml");
    let mut policy = Policy::unrestricted();
    policy.config_path = Some(path.clone());

    std::fs::write(&path, "[registry]\nkey = 'first'\n").expect("write registry");
    assert_eq!(policy.registry_get("key").expect("read value"), "first");
    std::fs::write(&path, "[registry]\nkey = 'second'\n").expect("update registry");
    assert_eq!(
        policy.registry_get("key").expect("read new value"),
        "second"
    );
    std::fs::remove_file(path).expect("remove registry");
    assert!(matches!(
        policy.registry_get("key"),
        Err(RegistryReadError::Io)
    ));
    std::fs::remove_dir(directory).expect("remove registry directory");
}

#[test]
fn filesystem_scope_semantics() {
    assert!(FsPolicy::unrestricted().allows_capability());
    assert!(!FsPolicy::denied().allows_capability());
    let mut read_only = FsPolicy::unrestricted();
    read_only.set_read_only();
    assert!(read_only.allows_capability());
    assert!(read_only.allows_path(Path::new("/"), false));
    assert!(!read_only.allows_path(Path::new("/"), true));
    assert_eq!(
        read_only
            .open(Path::new("/nonexistent/x"), OpenMode::Write)
            .unwrap_err()
            .kind(),
        io::ErrorKind::PermissionDenied
    );
    assert_eq!(
        FsPolicy::denied()
            .open(Path::new("/nonexistent/x"), OpenMode::Read)
            .unwrap_err()
            .to_string(),
        fs_outside_policy()
    );
}

/// Concurrent root installs update the policy under one lock: none is lost.
#[test]
fn concurrent_filesystem_root_installs_lose_no_update() {
    const ROOT_COUNT: usize = 8;
    let guard = reset_for_tests();
    let base = std::env::temp_dir().join(format!("bn-policy-roots-{}", std::process::id()));
    let roots: Vec<_> = (0..ROOT_COUNT)
        .map(|index| base.join(format!("r{index}")))
        .collect();
    for root in &roots {
        std::fs::create_dir_all(root).expect("create root");
    }
    assert_eq!(bn_rt_policy_filesystem_sandboxed(), POLICY_OK);
    std::thread::scope(|scope| {
        for root in &roots {
            scope.spawn(move || {
                let text =
                    std::ffi::CString::new(root.to_str().expect("utf8 path")).expect("no NUL");
                assert_eq!(bn_rt_policy_filesystem_root(0, text.as_ptr()), POLICY_OK);
            });
        }
    });
    for root in &roots {
        assert!(allows_path(&root.join("f"), false), "{}", root.display());
    }
    // The installed roots hold their directories open (on Windows a held
    // directory cannot be removed): restore the policy first.
    drop(guard);
    std::fs::remove_dir_all(&base).expect("remove roots");
}

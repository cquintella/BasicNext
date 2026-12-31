use super::*;

fn settings(text: &str) -> Result<HostConfig, ConfigErrorKind> {
    ConfigDocument::read(text.as_bytes())?.settings()
}

#[test]
fn each_setting_rejects_a_wrong_type_or_value_by_name() {
    let invalid = [
        ("[host.filesystem]\nmode = 'bogus'", FILESYSTEM_MODE),
        ("[host.exec]\nmode = true", EXEC_MODE),
        ("[host.exec]\ncapture_limit_bytes = -1", EXEC_CAPTURE),
        ("[host.exec]\ntimeout_ms = '5'", EXEC_TIMEOUT),
        ("[host.env]\nmode = 'read-only'", ENV_MODE),
        ("[host.net]\nmode = 'bogus'", NET_MODE),
        ("[host.registry]\nwrite = 'yes'", "host.registry.write"),
        ("[host]\nlibraries = 1", "host.libraries"),
        ("[host.libraries]\nnative_roots = 'dir'", NATIVE_ROOTS),
        ("[host.libraries]\nnative_roots = [1]", NATIVE_ROOTS),
        ("[host.libraries]\nnative_roots = ['']", NATIVE_ROOTS),
        ("[host.libraries]\nffi_paths = 'dir'", FFI_PATHS),
        ("[host.libraries]\nffi_paths = [1]", FFI_PATHS),
        ("[host.libraries]\nffi_paths = ['']", FFI_PATHS),
        ("host = 1", "host"),
        ("program = 1", "program"),
        ("[program]\nstack_bytes = '2'", PROGRAM_STACK),
        ("[program]\nstack_bytes = 1048575", PROGRAM_STACK),
        ("[program]\nstack_bytes = 1073741825", PROGRAM_STACK),
        ("[program]\nstack_bytes = -1", PROGRAM_STACK),
        ("registry = true", "registry"),
        ("[registry]\nnumber = 1", "registry"),
        ("[registry]\n'' = 'empty key'", "registry"),
        ("[registry.nested]\nword = 'value'", "registry"),
    ];
    for (text, key) in invalid {
        assert_eq!(
            settings(text).err(),
            Some(ConfigErrorKind::Field(key)),
            "{text}"
        );
    }
}

#[test]
fn the_program_stack_has_a_default_and_two_bounds() {
    let stack = |text: &str| settings(text).expect("a valid stack").program_stack_bytes;
    assert_eq!(stack(""), DEFAULT_PROGRAM_STACK_BYTES);
    assert_eq!(stack("[host]"), DEFAULT_PROGRAM_STACK_BYTES);
    assert_eq!(stack("[program]"), DEFAULT_PROGRAM_STACK_BYTES);
    assert_eq!(stack("[program]\nstack_bytes = 1048576"), 1 << 20);
    assert_eq!(stack("[program]\nstack_bytes = 1073741824"), 1 << 30);
}

#[test]
fn settings_default_to_the_baseline_and_read_every_field() {
    let empty = settings("").expect("empty configuration");
    assert_eq!(empty.filesystem, FilesystemMode::Allow);
    assert!(!empty.exec.is_denied() && !empty.env.is_denied() && !empty.net.is_denied());
    assert_eq!(empty.exec_capture_bytes, None);
    assert_eq!(empty.registry_write, RegistryWrite::Disabled);

    let full = settings(
        "[host.filesystem]\nmode = 'read-only'\n\
         [host.exec]\nmode = 'deny'\ncapture_limit_bytes = 1024\ntimeout_ms = 200\n\
         [host.env]\nmode = 'deny'\n[host.net]\nmode = 'deny'\n\
         [host.registry]\nwrite = true\n\
         [host.libraries]\nnative_roots = ['libs', '/opt/bn/libs']\n\
         ffi_paths = ['clibs']",
    )
    .expect("restrictive configuration");
    assert_eq!(full.filesystem, FilesystemMode::ReadOnly);
    assert!(full.exec.is_denied() && full.env.is_denied() && full.net.is_denied());
    assert_eq!(full.exec_capture_bytes, Some(1024));
    assert_eq!(full.exec_timeout_ms, Some(200));
    assert_eq!(full.registry_write, RegistryWrite::Enabled);
    assert_eq!(full.native_roots, ["libs", "/opt/bn/libs"]);
    assert_eq!(full.ffi_paths, ["clibs"]);
}

#[test]
fn documents_past_the_bound_or_outside_utf8_toml_are_refused() {
    let oversized = vec![b'#'; usize::try_from(MAX_CONFIG_BYTES).expect("bound fits") + 1];
    assert_eq!(
        ConfigDocument::read(oversized.as_slice()).err(),
        Some(ConfigErrorKind::Size)
    );
    assert_eq!(
        ConfigDocument::read([0xff_u8].as_slice()).err(),
        Some(ConfigErrorKind::Syntax)
    );
    assert_eq!(
        ConfigDocument::read("[host".as_bytes()).err(),
        Some(ConfigErrorKind::Syntax)
    );
}

#[test]
fn registry_reads_literal_keys_and_updates_keep_comments() {
    let text = "# owner note\n[registry]\n'project.name' = '' # keep me\n";
    let document = ConfigDocument::read(text.as_bytes()).expect("registry");
    assert_eq!(
        document.registry_value("project.name"),
        Ok(Some(String::new()))
    );
    assert_eq!(document.registry_value("project"), Ok(None));

    let updated = document
        .with_registry_value("project.name", "bn")
        .expect("update");
    assert!(
        updated.starts_with("# owner note\n[registry]\n"),
        "{updated}"
    );
    assert!(updated.ends_with(" = \"bn\" # keep me\n"), "{updated}");
    assert_eq!(
        ConfigDocument::read(updated.as_bytes())
            .expect("reread")
            .registry_value("project.name"),
        Ok(Some("bn".to_owned()))
    );
    let created = ConfigDocument::read("".as_bytes())
        .expect("empty")
        .with_registry_value("a", "b")
        .expect("new table");
    assert_eq!(
        ConfigDocument::read(created.as_bytes())
            .expect("reread")
            .registry_value("a"),
        Ok(Some("b".to_owned()))
    );
}

#[test]
fn registry_updates_past_the_bound_are_refused() {
    let bound = usize::try_from(MAX_CONFIG_BYTES).expect("bound fits");
    let value = "v".repeat(bound);
    let fitting = "v".repeat(bound - 1);
    assert!(!registry_entry_fits("k", &value));
    assert!(registry_entry_fits("k", &fitting));
    let document = ConfigDocument::read("".as_bytes()).expect("empty");
    assert_eq!(
        document.with_registry_value("k", &value).err(),
        Some(ConfigErrorKind::Size)
    );
    let document = ConfigDocument::read("".as_bytes()).expect("empty");
    assert_eq!(
        document.with_registry_value("k", &fitting).err(),
        Some(ConfigErrorKind::Size)
    );
}

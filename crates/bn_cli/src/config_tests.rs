use super::{config_path_from_context, configured_settings, parse_module_paths};
use bn_diag::{DiagId, Level};

#[test]
fn module_path_parser_accepts_toml_quotes_comments_and_multiline_arrays() {
    let config = std::path::Path::new("/tmp/project/config.toml");
    let paths = parse_module_paths(
        "module_path = [\n  \"mods#one\", # comment\n  \"mods,two\",\n  \"escaped\\\"name\"\n]\n",
        config,
    )
    .expect("valid module_path array");
    assert_eq!(paths[0], config.parent().unwrap().join("mods#one"));
    assert_eq!(paths[1], config.parent().unwrap().join("mods,two"));
    assert_eq!(paths[2], config.parent().unwrap().join("escaped\"name"));
    let with_section = parse_module_paths(
        "module_path = [\"vendor\\\"name\"]\n[logging]\nlevel = \"debug\"\n",
        config,
    )
    .expect("escaped quote before another section");
    assert_eq!(
        with_section[0],
        config.parent().unwrap().join("vendor\"name")
    );
}

#[test]
fn module_path_parser_rejects_duplicates_sections_and_non_strings() {
    let config = std::path::Path::new("/tmp/project/config.toml");
    assert!(parse_module_paths("module_path=[]\nmodule_path=[]", config).is_err());
    assert!(parse_module_paths("[logging]\nmodule_path=[]", config).is_err());
    assert!(parse_module_paths("module_path=[true]", config).is_err());
}

#[test]
fn explicit_config_loads_warning_and_logging_settings() {
    let path = std::env::temp_dir().join(format!(
        "bn-config-{}-{}.toml",
        std::process::id(),
        "warning-policy"
    ));
    std::fs::write(
            &path,
            "[warnings]\ndefault = \"error\"\n[logging]\nlevel = \"debug\"\nfile = \"build.log\"\nenabled = true\n[diagnostics]\ndir = \"messages/en-US\"\n",
        )
        .expect("write config fixture");
    let configured = configured_settings(Some(&path)).expect("config");
    assert_eq!(
        configured.warning_policy.level(DiagId::UNUSED_IMPORT),
        Level::Error
    );
    assert_eq!(format!("{:?}", configured.log_level), "Debug");
    assert_eq!(configured.log_file.as_deref(), Some("build.log"));
    assert!(!configured.no_log);
    assert_eq!(
        configured.diagnostics_dir,
        Some(path.parent().expect("parent").join("messages/en-US"))
    );
    std::fs::remove_file(path).expect("remove config fixture");
}

#[test]
fn config_discovery_has_explicit_cli_working_directory_and_executable_precedence() {
    let directory = std::env::temp_dir().join(format!(
        "bn-config-{}-{}-discovery",
        std::process::id(),
        "warning-policy"
    ));
    let working_directory = directory.join("working");
    let executable_directory = directory.join("executable");
    std::fs::create_dir_all(&working_directory).expect("working config directory");
    std::fs::create_dir_all(&executable_directory).expect("executable config directory");
    let working_config = working_directory.join("config.toml");
    let executable = executable_directory.join("bn");
    let executable_config = executable_directory.join("config.toml");
    let explicit_config = directory.join("explicit.toml");
    for path in [&working_config, &executable_config, &explicit_config] {
        std::fs::write(path, "[logging]\nenabled = true\n").expect("write config fixture");
    }

    assert_eq!(
        config_path_from_context(&[], Some(&working_directory), Some(&executable)),
        Ok(Some(working_config.clone()))
    );
    assert_eq!(
        config_path_from_context(&[], Some(&directory), Some(&executable)),
        Ok(Some(executable_config))
    );
    assert_eq!(
        config_path_from_context(
            &["--config".into(), explicit_config.display().to_string()],
            Some(&working_directory),
            Some(&executable)
        ),
        Ok(Some(explicit_config.clone()))
    );

    std::fs::remove_dir_all(directory).expect("remove config discovery directory");
}

#[test]
fn module_path_key_reads_paths_relative_to_the_config_file() {
    let config = std::path::Path::new("/tmp/project/config.toml");
    let paths = parse_module_paths("module_path = [\"vendor\", \"../shared\"]\n", config)
        .expect("module_path array");
    assert_eq!(
        paths,
        vec![
            config.parent().unwrap().join("vendor"),
            config.parent().unwrap().join("../shared"),
        ]
    );
}

#[test]
fn module_path_key_refuses_the_legacy_spelling_and_names_its_replacement() {
    let config = std::path::Path::new("/tmp/project/config.toml");
    for text in ["module-path = [\"vendor\"]\n", "  module-path=[]\n"] {
        let message = parse_module_paths(text, config).expect_err("legacy key refused");
        assert!(message.contains("module-path"), "{message}");
        assert!(message.contains("module_path"), "{message}");
    }
}

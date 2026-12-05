use super::parse_options;
use bn_diag::{DiagId, Level};

fn parse(arguments: &[&str]) -> Result<super::Options, String> {
    parse_options(arguments.iter().map(ToString::to_string), &mut ())
}

#[test]
fn warning_flags_use_typed_codes_and_cli_precedence() {
    let options = parse(&[
        "--warnings",
        "errors",
        "--warn",
        "UNUSED_BINDING",
        "file.bn",
    ])
    .expect("warning flags");
    assert_eq!(
        options.warning_policy.level(DiagId::UNUSED_BINDING),
        Level::Warn
    );
    assert_eq!(
        options.warning_policy.level(DiagId::UNUSED_IMPORT),
        Level::Error
    );
    assert!(parse(&["--allow", "TYPE_MISMATCH", "file.bn"]).is_err());
    assert!(parse(&["--warn", "UNKNOWN", "file.bn"]).is_err());
}

#[test]
fn unknown_flags_are_rejected_unless_an_extension_accepts_them() {
    struct Target(Option<String>);
    impl super::OptionExtension for Target {
        fn accept(
            &mut self,
            argument: &str,
            rest: &mut dyn Iterator<Item = String>,
        ) -> Result<bool, String> {
            if argument != "--target" {
                return Ok(false);
            }
            self.0 = Some(rest.next().ok_or("--target expects a value")?);
            Ok(true)
        }
    }
    assert!(parse(&["--target", "wasm32", "file.bn"]).is_err());
    let mut target = Target(None);
    let arguments = ["--target", "wasm32", "file.bn"].map(String::from);
    let options = parse_options(arguments.into_iter(), &mut target).expect("extension");
    assert_eq!(options.path, "file.bn");
    assert_eq!(target.0.as_deref(), Some("wasm32"));
}

#[test]
fn cli_settings_override_values_loaded_from_config() {
    let path = std::env::temp_dir().join(format!(
        "bn-config-{}-{}-precedence.toml",
        std::process::id(),
        "warning-policy"
    ));
    std::fs::write(
            &path,
            "[warnings]\ndefault = \"error\"\n[warnings.levels]\nUNUSED_BINDING = \"allow\"\n[logging]\nlevel = \"debug\"\nfile = \"config.log\"\n",
        )
        .expect("write config fixture");
    let options = parse(&[
        "--config",
        path.to_str().expect("UTF-8 config path"),
        "--warn",
        "UNUSED_BINDING",
        "--log-level",
        "error",
        "--log-file",
        "cli.log",
        "source.bn",
    ])
    .expect("CLI overrides");
    assert_eq!(
        options.warning_policy.level(DiagId::UNUSED_BINDING),
        Level::Warn
    );
    assert_eq!(format!("{:?}", options.log_level), "Error");
    assert_eq!(options.log_file.as_deref(), Some("cli.log"));
    std::fs::remove_file(path).expect("remove config fixture");
}

#[test]
fn cli_log_file_reenables_logging_and_no_log_can_disable_it_afterward() {
    let path = std::env::temp_dir().join(format!(
        "bn-config-{}-{}-logging-precedence.toml",
        std::process::id(),
        "warning-policy"
    ));
    std::fs::write(&path, "[logging]\nenabled = false\nfile = \"config.log\"\n")
        .expect("write config fixture");
    let config = path.to_str().expect("UTF-8 config path");

    let enabled = parse(&["--config", config, "--log-file", "cli.log", "source.bn"])
        .expect("CLI log file override");
    assert!(!enabled.no_log);
    assert_eq!(enabled.log_file.as_deref(), Some("cli.log"));

    let disabled = parse(&[
        "--config",
        config,
        "--log-file",
        "cli.log",
        "--no-log",
        "source.bn",
    ])
    .expect("CLI no-log override");
    assert!(disabled.no_log);

    std::fs::remove_file(path).expect("remove config fixture");
}

#[test]
fn parse_options_with_mode_supports_optional_path() {
    let res = super::parse_options_with_mode(
        std::iter::empty(),
        &mut (),
        super::PathRequirement::Optional,
    )
    .expect("optional path without args");
    assert_eq!(res.path, "");

    let err = super::parse_options_with_mode(
        std::iter::empty(),
        &mut (),
        super::PathRequirement::Required,
    );
    assert!(err.is_err());
}

#[test]
fn library_path_is_repeatable() {
    let opts = parse_options(
        [
            "--library-path",
            "/opt/bn/lib1",
            "--library-path",
            "/opt/bn/lib2",
            "main.bn",
        ]
        .into_iter()
        .map(String::from),
        &mut (),
    )
    .expect("library-path options");
    assert_eq!(
        opts.library_paths,
        vec![
            std::path::PathBuf::from("/opt/bn/lib1"),
            std::path::PathBuf::from("/opt/bn/lib2"),
        ]
    );
}

use super::{config_path_from_arguments, configured_settings};
use bn_diag::{DiagId, Level};
use std::path::{Path, PathBuf};

/// A configuration file with `text`, deleted with the value.
struct Configuration(PathBuf);

impl Configuration {
    fn new(name: &str, text: &str) -> Self {
        let path =
            std::env::temp_dir().join(format!("bn-config-{}-{name}.toml", std::process::id()));
        std::fs::write(&path, text).expect("write the configuration");
        Self(path)
    }

    fn beside(&self, name: &str) -> PathBuf {
        self.0.parent().expect("a directory").join(name)
    }
}

impl Drop for Configuration {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn arguments(texts: &[&str]) -> Vec<String> {
    texts.iter().map(|text| (*text).to_owned()).collect()
}

#[test]
fn every_setting_of_the_file_reaches_the_options() {
    let file = Configuration::new(
        "every",
        "module_path = [\"vendor\", \"../shared\"]\n[toolchain]\nclang = \"other-clang\"\n\
         [warnings]\ndefault = \"error\"\n[warnings.levels]\nUNUSED_BINDING = \"allow\"\n\
         [logging]\nlevel = \"debug\"\nfile = \"build.log\"\nenabled = false\n\
         [diagnostics]\ndir = \"messages/en-US\"\n",
    );
    let configured = configured_settings(Some(&file.0)).expect("a valid configuration");
    assert_eq!(
        configured.warning_policy.level(DiagId::UNUSED_IMPORT),
        Level::Error
    );
    assert_eq!(
        configured.warning_policy.level(DiagId::UNUSED_BINDING),
        Level::Allow
    );
    assert_eq!(format!("{:?}", configured.log_level), "Debug");
    assert_eq!(configured.log_file.as_deref(), Some("build.log"));
    assert!(configured.no_log);
    assert_eq!(configured.clang.as_deref(), Some("other-clang"));
    assert_eq!(
        configured.diagnostics_dir,
        Some(file.beside("messages/en-US"))
    );
    assert_eq!(
        configured.module_paths,
        [file.beside("vendor"), file.beside("../shared")]
    );
}

#[test]
fn without_a_file_the_defaults_hold() {
    let configured = configured_settings(None).expect("the defaults");
    assert_eq!(format!("{:?}", configured.log_level), "Info");
    assert!(configured.log_file.is_none() && !configured.no_log);
    assert!(configured.clang.is_none() && configured.diagnostics_dir.is_none());
    assert!(configured.module_paths.is_empty());
}

#[test]
fn a_file_that_cannot_be_used_is_refused_with_its_path() {
    for (name, text, reason) in [
        ("syntax", "[toolchain\n", "expected a UTF-8 TOML document"),
        ("type", "[toolchain]\nclang = 1\n", "toolchain.clang"),
        ("unknown", "[warnings]\nother = 'warn'\n", "[warnings]"),
        ("place", "[logging]\nmodule_path = []\n", "module_path must"),
    ] {
        let file = Configuration::new(name, text);
        let Err(message) = configured_settings(Some(&file.0)) else {
            panic!("{text} is accepted");
        };
        assert!(message.contains(reason), "{message}");
        assert!(message.contains(name), "{message}");
    }
    assert!(configured_settings(Some(Path::new("/no/such/file.toml"))).is_err());
    assert!(configured_settings(Some(&std::env::temp_dir())).is_err());
}

#[test]
fn the_former_spelling_of_module_path_names_the_new_one() {
    let file = Configuration::new("former", "module-path = [\"vendor\"]\n");
    let Err(message) = configured_settings(Some(&file.0)) else {
        panic!("the former spelling is accepted");
    };
    assert!(
        message.contains("module-path moved to module_path"),
        "{message}"
    );
}

#[test]
fn the_option_is_read_once_and_only_before_the_program_arguments() {
    let path = |texts: &[&str]| config_path_from_arguments(&arguments(texts));
    assert_eq!(path(&["run", "a.bn"]), Ok(None));
    assert_eq!(
        path(&["run", "--config", "x.toml", "a.bn"]),
        Ok(Some("x.toml".into()))
    );
    assert_eq!(path(&["a.bn", "--", "--config", "x.toml"]), Ok(None));
    assert!(path(&["--config"]).is_err());
    assert!(path(&["--config", "--sandbox"]).is_err());
    assert!(path(&["--config", "a", "--config", "b"]).is_err());
}

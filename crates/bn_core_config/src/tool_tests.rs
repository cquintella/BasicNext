use super::*;
use crate::{FilesystemMode, NATIVE_ROOTS};

fn tools(text: &str) -> Result<ToolSettings, ConfigErrorKind> {
    ConfigDocument::read(text.as_bytes())?.tool_settings()
}

/// One file with the settings of the tools, of `HOST` and of the program.
const WHOLE: &str = r#"
module_path = [
  "mods#one", # a comment
  "mods,two",
  "escaped\"name",
]
[toolchain]
clang = "/opt/clang"
[logging]
level = "debug"
file = "build#1.log"
enabled = false
[warnings]
default = "error"
[warnings.levels]
UNUSED_BINDING = "allow"
[diagnostics]
dir = "messages/en-US"
[host.filesystem]
mode = "read-only"
[host.libraries]
native_roots = [
  "vendor",
]
[program]
stack_bytes = 1048576
[registry]
module_path = "a key of the program"
"#;

#[test]
fn one_file_serves_the_tools_and_the_runtime() {
    let document = ConfigDocument::read(WHOLE.as_bytes()).expect("a document");
    assert_eq!(
        document.tool_settings(),
        Ok(ToolSettings {
            clang: Some("/opt/clang".into()),
            log_level: Some("debug".into()),
            log_file: Some("build#1.log".into()),
            log_enabled: Some(false),
            warning_default: Some("error".into()),
            warning_levels: vec![("UNUSED_BINDING".into(), "allow".into())],
            diagnostics_dir: Some("messages/en-US".into()),
            module_path: vec!["mods#one".into(), "mods,two".into(), "escaped\"name".into()],
        })
    );
    let host = document.settings().expect("the settings of the runtime");
    assert_eq!(host.filesystem, FilesystemMode::ReadOnly);
    assert_eq!(host.native_roots, ["vendor"]);
    assert_eq!(host.program_stack_bytes, 1 << 20);
}

#[test]
fn an_empty_file_sets_nothing() {
    assert_eq!(tools(""), Ok(ToolSettings::default()));
    assert_eq!(
        tools("[toolchain]\n[logging]\n[warnings]\n[diagnostics]\n"),
        Ok(ToolSettings::default())
    );
}

#[test]
fn each_tool_setting_rejects_a_wrong_type_by_name() {
    for (text, key) in [
        ("toolchain = 1", TOOLCHAIN),
        ("[toolchain]\nclang = 1", CLANG),
        ("[toolchain]\nclang = ''", CLANG),
        ("logging = 1", LOGGING),
        ("[logging]\nlevel = 1", "logging.level"),
        ("[logging]\nfile = true", "logging.file"),
        ("[logging]\nenabled = 'yes'", "logging.enabled"),
        ("warnings = 'all'", WARNINGS),
        ("[warnings]\ndefault = 1", "warnings.default"),
        ("[warnings]\nlevels = 1", WARNING_LEVELS),
        ("[warnings.levels]\nUNUSED_IMPORT = 1", WARNING_LEVELS),
        ("diagnostics = 1", DIAGNOSTICS),
        ("[diagnostics]\ndir = 1", "diagnostics.dir"),
        ("module_path = 'vendor'", MODULE_PATH),
        ("module_path = [true]", MODULE_PATH),
        ("module_path = ['']", MODULE_PATH),
    ] {
        assert_eq!(tools(text), Err(ConfigErrorKind::Field(key)), "{text}");
    }
}

#[test]
fn unknown_misplaced_former_and_repeated_keys_are_refused() {
    for (text, kind) in [
        (
            "[warnings]\nother = 'warn'",
            ConfigErrorKind::Unknown(WARNINGS),
        ),
        (
            "[diagnostics]\nother = 'x'",
            ConfigErrorKind::Unknown(DIAGNOSTICS),
        ),
        (
            "[logging]\nmodule_path = []",
            ConfigErrorKind::TopLevel(MODULE_PATH),
        ),
        (
            "[host]\nmodule_path = []",
            ConfigErrorKind::TopLevel(MODULE_PATH),
        ),
        (
            "[host.exec]\nmodule_path = []",
            ConfigErrorKind::TopLevel(MODULE_PATH),
        ),
        (
            "[[extra]]\nother = 1\n[[extra]]\nmodule_path = []",
            ConfigErrorKind::TopLevel(MODULE_PATH),
        ),
        (
            "extra = [1, { inner = { module_path = [] } }]",
            ConfigErrorKind::TopLevel(MODULE_PATH),
        ),
        (
            "module-path = ['vendor']",
            ConfigErrorKind::Legacy(LEGACY_MODULE_PATH, MODULE_PATH),
        ),
        (
            "module_path = []\nmodule_path = []",
            ConfigErrorKind::Syntax,
        ),
        (
            "[warnings]\ndefault = 'warn'\ndefault = 'error'",
            ConfigErrorKind::Syntax,
        ),
        (
            "[diagnostics]\ndir = 'one'\ndir = 'two'",
            ConfigErrorKind::Syntax,
        ),
        ("[logging]\nlevel = debug", ConfigErrorKind::Syntax),
    ] {
        assert_eq!(tools(text), Err(kind), "{text}");
    }
}

#[test]
fn each_reader_leaves_the_settings_of_the_other_alone() {
    assert_eq!(
        tools("[host.libraries]\nnative_roots = 1"),
        Ok(ToolSettings::default())
    );
    let document = ConfigDocument::read(&b"[toolchain]\nclang = 1"[..]).expect("a document");
    assert!(document.settings().is_ok());
    let document =
        ConfigDocument::read(&b"[host.libraries]\nnative_roots = 1"[..]).expect("a document");
    assert_eq!(
        document.settings().err(),
        Some(ConfigErrorKind::Field(NATIVE_ROOTS))
    );
}

#[test]
fn a_registry_update_keeps_the_settings_of_the_tools() {
    let document = ConfigDocument::read(WHOLE.as_bytes()).expect("a document");
    let before = document.tool_settings();
    let text = document
        .with_registry_value("toolchain.clang", "/tmp/other")
        .expect("an update");
    let updated = ConfigDocument::read(text.as_bytes()).expect("the updated document");
    assert_eq!(updated.tool_settings(), before);
    assert_eq!(
        updated.registry_value("toolchain.clang"),
        Ok(Some("/tmp/other".into()))
    );
}

use super::host_env;
use bn_cli::options::parse_options;

fn options(arguments: &[&str]) -> bn_cli::options::Options {
    parse_options(arguments.iter().map(ToString::to_string), &mut ()).expect("options")
}

#[test]
fn shipped_hosts_are_registered_by_capability_name() {
    let hosts = crate::hosts::default_hosts().instantiate();
    for name in ["Net", "FileSystem", "Exec", "Clock", "Random", "Console"] {
        assert!(hosts.contains_key(name), "missing HOST.{name}");
    }
}

#[test]
fn sandbox_root_that_cannot_be_opened_is_a_configuration_error() {
    let missing = std::env::temp_dir().join(format!("bn-no-such-root-{}", std::process::id()));
    let sandboxed = options(&[
        "--sandbox",
        "--read-root",
        missing.to_str().expect("UTF-8 path"),
        "file.bn",
    ]);
    let interpreter = crate::options::InterpreterOptions::default();
    let Err(error) = host_env(&sandboxed, &interpreter, vec!["file.bn".into()]) else {
        panic!("missing sandbox root must be rejected");
    };
    assert!(error.contains("root"), "{error}");
    let no_filesystem = crate::options::InterpreterOptions {
        filesystem: false,
        ..interpreter
    };
    assert!(host_env(&options(&["file.bn"]), &no_filesystem, Vec::new()).is_ok());
}

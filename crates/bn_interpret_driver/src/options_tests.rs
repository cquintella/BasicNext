use super::InterpreterOptions;
use bn_cli::options::{OutputFormat, parse_options};

fn parse(arguments: &[&str]) -> Result<InterpreterOptions, String> {
    let mut interpreter = InterpreterOptions::default();
    parse_options(arguments.iter().map(ToString::to_string), &mut interpreter)?;
    Ok(interpreter)
}

#[test]
fn interpreter_options_are_parsed_by_the_interpreter_only() {
    let parsed = parse(&[
        "--trace",
        "--no-filesystem",
        "--jupyter-stdin",
        "--format",
        "json",
        "x.bn",
    ])
    .expect("interpreter options");
    assert!(parsed.trace && !parsed.filesystem && parsed.jupyter_stdin);
    assert_eq!(parsed.output_format, OutputFormat::Json);
    assert!(parse(&["--format", "xml", "x.bn"]).is_err());
    // A compiler option is unknown to the interpreter.
    assert!(parse(&["--target", "native", "x.bn"]).is_err());
    assert!(parse(&["--emit", "ir", "x.bn"]).is_err());
    // Without the extension, an interpreter option is unknown (bnc).
    assert!(parse_options(["--trace", "x.bn"].iter().map(ToString::to_string), &mut ()).is_err());
    assert!(
        parse_options(
            ["--ffi-path", "/opt/lib", "x.bn"]
                .iter()
                .map(ToString::to_string),
            &mut ()
        )
        .is_err()
    );
}

#[test]
fn ffi_path_is_repeatable_and_ordered_in_interpreter() {
    let parsed = parse(&[
        "--ffi-path",
        "/usr/local/lib",
        "--ffi-path",
        "/opt/lib",
        "x.bn",
    ])
    .expect("ffi path flags");
    assert_eq!(
        parsed.ffi_paths,
        vec![
            std::path::PathBuf::from("/usr/local/lib"),
            std::path::PathBuf::from("/opt/lib")
        ]
    );
}

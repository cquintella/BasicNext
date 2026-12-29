// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! The `bnc` entry point end to end in process: options, the build stages,
//! the artifact flags and each failure by its exit code (1 for the
//! program, 2 for the tool) and the companion process log.

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::cli::main;

static SEQUENCE: AtomicU64 = AtomicU64::new(0);

const VERSION: &str = "bnc test";
const LANGUAGE_ERROR: u8 = 1;
const TOOL_ERROR: u8 = 2;

const HELLO: &str = "FUNCTION Start() AS VOID\n    PRINT \"hello from bnc\"\nEND FUNCTION\n";
const UNUSED: &str =
    "FUNCTION Start() AS VOID\n    LET unused AS INT32 = 1\n    PRINT \"hi\"\nEND FUNCTION\n";
const ILL_TYPED: &str = "FUNCTION Start() AS VOID\n    LET x AS INT32 = \"text\"\nEND FUNCTION\n";

/// A private directory with one source file, removed on drop.
struct Project {
    dir: PathBuf,
}

impl Project {
    fn new(label: &str, source: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "bn-compile-driver-{label}-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).expect("project directory");
        std::fs::write(dir.join("main.bn"), source).expect("source");
        Self { dir }
    }

    fn source(&self) -> String {
        self.path("main.bn")
    }

    fn path(&self, name: &str) -> String {
        self.dir.join(name).display().to_string()
    }

    fn product(&self) -> String {
        self.path(&format!("prog{}", std::env::consts::EXE_SUFFIX))
    }

    fn log(&self) -> PathBuf {
        PathBuf::from(format!("{}.bnbuild.log", self.product()))
    }

    /// No build directory is left beside the source.
    fn assert_no_build_dir(&self) {
        let leftovers: Vec<_> = std::fs::read_dir(&self.dir)
            .unwrap()
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| name.contains(".bnbuild-"))
            .collect();
        assert!(
            leftovers.is_empty(),
            "build directories left: {leftovers:?}"
        );
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn bnc(arguments: &[&str]) -> ExitCode {
    main(VERSION, arguments.iter().map(ToString::to_string).collect())
}

fn run(product: &str) -> String {
    let output = std::process::Command::new(product)
        .output()
        .expect("run the product");
    assert!(output.status.success(), "{output:?}");
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn log_text(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

#[test]
fn no_arguments_help_and_version_answer_without_building() {
    assert_eq!(bnc(&[]), ExitCode::from(TOOL_ERROR));
    assert_eq!(bnc(&["--help"]), ExitCode::SUCCESS);
    assert_eq!(bnc(&["-h"]), ExitCode::SUCCESS);
    assert_eq!(bnc(&["--version"]), ExitCode::SUCCESS);
    assert_eq!(bnc(&["-V"]), ExitCode::SUCCESS);
}

#[test]
fn an_option_error_is_a_tool_error() {
    assert_eq!(
        bnc(&["--opt", "fast", "main.bn"]),
        ExitCode::from(TOOL_ERROR)
    );
    assert_eq!(
        bnc(&["--cpu", "z80", "main.bn"]),
        ExitCode::from(TOOL_ERROR)
    );
}

#[test]
fn a_missing_source_is_a_tool_error() {
    let project = Project::new("missing", HELLO);
    let absent = project.path("absent.bn");
    assert_eq!(
        bnc(&["-o", &project.product(), &absent]),
        ExitCode::from(TOOL_ERROR)
    );
    assert!(!Path::new(&project.product()).exists());
}

#[test]
fn a_build_links_a_program_that_runs_and_logs_the_runtime_owner() {
    let project = Project::new("hello", HELLO);
    let product = project.product();
    assert_eq!(bnc(&["-o", &product, &project.source()]), ExitCode::SUCCESS);
    assert_eq!(run(&product).trim_end(), "hello from bnc");
    let log = log_text(&project.log());
    for event in [
        "phase=pipeline event=start",
        "phase=frontend event=success",
        "phase=validate_for event=success",
        "phase=llvm_emit event=success",
        "phase=link event=runtime-owner",
        "phase=link event=success",
        "phase=pipeline event=end",
    ] {
        assert!(log.contains(event), "{event} in\n{log}");
    }
    assert!(
        log.contains("string=") && log.contains("(bn_rt_str_release)"),
        "{log}"
    );
    project.assert_no_build_dir();
}

#[test]
fn optimization_debug_and_cpu_flags_each_produce_a_running_program() {
    for flags in [
        &["--opt", "none"][..],
        &["--opt", "3"],
        &["--opt", "s"],
        &["-g"],
        &["--cpu", "native"],
        &["--cpu", "generic", "--target", "native"],
    ] {
        let project = Project::new("flags", HELLO);
        let product = project.product();
        let mut arguments: Vec<&str> = flags.to_vec();
        let source = project.source();
        arguments.extend(["-o", &product, &source]);
        assert_eq!(bnc(&arguments), ExitCode::SUCCESS, "{flags:?}");
        assert_eq!(run(&product).trim_end(), "hello from bnc", "{flags:?}");
        project.assert_no_build_dir();
    }
}

#[test]
fn a_debug_level_log_records_the_clang_command_line() {
    let project = Project::new("debug-log", HELLO);
    let product = project.product();
    let source = project.source();
    assert_eq!(
        bnc(&["--log-level", "debug", "-o", &product, &source]),
        ExitCode::SUCCESS
    );
    let log = log_text(&project.log());
    assert!(log.contains("phase=external event=invoke"), "{log}");
    assert!(log.contains("tool=clang"), "{log}");
    assert!(log.contains("phase=config event=snapshot"), "{log}");
    assert!(log.contains("phase=frontend event=modules"), "{log}");
}

#[test]
fn emit_llvm_writes_the_module_and_links_nothing() {
    let project = Project::new("emit-llvm", HELLO);
    let module = project.path("main.ll");
    assert_eq!(
        bnc(&["--emit", "llvm", "-o", &module, &project.source()]),
        ExitCode::SUCCESS
    );
    let text = std::fs::read_to_string(&module).expect("module written");
    assert!(text.contains("define i32 @main"), "{text}");
    assert!(!Path::new(&project.product()).exists());
}

#[test]
fn emit_frontend_artifacts_compile_nothing() {
    for emit in ["tokens", "ast", "typed-ast", "ir"] {
        let project = Project::new("emit-frontend", HELLO);
        let artifact = project.path("artifact.txt");
        assert_eq!(
            bnc(&["--emit", emit, "-o", &artifact, &project.source()]),
            ExitCode::SUCCESS,
            "{emit}"
        );
        let text = std::fs::read_to_string(&artifact).expect("artifact written");
        assert!(!text.is_empty(), "{emit}");
    }
}

#[test]
fn an_explicit_log_file_is_written_and_no_log_writes_none() {
    let project = Project::new("log-file", HELLO);
    let product = project.product();
    let source = project.source();
    let explicit = project.path("logs/build.log");
    assert_eq!(
        bnc(&["--log-file", &explicit, "-o", &product, &source]),
        ExitCode::SUCCESS
    );
    assert!(log_text(Path::new(&explicit)).contains("phase=pipeline event=end"));
    assert!(!project.log().exists(), "the companion is not written");

    std::fs::remove_file(&product).unwrap();
    assert_eq!(
        bnc(&["--no-log", "-o", &product, &source]),
        ExitCode::SUCCESS
    );
    assert!(!project.log().exists());
}

#[test]
fn a_log_file_that_is_the_product_is_a_tool_error() {
    let project = Project::new("log-is-product", HELLO);
    let product = project.product();
    assert_eq!(
        bnc(&["--log-file", &product, "-o", &product, &project.source()]),
        ExitCode::from(TOOL_ERROR)
    );
    assert!(!Path::new(&product).exists());
}

#[test]
fn an_ill_typed_program_is_a_language_error_logged_as_a_frontend_failure() {
    let project = Project::new("ill-typed", ILL_TYPED);
    let product = project.product();
    assert_eq!(
        bnc(&["-o", &product, &project.source()]),
        ExitCode::from(LANGUAGE_ERROR)
    );
    assert!(!Path::new(&product).exists());
    let log = log_text(&project.log());
    assert!(log.contains("phase=frontend event=fail"), "{log}");
    assert!(
        log.contains("level=error phase=pipeline event=end"),
        "{log}"
    );
}

#[test]
fn a_warning_builds_unless_warnings_are_errors() {
    let project = Project::new("warning", UNUSED);
    let product = project.product();
    let source = project.source();
    assert_eq!(bnc(&["-o", &product, &source]), ExitCode::SUCCESS);
    assert!(log_text(&project.log()).contains("warnings=1"));

    std::fs::remove_file(&product).unwrap();
    assert_eq!(
        bnc(&["--warnings", "errors", "-o", &product, &source]),
        ExitCode::from(LANGUAGE_ERROR)
    );
    assert!(!Path::new(&product).exists());
    assert!(log_text(&project.log()).contains("event=fail detail=warning\\spromoted\\sto\\serror"));
}

#[cfg(unix)]
#[test]
fn an_unwritable_product_directory_is_a_link_failure() {
    let project = Project::new("unwritable", HELLO);
    let product = project.path("absent-dir/prog");
    let log = project.path("build.log");
    assert_eq!(
        bnc(&["--log-file", &log, "-o", &product, &project.source()]),
        ExitCode::from(TOOL_ERROR)
    );
    let text = log_text(Path::new(&log));
    assert!(text.contains("phase=link event=fail"), "{text}");
    project.assert_no_build_dir();
}

/// A library module whose `.binding` names an archive no search path holds.
const ABSENT_MODULE: &str = "EXPORT CLASS Probe\n    PUBLIC STATIC FUNCTION Write() AS VOID OR Error\n    END FUNCTION\nEND CLASS\n";
const ABSENT_BINDING: &str = "binding\t2\nabi\t0\narchive\tbn_absent_probe\n";
const ABSENT_PROGRAM: &str = "IMPORT BNAbsent AS Abi\nFUNCTION Start() AS VOID\n    LET wrote AS VOID OR Error = Abi.Probe.Write()\n    IF wrote IS Error THEN\n        RETURN\n    END IF\nEND FUNCTION\n";

#[test]
fn a_native_archive_no_search_path_holds_is_a_tool_error_before_clang() {
    let project = Project::new("absent-archive", ABSENT_PROGRAM);
    std::fs::write(project.dir.join("BNAbsent.bn"), ABSENT_MODULE).unwrap();
    std::fs::write(project.dir.join("BNAbsent.binding"), ABSENT_BINDING).unwrap();
    let product = project.product();
    let modules = project.dir.display().to_string();
    assert_eq!(
        bnc(&["--module-path", &modules, "-o", &product, &project.source()]),
        ExitCode::from(TOOL_ERROR)
    );
    assert!(!Path::new(&product).exists());
    let log = log_text(&project.log());
    assert!(log.contains("phase=link event=start"), "{log}");
    assert!(log.contains("phase=link event=fail"), "{log}");
    assert!(!log.contains("event=runtime-owner"), "{log}");
    project.assert_no_build_dir();
}

fn parsed(arguments: &[&str]) -> bn_cli::options::Options {
    let mut build = crate::options::BuildOptions::default();
    let mut options =
        bn_cli::options::parse_options(arguments.iter().map(ToString::to_string), &mut build)
            .expect("options");
    options.emit = build.emit;
    options
}

#[test]
fn the_product_is_the_output_else_the_source_stem_and_none_for_unnamed_llvm() {
    use crate::artifact::product_path;
    assert_eq!(
        product_path(&parsed(&["-o", "out/app", "dir/main.bn"])),
        Some(PathBuf::from("out/app"))
    );
    let stem = format!("main{}", std::env::consts::EXE_SUFFIX);
    assert_eq!(
        product_path(&parsed(&["dir/main.bn"])),
        Some(PathBuf::from(stem))
    );
    assert_eq!(
        product_path(&parsed(&["--emit", "llvm", "dir/main.bn"])),
        None
    );
    assert_eq!(
        product_path(&parsed(&["--emit", "llvm", "-o", "m.ll", "dir/main.bn"])),
        Some(PathBuf::from("m.ll"))
    );
}

#[test]
fn a_build_directory_beside_a_missing_folder_is_an_error() {
    let project = Project::new("build-dir", HELLO);
    let source = project.dir.join("absent/main.bn");
    let error = crate::artifact::BuildDir::beside(&source)
        .err()
        .expect("no folder");
    assert_eq!(error.kind(), std::io::ErrorKind::NotFound);
}

#[test]
fn link_directives_for_an_unknown_os_add_nothing() {
    use bn_llvm::{LinkKind, LinkRequirement, Platform};
    let links = [LinkRequirement {
        platform: Platform::Linux,
        kind: LinkKind::Library,
        name: "dl".into(),
    }];
    assert!(crate::artifact::link_requirement_args_for_os(&links, "plan9").is_empty());
    assert!(crate::artifact::dead_code_link_args_for_os("plan9").contains(&"-Wl,--gc-sections"));
    assert!(crate::artifact::native_runtime_link_args_for_os("plan9").is_empty());
    assert!(crate::artifact::native_program_link_args_for_os("plan9").is_empty());
}

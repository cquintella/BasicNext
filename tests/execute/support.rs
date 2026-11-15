// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

use std::{
    fs,
    io::Cursor,
    path::{Path, PathBuf},
    process::Command,
    sync::{
        Mutex, OnceLock,
        atomic::{AtomicU64, Ordering},
    },
};

pub(crate) use bn_frontend::lowering::lower_graph;
pub(crate) use bn_frontend::module_graph::load;
pub(crate) use bn_frontend::semantic::analyze_modules;
pub(crate) use bn_interp::{HostEnv, execute_with_host, execute_with_host_debug};
pub(crate) use bn_interpret_driver::environment::HostEnvDefaults;

/// A fixed-clock host with the providers `bn` ships.
pub(crate) fn fixed(arguments: Vec<String>, timestamp_ms: i64, monotonic_ns: i64) -> HostEnv {
    HostEnv::fixed(arguments, timestamp_ms, monotonic_ns).with_default_providers()
}

pub(crate) fn run(source_text: &str, input: &str) -> Result<(u8, String), bn_diag::Diagnostic> {
    run_with_host(source_text, input, &fixed(vec!["runtime.bn".into()], 0, 0))
}

#[expect(
    clippy::unwrap_in_result,
    reason = "test helper: a failed set-up is a failed test"
)]
pub(crate) fn run_with_host(
    source_text: &str,
    input: &str,
    host: &HostEnv,
) -> Result<(u8, String), bn_diag::Diagnostic> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let path = std::env::temp_dir().join(format!(
        "basicnext-runtime-{}-{}.bn",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    fs::write(&path, source_text).expect("write temporary source");
    let result = run_loaded(path.to_str().expect("utf-8 path"), input, host);
    let _ = fs::remove_file(&path);
    result
}

pub(crate) fn run_path(path: &str) -> Result<(u8, String), bn_diag::Diagnostic> {
    run_loaded(path, "", &fixed(vec![path.into()], 0, 0))
}

pub(crate) fn unique_temp(suffix: &str) -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    std::env::temp_dir().join(format!(
        "basicnext-{}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed),
        suffix
    ))
}

pub(crate) fn bn_path(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "\\\\")
}

#[expect(
    clippy::unwrap_in_result,
    reason = "test helper: a failed set-up is a failed test"
)]
pub(crate) fn run_loaded(
    path: &str,
    input: &str,
    host: &HostEnv,
) -> Result<(u8, String), bn_diag::Diagnostic> {
    let graph = load(path).map_err(|error| *error.diagnostic)?;
    let models = analyze_modules(&graph).map_err(|error| *error.diagnostic)?;
    let module = lower_graph(&graph, &models)?;
    let mut input = Cursor::new(input.as_bytes());
    let mut output = Vec::new();
    let code = execute_with_host(&module, &mut input, &mut output, host)?;
    Ok((code, String::from_utf8(output).expect("UTF-8 output")))
}

pub(crate) fn run_loaded_debug(
    path: &str,
    host: &HostEnv,
    events: &mut Vec<(String, usize)>,
) -> Result<(), bn_diag::Diagnostic> {
    let graph = load(path).map_err(|error| *error.diagnostic)?;
    let models = analyze_modules(&graph).map_err(|error| *error.diagnostic)?;
    let module = lower_graph(&graph, &models)?;
    let mut input = Cursor::new(Vec::<u8>::new());
    let mut output = Vec::new();
    let mut hook = |function: &str, span: bn_source::Span| {
        events.push((function.to_owned(), span.start.line));
    };
    execute_with_host_debug(&module, &mut input, &mut output, host, &mut hook)?;
    Ok(())
}

pub(crate) struct InjectedDataProvider;
pub(crate) static NEXT_PROVIDER: AtomicU64 = AtomicU64::new(0);

impl bn_interpret_driver::environment::CsvProvider for InjectedDataProvider {
    fn read_csv(
        &self,
        _text: &str,
        _separator: char,
    ) -> Result<Vec<Vec<String>>, bn_interpret_driver::environment::DataFailure> {
        Ok(vec![vec![String::from("provided")]])
    }
}

/// Serialize HOST.Exec acceptance tests: parallel rustc/spawn storms were
/// falsely tripping the 60s Exec timeout under load.
pub(crate) fn host_exec_test_lock() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(()))
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

pub(crate) fn build_host_exec_helper() -> PathBuf {
    static HELPER: OnceLock<PathBuf> = OnceLock::new();
    HELPER
        .get_or_init(|| {
            let helper = unique_temp("host-exec-helper-shared");
            let status = Command::new("rustc")
                .args(["--edition=2021", "tests/fixtures/host_exec_helper.rs", "-o"])
                .arg(&helper)
                .status()
                .expect("spawn rustc for host_exec_helper");
            assert!(status.success(), "rustc must build host_exec_helper");
            helper
        })
        .clone()
}

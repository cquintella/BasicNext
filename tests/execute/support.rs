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

fn extract_floats(val: &bn_value::Value) -> Vec<f64> {
    match val {
        bn_value::Value::Vector(elems) => elems
            .iter()
            .map(|e| match e {
                bn_value::Value::Integer(i, _) => *i as f64,
                bn_value::Value::Float(f, _) => *f,
                _ => 0.0,
            })
            .collect(),
        _ => Vec::new(),
    }
}

struct TestMathProvider;

impl bn_interp::provider::Provider for TestMathProvider {
    fn call(
        &mut self,
        _core: &mut dyn bn_interp::provider::CoreContext,
        member: &str,
        arguments: Vec<bn_value::Value>,
        span: bn_source::Span,
    ) -> Result<bn_value::Value, bn_diag::Diagnostic> {
        match member {
            "SQRT" => {
                if let Some(bn_value::Value::Float(f, kind)) = arguments.first() {
                    Ok(bn_value::Value::Float(f.sqrt(), *kind))
                } else {
                    Ok(bn_value::Value::Float(0.0, bn_types::FloatType::Float64))
                }
            }
            "ROUND" => {
                let val = match arguments.first() {
                    Some(bn_value::Value::Float(f, _)) => *f,
                    Some(bn_value::Value::Integer(i, _)) => *i as f64,
                    _ => 0.0,
                };
                let digits = match arguments.get(1) {
                    Some(bn_value::Value::Integer(i, _)) => *i as i32,
                    Some(bn_value::Value::Float(f, _)) => *f as i32,
                    _ => 0,
                };
                let factor = 10f64.powi(digits);
                let rounded = (val * factor).round() / factor;
                Ok(bn_value::Value::Float(
                    rounded,
                    bn_types::FloatType::Float64,
                ))
            }
            "EXP" => {
                let val = match arguments.first() {
                    Some(bn_value::Value::Float(f, _)) => *f,
                    Some(bn_value::Value::Integer(i, _)) => *i as f64,
                    _ => 0.0,
                };
                Ok(bn_value::Value::Float(
                    val.exp(),
                    bn_types::FloatType::Float64,
                ))
            }
            "LOG2" => {
                let val = match arguments.first() {
                    Some(bn_value::Value::Float(f, _)) => *f,
                    Some(bn_value::Value::Integer(i, _)) => *i as f64,
                    _ => 0.0,
                };
                Ok(bn_value::Value::Float(
                    val.log2(),
                    bn_types::FloatType::Float64,
                ))
            }
            "ATAN2" => {
                let y = match arguments.first() {
                    Some(bn_value::Value::Float(f, _)) => *f,
                    Some(bn_value::Value::Integer(i, _)) => *i as f64,
                    _ => 0.0,
                };
                let x = match arguments.get(1) {
                    Some(bn_value::Value::Float(f, _)) => *f,
                    Some(bn_value::Value::Integer(i, _)) => *i as f64,
                    _ => 0.0,
                };
                Ok(bn_value::Value::Float(
                    y.atan2(x),
                    bn_types::FloatType::Float64,
                ))
            }
            "HYPOT" => {
                let a = match arguments.first() {
                    Some(bn_value::Value::Float(f, _)) => *f,
                    Some(bn_value::Value::Integer(i, _)) => *i as f64,
                    _ => 0.0,
                };
                let b = match arguments.get(1) {
                    Some(bn_value::Value::Float(f, _)) => *f,
                    Some(bn_value::Value::Integer(i, _)) => *i as f64,
                    _ => 0.0,
                };
                Ok(bn_value::Value::Float(
                    a.hypot(b),
                    bn_types::FloatType::Float64,
                ))
            }
            "FMA" => {
                let a = match arguments.first() {
                    Some(bn_value::Value::Float(f, _)) => *f,
                    Some(bn_value::Value::Integer(i, _)) => *i as f64,
                    _ => 0.0,
                };
                let b = match arguments.get(1) {
                    Some(bn_value::Value::Float(f, _)) => *f,
                    Some(bn_value::Value::Integer(i, _)) => *i as f64,
                    _ => 0.0,
                };
                let c = match arguments.get(2) {
                    Some(bn_value::Value::Float(f, _)) => *f,
                    Some(bn_value::Value::Integer(i, _)) => *i as f64,
                    _ => 0.0,
                };
                Ok(bn_value::Value::Float(
                    a.mul_add(b, c),
                    bn_types::FloatType::Float64,
                ))
            }
            "VAL" => {
                let s = match arguments.first() {
                    Some(bn_value::Value::String(s)) => s.trim().replace(',', "."),
                    _ => String::new(),
                };
                let f = s.parse::<f64>().unwrap_or(0.0);
                Ok(bn_value::Value::Float(f, bn_types::FloatType::Float64))
            }
            "MEAN" => {
                let nums = arguments.first().map(extract_floats).unwrap_or_default();
                let sum: f64 = nums.iter().sum();
                let mean = if nums.is_empty() {
                    0.0
                } else {
                    sum / nums.len() as f64
                };
                Ok(bn_value::Value::Float(mean, bn_types::FloatType::Float64))
            }
            "MEDIAN" => {
                let mut nums = arguments.first().map(extract_floats).unwrap_or_default();
                nums.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
                let median = if nums.is_empty() {
                    0.0
                } else if nums.len() % 2 == 1 {
                    nums[nums.len() / 2]
                } else {
                    (nums[nums.len() / 2 - 1] + nums[nums.len() / 2]) / 2.0
                };
                Ok(bn_value::Value::Float(median, bn_types::FloatType::Float64))
            }
            "MODE" => {
                let nums = arguments.first().map(extract_floats).unwrap_or_default();
                let mut counts = std::collections::BTreeMap::new();
                for &n in &nums {
                    *counts.entry(n.to_bits()).or_insert(0) += 1;
                }
                let mut max_count = 0;
                let mut mode_val = None;
                for (&bits, &count) in &counts {
                    if count > max_count {
                        max_count = count;
                        mode_val = Some(f64::from_bits(bits));
                    }
                }
                match mode_val {
                    Some(m) if max_count > 1 => {
                        Ok(bn_value::Value::Float(m, bn_types::FloatType::Float64))
                    }
                    _ => Ok(bn_value::Value::NotAvailable),
                }
            }
            "RANGE" => {
                let nums = arguments.first().map(extract_floats).unwrap_or_default();
                let min = nums.iter().copied().fold(f64::INFINITY, f64::min);
                let max = nums.iter().copied().fold(f64::NEG_INFINITY, f64::max);
                let range = if nums.is_empty() { 0.0 } else { max - min };
                Ok(bn_value::Value::Float(range, bn_types::FloatType::Float64))
            }
            "TODATE" => {
                if let Some(bn_value::Value::Integer(ms, _)) = arguments.first() {
                    let (days, _) = bn_core_text::civil::split(*ms as i64).unwrap_or((0, 0));
                    Ok(bn_value::Value::Date(days))
                } else {
                    Ok(bn_value::Value::Date(0))
                }
            }
            "TOTIME" => {
                if let Some(bn_value::Value::Integer(ms, _)) = arguments.first() {
                    let (_, millis) = bn_core_text::civil::split(*ms as i64).unwrap_or((0, 0));
                    Ok(bn_value::Value::Time(millis))
                } else {
                    Ok(bn_value::Value::Time(0))
                }
            }
            "TOTIMESTAMP" => {
                if let (Some(bn_value::Value::Date(days)), Some(bn_value::Value::Time(millis))) =
                    (arguments.get(0), arguments.get(1))
                {
                    let ts = bn_core_text::civil::totimestamp(*days, *millis as i32);
                    Ok(bn_value::Value::Integer(
                        ts as i128,
                        bn_types::IntegerType::Int64,
                    ))
                } else {
                    Ok(bn_value::Value::Integer(0, bn_types::IntegerType::Int64))
                }
            }
            "TOHOUR" => {
                if let Some(bn_value::Value::Integer(ms, _)) = arguments.first() {
                    let (_, millis) = bn_core_text::civil::split(*ms as i64).unwrap_or((0, 0));
                    let (hour, _, _, _) = bn_core_text::civil::civil_time(millis);
                    Ok(bn_value::Value::Integer(
                        hour as i128,
                        bn_types::IntegerType::Int32,
                    ))
                } else {
                    Ok(bn_value::Value::Integer(0, bn_types::IntegerType::Int32))
                }
            }
            "TOWEEKDAY" => {
                if let Some(bn_value::Value::Integer(ms, _)) = arguments.first() {
                    let (days, _) = bn_core_text::civil::split(*ms as i64).unwrap_or((0, 0));
                    let weekday = ((days + 3).rem_euclid(7) + 1) as i128;
                    Ok(bn_value::Value::Integer(
                        weekday,
                        bn_types::IntegerType::Int32,
                    ))
                } else {
                    Ok(bn_value::Value::Integer(0, bn_types::IntegerType::Int32))
                }
            }
            _ => Err(bn_interp::runtime_error(
                bn_diag::DiagId::LIBRARY_PROVIDER_UNAVAILABLE,
                format!("BNMath.{member} not implemented in test harness"),
                span,
            )),
        }
    }
}

/// A fixed-clock host with the providers `bn` ships.
pub(crate) fn fixed(arguments: Vec<String>, timestamp_ms: i64, monotonic_ns: i64) -> HostEnv {
    let mut libraries = bn_interp::provider::Providers::default();
    libraries.register("BNMath", std::sync::Arc::new(|| Box::new(TestMathProvider)));
    HostEnv::fixed(arguments, timestamp_ms, monotonic_ns)
        .with_default_providers()
        .with_libraries(libraries)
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

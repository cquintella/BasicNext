// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

use std::{
    fs,
    hash::{Hash, Hasher},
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

/// A BN numeric argument as `FLOAT64`; 0.0 when absent or not numeric.
fn float_argument(arguments: &[bn_value::Value], index: usize) -> f64 {
    arguments.get(index).map_or(0.0, value_as_float)
}

/// `INTEGER` to `FLOAT64` rounds to the nearest double, as the runtime does.
#[expect(
    clippy::cast_precision_loss,
    reason = "INTEGER to FLOAT64 is a rounding conversion in BN"
)]
fn value_as_float(value: &bn_value::Value) -> f64 {
    match value {
        bn_value::Value::Integer(i, _) => *i as f64,
        bn_value::Value::Float(f, _) => *f,
        _ => 0.0,
    }
}

/// The digits argument of `ROUND`: an integer, or a float truncated toward zero.
#[expect(
    clippy::cast_possible_truncation,
    reason = "FLOAT64 to INT32 saturates, the digits of ROUND are small"
)]
fn digits_argument(arguments: &[bn_value::Value]) -> i32 {
    match arguments.get(1) {
        Some(bn_value::Value::Integer(i, _)) => i32::try_from(*i).unwrap_or(0),
        Some(bn_value::Value::Float(f, _)) => *f as i32,
        _ => 0,
    }
}

fn extract_floats(val: &bn_value::Value) -> Vec<f64> {
    match val {
        bn_value::Value::Vector(elems) => elems.iter().map(value_as_float).collect(),
        _ => Vec::new(),
    }
}

/// The first argument as a millisecond timestamp split into day and time.
fn civil_argument(arguments: &[bn_value::Value]) -> Option<(i32, u32)> {
    match arguments.first() {
        Some(bn_value::Value::Integer(ms, _)) => i64::try_from(*ms)
            .ok()
            .and_then(bn_core_text::civil::split)
            .or(Some((0, 0))),
        _ => None,
    }
}

fn float64(value: f64) -> bn_value::Value {
    bn_value::Value::Float(value, bn_types::FloatType::Float64)
}

struct TestMathProvider;

impl TestMathProvider {
    fn numeric(member: &str, arguments: &[bn_value::Value]) -> Option<bn_value::Value> {
        let first = float_argument(arguments, 0);
        let second = float_argument(arguments, 1);
        Some(match member {
            "SQRT" => match arguments.first() {
                Some(bn_value::Value::Float(f, kind)) => bn_value::Value::Float(f.sqrt(), *kind),
                _ => float64(0.0),
            },
            "ROUND" => {
                let factor = 10f64.powi(digits_argument(arguments));
                float64((first * factor).round() / factor)
            }
            "EXP" => float64(first.exp()),
            "LOG2" => float64(first.log2()),
            "ATAN2" => float64(first.atan2(second)),
            "HYPOT" => float64(first.hypot(second)),
            "FMA" => float64(first.mul_add(second, float_argument(arguments, 2))),
            "VAL" => {
                let s = match arguments.first() {
                    Some(bn_value::Value::String(s)) => s.trim().replace(',', "."),
                    _ => String::new(),
                };
                float64(s.parse::<f64>().unwrap_or(0.0))
            }
            _ => return None,
        })
    }

    fn statistic(member: &str, arguments: &[bn_value::Value]) -> Option<bn_value::Value> {
        let mut nums = arguments.first().map(extract_floats).unwrap_or_default();
        Some(match member {
            "MEAN" => {
                let sum: f64 = nums.iter().sum();
                match u32::try_from(nums.len()) {
                    Ok(0) | Err(_) => float64(0.0),
                    Ok(count) => float64(sum / f64::from(count)),
                }
            }
            "MEDIAN" => {
                nums.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
                let median = if nums.is_empty() {
                    0.0
                } else if nums.len() % 2 == 1 {
                    nums[nums.len() / 2]
                } else {
                    f64::midpoint(nums[nums.len() / 2 - 1], nums[nums.len() / 2])
                };
                float64(median)
            }
            "MODE" => {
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
                    Some(m) if max_count > 1 => float64(m),
                    _ => bn_value::Value::NotAvailable,
                }
            }
            "RANGE" => {
                let min = nums.iter().copied().fold(f64::INFINITY, f64::min);
                let max = nums.iter().copied().fold(f64::NEG_INFINITY, f64::max);
                float64(if nums.is_empty() { 0.0 } else { max - min })
            }
            _ => return None,
        })
    }

    fn civil(member: &str, arguments: &[bn_value::Value]) -> Option<bn_value::Value> {
        let int32 = |value: i128| bn_value::Value::Integer(value, bn_types::IntegerType::Int32);
        Some(match member {
            "TODATE" => {
                bn_value::Value::Date(civil_argument(arguments).map_or(0, |(days, _)| days))
            }
            "TOTIME" => {
                bn_value::Value::Time(civil_argument(arguments).map_or(0, |(_, millis)| millis))
            }
            "TOTIMESTAMP" => {
                let ts = match (arguments.first(), arguments.get(1)) {
                    (Some(bn_value::Value::Date(days)), Some(bn_value::Value::Time(millis))) => {
                        i32::try_from(*millis)
                            .map_or(0, |millis| bn_core_text::civil::totimestamp(*days, millis))
                    }
                    _ => 0,
                };
                bn_value::Value::Integer(i128::from(ts), bn_types::IntegerType::Int64)
            }
            "TOHOUR" => int32(civil_argument(arguments).map_or(0, |(_, millis)| {
                let (hour, _, _, _) = bn_core_text::civil::civil_time(millis);
                i128::from(hour)
            })),
            "TOWEEKDAY" => int32(
                civil_argument(arguments)
                    .map_or(0, |(days, _)| i128::from((days + 3).rem_euclid(7) + 1)),
            ),
            _ => return None,
        })
    }
}

impl bn_interp::provider::Provider for TestMathProvider {
    fn call(
        &mut self,
        _core: &mut dyn bn_interp::provider::CoreContext,
        member: &str,
        arguments: Vec<bn_value::Value>,
        span: bn_source::Span,
    ) -> Result<bn_value::Value, bn_diag::Diagnostic> {
        Self::numeric(member, &arguments)
            .or_else(|| Self::statistic(member, &arguments))
            .or_else(|| Self::civil(member, &arguments))
            .ok_or_else(|| {
                bn_interp::runtime_error(
                    bn_diag::DiagId::LIBRARY_PROVIDER_UNAVAILABLE,
                    format!("BNMath.{member} not implemented in test harness"),
                    span,
                )
            })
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
        events.push((function.to_owned(), span.start().line));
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

/// The helper program, kept in the target folder and built once for each text of
/// its source.
pub(crate) fn build_host_exec_helper() -> PathBuf {
    static HELPER: OnceLock<PathBuf> = OnceLock::new();
    HELPER
        .get_or_init(|| {
            let source = include_bytes!("../fixtures/host_exec_helper.rs");
            let mut hasher = std::hash::DefaultHasher::new();
            source.hash(&mut hasher);
            let folder = PathBuf::from(env!("CARGO_TARGET_TMPDIR"));
            let name = format!("host-exec-helper-{:016x}", hasher.finish());
            let helper = folder.join(format!("{name}{}", std::env::consts::EXE_SUFFIX));
            if helper.is_file() {
                return helper;
            }
            // Built aside and renamed: another run never sees half a program.
            let building = folder.join(format!("{name}-{}", std::process::id()));
            let status = Command::new("rustc")
                .args(["--edition=2021", "tests/fixtures/host_exec_helper.rs", "-o"])
                .arg(&building)
                .status()
                .expect("spawn rustc for host_exec_helper");
            assert!(status.success(), "rustc must build host_exec_helper");
            if let Err(error) = fs::rename(&building, &helper) {
                // Windows refuses it while another run executes the same program.
                assert!(helper.is_file(), "install host_exec_helper: {error}");
                fs::remove_file(&building).expect("remove the second host_exec_helper");
            }
            helper
        })
        .clone()
}

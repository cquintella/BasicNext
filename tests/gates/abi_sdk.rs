// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Native provider SDK boundary gate (`ABI-DEPS-1`):
//! 1. The normal dependency closure of `bn_abi` and of the core conformance
//!    provider package (`bn_distribution`) embeds no core runtime (`bn_rt`),
//!    native backend (`bn_llvm`), compiler driver or frontend crate.
//! 2. A standalone provider built against the delivered SDK header (`bn_abi.h`)
//!    and the published conformance provider archives define no core runtime
//!    symbol (`bn_rt_*`, `bn_report_*`, `bn_abi_verify_layout`) and import no
//!    undeclared `bn_*` symbol outside `SDK_PUBLIC_CORE_IMPORTS` in
//!    `crates/bn_abi/src/lib.rs`.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use super::support::TestDir;

const FORBIDDEN_IN_BN_ABI_CLOSURE: &[&str] = &[
    "bn_rt",
    "bn_runtime",
    "bn_llvm",
    "bn_frontend",
    "bn_interp",
    "bn_ir",
    "bn_compile_driver",
    "bn_interpret_driver",
    "bn_lsp",
    "bn_dap",
];

const FORBIDDEN_IN_PROVIDER_CLOSURE: &[&str] = &[
    "bn_rt",
    "bn_llvm",
    "bn_frontend",
    "bn_compile_driver",
    "bn_interpret_driver",
    "bn_lsp",
    "bn_dap",
];

fn workspace_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn profile_dir() -> PathBuf {
    let root = workspace_root();
    let debug = root.join("target/debug");
    if debug.join("bn_abi.h").is_file() {
        return debug;
    }
    let release = root.join("target/release");
    if release.join("bn_abi.h").is_file() {
        return release;
    }
    debug
}

fn sdk_public_core_imports(root: &Path) -> BTreeSet<String> {
    let lib_rs = fs::read_to_string(root.join("crates/bn_abi/src/lib.rs"))
        .expect("read crates/bn_abi/src/lib.rs");
    let marker = "pub const SDK_PUBLIC_CORE_IMPORTS: &[&str] = &[";
    let start = lib_rs
        .find(marker)
        .unwrap_or_else(|| panic!("crates/bn_abi/src/lib.rs does not declare {marker}"));
    let rest = &lib_rs[start + marker.len()..];
    let end = rest
        .find("];")
        .expect("SDK_PUBLIC_CORE_IMPORTS closing bracket");
    let body = &rest[..end];
    let mut imports = BTreeSet::new();
    for line in body.lines() {
        let trimmed = line.trim().trim_end_matches(',');
        if let Some(symbol) = trimmed.strip_prefix('"').and_then(|s| s.strip_suffix('"')) {
            imports.insert(symbol.to_owned());
        }
    }
    assert!(
        !imports.is_empty(),
        "SDK_PUBLIC_CORE_IMPORTS in crates/bn_abi/src/lib.rs is empty"
    );
    imports
}

fn check_dependency_closure(
    package: &str,
    tree_output: &str,
    forbidden: &[&str],
) -> Result<(), String> {
    for line in tree_output.lines() {
        let Some(crate_name) = line.split_whitespace().next() else {
            continue;
        };
        if forbidden.contains(&crate_name) {
            return Err(format!(
                "package `{package}` normal dependency closure embeds forbidden core crate `{crate_name}` (`{line}`)"
            ));
        }
    }
    Ok(())
}

fn cargo_normal_tree(root: &Path, package: &str) -> String {
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    let output = Command::new(&cargo)
        .current_dir(root)
        .args([
            "tree",
            "--offline",
            "-p",
            package,
            "--edges",
            "normal",
            "--prefix",
            "none",
        ])
        .output()
        .expect("run cargo tree");
    assert!(
        output.status.success(),
        "cargo tree -p {package} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn normalize_symbol(raw: &str) -> &str {
    if let Some(stripped) = raw.strip_prefix('_')
        && stripped.starts_with("bn_")
    {
        return stripped;
    }
    raw
}

/// Parses `llvm-nm -P -g` output into `(defined_bn_symbols, undefined_bn_symbols)`.
fn inspect_archive_symbols(archive: &Path) -> (BTreeSet<String>, BTreeSet<String>) {
    let output = Command::new("llvm-nm")
        .args(["-P", "-g"])
        .arg(archive)
        .output()
        .expect("run llvm-nm -P -g");
    assert!(
        output.status.success(),
        "llvm-nm failed on {}: {}",
        archive.display(),
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    let mut defined = BTreeSet::new();
    let mut undefined = BTreeSet::new();
    for line in stdout.lines() {
        let mut parts = line.split_whitespace();
        let (Some(raw_name), Some(kind)) = (parts.next(), parts.next()) else {
            continue;
        };
        if raw_name.ends_with(':') {
            continue;
        }
        let symbol = normalize_symbol(raw_name);
        if !symbol.starts_with("bn_") {
            continue;
        }
        if kind == "U" {
            undefined.insert(symbol.to_owned());
        } else {
            defined.insert(symbol.to_owned());
        }
    }
    (defined, undefined)
}

fn verify_provider_symbols(
    provider_label: &str,
    allowed_defined_prefix: &str,
    defined: &BTreeSet<String>,
    undefined: &BTreeSet<String>,
    allowed_core_imports: &BTreeSet<String>,
) -> Result<(), String> {
    if defined.is_empty() {
        return Err(format!(
            "{provider_label}: archive defines no `{allowed_defined_prefix}` symbol"
        ));
    }
    for symbol in defined {
        if symbol.starts_with("bn_rt_")
            || symbol.starts_with("bn_report_")
            || symbol == "bn_abi_verify_layout"
        {
            return Err(format!(
                "{provider_label}: embedded core runtime definition `{symbol}`"
            ));
        }
        if !symbol.starts_with(allowed_defined_prefix) {
            return Err(format!(
                "{provider_label}: defined symbol `{symbol}` is outside `{allowed_defined_prefix}*`"
            ));
        }
    }
    for symbol in undefined {
        if !allowed_core_imports.contains(symbol) {
            return Err(format!(
                "{provider_label}: undeclared core import `{symbol}`"
            ));
        }
    }
    Ok(())
}

fn compile_standalone_provider_archive(header: &Path, c_source: &Path, archive_out: &Path) {
    let compiler = std::env::var("CC").unwrap_or_else(|_| "clang".to_string());
    let include = header.parent().expect("header directory");
    let object = archive_out.with_extension("o");
    let compile_out = Command::new(&compiler)
        .args([
            "-Wall",
            "-Werror",
            "-Werror=implicit-function-declaration",
            "-c",
        ])
        .arg("-I")
        .arg(include)
        .arg(c_source)
        .arg("-o")
        .arg(&object)
        .output()
        .expect("compile standalone C provider");
    assert!(
        compile_out.status.success(),
        "failed to compile {}: {}",
        c_source.display(),
        String::from_utf8_lossy(&compile_out.stderr)
    );
    let archive_cmd = Command::new("llvm-ar")
        .arg("crs")
        .arg(archive_out)
        .arg(&object)
        .output()
        .expect("archive standalone C provider");
    assert!(
        archive_cmd.status.success(),
        "llvm-ar failed on {}: {}",
        archive_out.display(),
        String::from_utf8_lossy(&archive_cmd.stderr)
    );
}

fn assert_standalone_dependency_closure(root: &Path, temp: &TestDir) {
    let abi_tree = cargo_normal_tree(root, "bn_abi");
    check_dependency_closure("bn_abi", &abi_tree, FORBIDDEN_IN_BN_ABI_CLOSURE)
        .expect("bn_abi dependency closure must stay independent of the runtime and frontend");

    let standalone_crate = temp.join("standalone_provider");
    fs::create_dir_all(standalone_crate.join("src")).expect("create standalone crate src");
    let bn_abi_path = root
        .join("crates/bn_abi")
        .display()
        .to_string()
        .replace('\\', "/");
    fs::write(
        standalone_crate.join("Cargo.toml"),
        format!(
            "[package]\n\
             name = \"bn_standalone_provider\"\n\
             version = \"0.7.0\"\n\
             edition = \"2024\"\n\
             [lib]\n\
             path = \"src/lib.rs\"\n\
             [dependencies]\n\
             bn_abi = {{ path = \"{bn_abi_path}\" }}\n"
        ),
    )
    .expect("write standalone Cargo.toml");
    fs::write(
        standalone_crate.join("src/lib.rs"),
        "use bn_abi::{bn_ctx, report_failure};\n\
         #[must_use]\n\
         pub fn check_failed(ctx: *const bn_ctx) -> i32 {\n\
             report_failure(ctx, 7, \"Standalone.Check\", \"probe\", \"\")\n\
         }\n",
    )
    .expect("write standalone src/lib.rs");
    fs::copy(root.join("Cargo.lock"), standalone_crate.join("Cargo.lock"))
        .expect("copy workspace Cargo.lock");
    let provider_tree = cargo_normal_tree(&standalone_crate, "bn_standalone_provider");
    check_dependency_closure(
        "bn_standalone_provider",
        &provider_tree,
        FORBIDDEN_IN_PROVIDER_CLOSURE,
    )
    .expect(
        "standalone SDK provider normal dependency closure must not embed bn_rt or compiler crates",
    );
    assert!(
        check_dependency_closure(
            "planted",
            "bn_standalone_provider v0.7.0\nbn_rt v0.7.0\n",
            FORBIDDEN_IN_PROVIDER_CLOSURE
        )
        .is_err(),
        "the dependency closure check must reject an embedded bn_rt dependency"
    );
}

fn assert_planted_symbol_violations(
    header: &Path,
    temp: &TestDir,
    allowed_imports: &BTreeSet<String>,
) {
    let bad_runtime_c = temp.join("embedded_runtime.c");
    fs::write(
        &bad_runtime_c,
        "#include \"bn_abi.h\"\n\
         int32_t bn_abi_c_ok(const bn_ctx *ctx) { (void)ctx; return 0; }\n\
         int32_t bn_rt_str_release(const char *s) { (void)s; return 0; }\n",
    )
    .expect("write planted embedded runtime C");
    let bad_runtime_a = temp.join("libembedded_runtime.a");
    compile_standalone_provider_archive(header, &bad_runtime_c, &bad_runtime_a);
    let (bad_rt_def, bad_rt_undef) = inspect_archive_symbols(&bad_runtime_a);
    let rt_err = verify_provider_symbols(
        "planted embedded runtime",
        "bn_abi_c_",
        &bad_rt_def,
        &bad_rt_undef,
        allowed_imports,
    )
    .expect_err("must reject a provider archive that embeds a bn_rt_* definition");
    assert!(
        rt_err.contains("bn_rt_str_release"),
        "expected error to name `bn_rt_str_release`, got: {rt_err}"
    );

    let bad_import_c = temp.join("undeclared_import.c");
    fs::write(
        &bad_import_c,
        "#include \"bn_abi.h\"\n\
         int32_t bn_rt_internal_secret(void);\n\
         int32_t bn_abi_c_bad(const bn_ctx *ctx) { (void)ctx; return bn_rt_internal_secret(); }\n",
    )
    .expect("write planted undeclared import C");
    let bad_import_a = temp.join("libundeclared_import.a");
    compile_standalone_provider_archive(header, &bad_import_c, &bad_import_a);
    let (bad_imp_def, bad_imp_undef) = inspect_archive_symbols(&bad_import_a);
    let imp_err = verify_provider_symbols(
        "planted undeclared import",
        "bn_abi_c_",
        &bad_imp_def,
        &bad_imp_undef,
        allowed_imports,
    )
    .expect_err("must reject a provider archive that imports an undeclared core symbol");
    assert!(
        imp_err.contains("bn_rt_internal_secret"),
        "expected error to name `bn_rt_internal_secret`, got: {imp_err}"
    );
}

#[test]
fn standalone_provider_uses_only_public_core_services() {
    let root = workspace_root();
    let allowed_imports = sdk_public_core_imports(&root);
    assert!(
        allowed_imports.contains("bn_report_set")
            && allowed_imports.contains("bn_abi_verify_layout"),
        "SDK_PUBLIC_CORE_IMPORTS must include the header-declared bn_abi functions"
    );
    let temp = TestDir::new("abi-sdk-gate").expect("create temporary directory");
    assert_standalone_dependency_closure(&root, &temp);

    let profile = profile_dir();
    let header = profile.join("bn_abi.h");
    assert!(
        header.is_file(),
        "generated SDK header missing at {}",
        header.display()
    );
    let standalone_probe_a = temp.join("libstandalone_probe.a");
    compile_standalone_provider_archive(
        &header,
        &root.join("libraries/bn_distribution/abi_c/probe.c"),
        &standalone_probe_a,
    );
    let (probe_def, probe_undef) = inspect_archive_symbols(&standalone_probe_a);
    verify_provider_symbols(
        "standalone probe.c",
        "bn_abi_c_",
        &probe_def,
        &probe_undef,
        &allowed_imports,
    )
    .expect("standalone probe.c must pass the SDK boundary check");

    let standalone_shapes_a = temp.join("libstandalone_shapes.a");
    compile_standalone_provider_archive(
        &header,
        &root.join("libraries/bn_distribution/abi_c/shapes.c"),
        &standalone_shapes_a,
    );
    let (shapes_def, shapes_undef) = inspect_archive_symbols(&standalone_shapes_a);
    verify_provider_symbols(
        "standalone shapes.c",
        "bn_abi_shapes_",
        &shapes_def,
        &shapes_undef,
        &allowed_imports,
    )
    .expect("standalone shapes.c must pass the SDK boundary check");
    assert_planted_symbol_violations(&header, &temp, &allowed_imports);
}

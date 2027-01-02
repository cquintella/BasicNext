// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Native provider SDK boundary gate:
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

/// PE DLLs can have export and import directories without a COFF symbol table.
fn inspect_shared_symbols(library: &Path) -> (BTreeSet<String>, BTreeSet<String>) {
    if !cfg!(windows) {
        return inspect_archive_symbols(library);
    }
    let output = Command::new("llvm-readobj")
        .args(["--coff-exports", "--coff-imports"])
        .arg(library)
        .output()
        .expect("run llvm-readobj on the provider DLL");
    assert!(
        output.status.success(),
        "llvm-readobj failed on {}: {}",
        library.display(),
        String::from_utf8_lossy(&output.stderr),
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    let mut in_export = false;
    let mut defined = BTreeSet::new();
    let mut undefined = BTreeSet::new();
    for line in stdout.lines().map(str::trim) {
        match line {
            "Export {" => in_export = true,
            "}" => in_export = false,
            _ => {
                if in_export
                    && let Some(name) = line.strip_prefix("Name: ")
                    && name.starts_with("bn_")
                {
                    defined.insert(name.to_owned());
                }
                if let Some(name) = line
                    .strip_prefix("Symbol: ")
                    .and_then(|rest| rest.split_whitespace().next())
                    && name.starts_with("bn_")
                {
                    undefined.insert(name.to_owned());
                }
            }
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
    // A library that the host loads links the records, so they bring nothing else.
    let layout_tree = cargo_normal_tree(root, "bn_abi_layout");
    assert_eq!(
        layout_tree.lines().count(),
        1,
        "gate rule ABI-SDK-PUBLIC-SERVICES: bn_abi_layout has a dependency:\n{layout_tree}"
    );
    for file in ["lib.rs", "callback.rs"] {
        let source = fs::read_to_string(root.join("crates/bn_abi_layout/src").join(file))
            .expect("read the ABI records");
        assert!(
            !source.contains("extern \"C\" {") && !source.contains("no_mangle"),
            "gate rule ABI-SDK-PUBLIC-SERVICES: bn_abi_layout/src/{file} imports or exports a symbol"
        );
    }

    let abi_tree = cargo_normal_tree(root, "bn_abi");
    check_dependency_closure("bn_abi", &abi_tree, FORBIDDEN_IN_BN_ABI_CLOSURE)
        .unwrap_or_else(|error| panic!("gate rule ABI-SDK-PUBLIC-SERVICES: {error}"));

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
    .unwrap_or_else(|error| panic!("gate rule ABI-SDK-PUBLIC-SERVICES: {error}"));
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
    let root = crate::support::gate_root();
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
    .unwrap_or_else(|error| panic!("gate rule ABI-SDK-PUBLIC-SERVICES: {error}"));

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
    .unwrap_or_else(|error| panic!("gate rule ABI-SDK-PUBLIC-SERVICES: {error}"));
    assert_planted_symbol_violations(&header, &temp, &allowed_imports);
}

fn static_artifact_name(crate_name: &str) -> String {
    if cfg!(windows) {
        format!("{crate_name}.lib")
    } else {
        format!("lib{crate_name}.a")
    }
}

fn shared_artifact_name(crate_name: &str) -> String {
    if cfg!(target_os = "macos") {
        format!("lib{crate_name}.dylib")
    } else if cfg!(windows) {
        format!("{crate_name}.dll")
    } else {
        format!("lib{crate_name}.so")
    }
}

fn build_standalone_rust_provider(
    root: &Path,
    crate_dir: &Path,
    crate_name: &str,
    crate_types: &str,
    source: &str,
) -> PathBuf {
    fs::create_dir_all(crate_dir.join("src")).expect("create standalone Rust provider src");
    let bn_abi_path = root
        .join("crates/bn_abi")
        .display()
        .to_string()
        .replace('\\', "/");
    fs::write(
        crate_dir.join("Cargo.toml"),
        format!(
            "[package]\n\
             name = \"{crate_name}\"\n\
             version = \"0.7.1\"\n\
             edition = \"2024\"\n\
             [lib]\n\
             path = \"src/lib.rs\"\n\
             crate-type = [{crate_types}]\n\
             [dependencies]\n\
             bn_abi = {{ path = \"{bn_abi_path}\" }}\n"
        ),
    )
    .expect("write standalone Rust provider Cargo.toml");
    fs::write(crate_dir.join("src/lib.rs"), source).expect("write standalone Rust provider lib.rs");
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    let output = Command::new(&cargo)
        .current_dir(crate_dir)
        .args(["build", "--offline"])
        .output()
        .expect("build standalone Rust provider");
    assert!(
        output.status.success(),
        "cargo build --offline for {crate_name} failed:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    crate_dir.join("target/debug")
}

#[test]
fn rust_standalone_providers_embed_no_host_abi_symbols() {
    let root = crate::support::gate_root();
    let allowed_imports = sdk_public_core_imports(&root);
    let temp = TestDir::new("abi-sdk-rust-provider").expect("create temporary directory");

    let abi_zero_source = r#"
use bn_abi::{ABI_VERSION, BN_OK, bn_ctx, bn_library_info, host_table_has_slot};

#[unsafe(no_mangle)]
pub static bn_rust_sdk_library_info: bn_library_info = bn_library_info {
    abi_version: ABI_VERSION,
    interface_hash: [0u8; 32],
};

#[unsafe(no_mangle)]
pub extern "C" fn bn_rust_sdk_probe(ctx: *const bn_ctx) -> i32 {
    if ctx.is_null() {
        return 1;
    }
    if host_table_has_slot(ABI_VERSION, 64, 16) {
        BN_OK
    } else {
        1
    }
}
"#;
    let abi_zero_out = build_standalone_rust_provider(
        &root,
        &temp.join("abi_zero_provider"),
        "bn_rust_sdk_zero",
        "\"staticlib\", \"cdylib\"",
        abi_zero_source,
    );
    let abi_zero_static = abi_zero_out.join(static_artifact_name("bn_rust_sdk_zero"));
    let (zero_static_def, zero_static_undef) = inspect_archive_symbols(&abi_zero_static);
    verify_provider_symbols(
        "rust staticlib ABI-0 provider",
        "bn_rust_sdk_",
        &zero_static_def,
        &zero_static_undef,
        &allowed_imports,
    )
    .unwrap_or_else(|error| panic!("gate rule ABI-SDK-NO-HOST-SYMBOLS: {error}"));
    assert!(
        zero_static_undef.is_empty(),
        "gate rule ABI-SDK-NO-HOST-SYMBOLS: pure ABI-0 staticlib provider should not import host symbols, found: {zero_static_undef:?}"
    );

    let abi_zero_shared = abi_zero_out.join(shared_artifact_name("bn_rust_sdk_zero"));
    let (zero_shared_def, zero_shared_undef) = inspect_shared_symbols(&abi_zero_shared);
    verify_provider_symbols(
        "rust cdylib ABI-0 provider",
        "bn_rust_sdk_",
        &zero_shared_def,
        &zero_shared_undef,
        &allowed_imports,
    )
    .unwrap_or_else(|error| panic!("gate rule ABI-SDK-NO-HOST-SYMBOLS: {error}"));
    assert!(
        zero_shared_undef.is_empty(),
        "gate rule ABI-SDK-NO-HOST-SYMBOLS: pure ABI-0 cdylib provider should not import host symbols, found: {zero_shared_undef:?}"
    );

    let report_source = r#"
use bn_abi::{bn_ctx, report_failure, report_stop};

#[unsafe(no_mangle)]
pub extern "C" fn bn_rust_rep_fail(ctx: *const bn_ctx) -> i32 {
    report_failure(ctx, 7, "RustRep.Fail", "probe failure", "")
}

#[unsafe(no_mangle)]
pub extern "C" fn bn_rust_rep_stop(ctx: *const bn_ctx) -> i32 {
    report_stop(ctx, "NUMERIC_OVERFLOW")
}
"#;
    let report_out = build_standalone_rust_provider(
        &root,
        &temp.join("report_provider"),
        "bn_rust_rep",
        "\"staticlib\"",
        report_source,
    );
    let report_static = report_out.join(static_artifact_name("bn_rust_rep"));
    let (rep_def, rep_undef) = inspect_archive_symbols(&report_static);
    verify_provider_symbols(
        "rust staticlib reporting provider",
        "bn_rust_rep_",
        &rep_def,
        &rep_undef,
        &allowed_imports,
    )
    .unwrap_or_else(|error| panic!("gate rule ABI-SDK-NO-HOST-SYMBOLS: {error}"));
    assert!(
        rep_undef.contains("bn_report_set"),
        "gate rule ABI-SDK-NO-HOST-SYMBOLS: rust staticlib reporting provider must import bn_report_set from the host, got: {rep_undef:?}"
    );
}

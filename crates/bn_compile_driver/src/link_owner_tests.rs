// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Runtime ownership at the link boundary, one test per branch: `bn_rt`
//! owns every runtime service, a provider archive that defines one is
//! refused with the archive, object and symbol, and a runtime archive that
//! lacks an owner symbol is refused with that symbol.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use super::verify_runtime_ownership;
use crate::toolchain::configured_bn_rt_lib;

static SEQUENCE: AtomicU64 = AtomicU64::new(0);

/// A private directory under the system temporary directory, removed on drop.
struct Scratch(PathBuf);

impl Scratch {
    fn new(label: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "bn-link-owner-{label}-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&path).expect("scratch directory");
        Self(path)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A static archive `lib<name>.a` in `scratch` whose one object defines a C
/// function for each of `symbols`, built with the configured clang and `ar`.
#[cfg(unix)]
fn archive_defining(scratch: &Scratch, name: &str, symbols: &[&str]) -> PathBuf {
    let source = scratch.0.join(format!("{name}.c"));
    let object = scratch.0.join(format!("{name}.o"));
    let archive = scratch.0.join(format!("lib{name}.a"));
    let mut text = String::new();
    for symbol in symbols {
        text.push_str("int ");
        text.push_str(symbol);
        text.push_str("(void) { return 0; }\n");
    }
    std::fs::write(&source, text).expect("C source");
    let clang = crate::toolchain::configured_clang().expect("clang");
    let compiled = std::process::Command::new(clang)
        .arg("-c")
        .arg(&source)
        .arg("-o")
        .arg(&object)
        .status()
        .expect("run clang");
    assert!(compiled.success(), "clang compiles {name}.c");
    let archived = std::process::Command::new("ar")
        .arg("rcs")
        .arg(&archive)
        .arg(&object)
        .status()
        .expect("run ar");
    assert!(archived.success(), "ar writes lib{name}.a");
    archive
}

fn runtime_archive() -> PathBuf {
    configured_bn_rt_lib(false).expect("libbn_rt is built (scripts/build-test-prereqs.sh)")
}

fn file_name(path: &Path) -> String {
    path.file_name().unwrap().to_string_lossy().into_owned()
}

#[test]
fn the_runtime_archive_owns_every_runtime_service() {
    let runtime = runtime_archive();
    let provenance = verify_runtime_ownership(&runtime, &[]).expect("bn_rt owns its services");
    let rt_file = file_name(&runtime);
    assert!(
        provenance.starts_with(&format!("runtime={rt_file} ")),
        "{provenance}"
    );
    for (role, symbol) in [
        ("string", "bn_rt_str_release"),
        ("arc", "bn_rt_arc_release"),
        ("policy", "bn_rt_policy_filesystem_root"),
        ("report", "bn_report_set"),
    ] {
        assert!(
            provenance.contains(&format!("{role}={rt_file}:"))
                && provenance.contains(&format!("({symbol})")),
            "{role} names its owner object: {provenance}"
        );
    }
}

#[test]
fn a_provider_archive_that_defines_a_runtime_symbol_is_refused_with_its_object() {
    let runtime = runtime_archive();
    let error = verify_runtime_ownership(&runtime, &[("intruder".into(), runtime.clone())])
        .expect_err("a second definition of the runtime is refused");
    let (archive, rest) = error.split_once('(').expect("archive(object):symbol");
    let (object, symbol) = rest.split_once("):").expect("archive(object):symbol");
    assert_eq!(archive, "intruder");
    assert!(!object.is_empty(), "{error}");
    assert!(
        symbol.starts_with("bn_rt_")
            || symbol.starts_with("bn_report_")
            || symbol == "bn_abi_verify_layout",
        "{error}"
    );
}

#[cfg(unix)]
#[test]
fn a_provider_archive_that_defines_a_report_symbol_is_refused() {
    let scratch = Scratch::new("report");
    let provider = archive_defining(&scratch, "provider", &["bn_report_set"]);
    let error = verify_runtime_ownership(&runtime_archive(), &[("provider".into(), provider)])
        .expect_err("a report service outside bn_rt is refused");
    assert!(
        error.starts_with("provider(") && error.ends_with("):bn_report_set"),
        "{error}"
    );
}

#[cfg(unix)]
#[test]
fn a_provider_archive_that_defines_the_layout_verifier_is_refused() {
    let scratch = Scratch::new("layout");
    let provider = archive_defining(&scratch, "provider", &["bn_abi_verify_layout"]);
    let error = verify_runtime_ownership(&runtime_archive(), &[("provider".into(), provider)])
        .expect_err("the layout verifier outside bn_rt is refused");
    assert!(error.ends_with("):bn_abi_verify_layout"), "{error}");
}

#[cfg(unix)]
#[test]
fn a_provider_archive_with_only_its_own_symbols_is_accepted() {
    let scratch = Scratch::new("clean");
    let provider = archive_defining(&scratch, "provider", &["bn_lib_probe_value"]);
    verify_runtime_ownership(&runtime_archive(), &[("provider".into(), provider)])
        .expect("a provider without runtime services links");
}

#[cfg(unix)]
#[test]
fn a_runtime_archive_without_an_owner_symbol_is_refused_with_that_symbol() {
    let scratch = Scratch::new("owner");
    for (defined, missing) in [
        (vec![], "bn_rt_str_release"),
        (vec!["bn_rt_str_release"], "bn_rt_arc_release"),
        (
            vec!["bn_rt_str_release", "bn_rt_arc_release"],
            "bn_rt_policy_filesystem_root",
        ),
        (
            vec![
                "bn_rt_str_release",
                "bn_rt_arc_release",
                "bn_rt_policy_filesystem_root",
            ],
            "bn_report_set",
        ),
    ] {
        let mut symbols = defined.clone();
        symbols.push("bn_rt_unrelated_helper");
        let name = format!("rt{}", defined.len());
        let runtime = archive_defining(&scratch, &name, &symbols);
        let error = verify_runtime_ownership(&runtime, &[]).expect_err("an owner is missing");
        assert_eq!(error, format!("lib{name}.a:{missing}"));
    }
}

#[test]
fn an_unreadable_archive_is_refused() {
    let scratch = Scratch::new("missing");
    let absent = scratch.0.join("libabsent.a");
    assert!(
        verify_runtime_ownership(&absent, &[]).is_err(),
        "runtime archive"
    );
    assert!(
        verify_runtime_ownership(&runtime_archive(), &[("absent".into(), absent)]).is_err(),
        "provider archive"
    );
}

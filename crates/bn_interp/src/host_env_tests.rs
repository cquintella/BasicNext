// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! The host environment a program runs in: each constructor's policy, each
//! narrowing builder, the clocks and the library registry.

use std::time::Duration;

use crate::provider::{CoreContext, Provider};
use crate::{HostEnv, Value};

struct Nothing;

impl Provider for Nothing {
    fn call(
        &mut self,
        _core: &mut dyn CoreContext,
        _member: &str,
        _arguments: Vec<Value>,
        _span: bn_source::Span,
    ) -> Result<Value, bn_diag::Diagnostic> {
        Ok(Value::Null)
    }
}

#[test]
fn the_system_host_allows_the_filesystem_and_exec_and_the_sandbox_allows_neither() {
    let system = HostEnv::system(vec!["prog".into()]);
    assert!(system.provides_filesystem());
    assert!(system.exec_allowed());
    let sandbox = HostEnv::sandbox(Vec::new());
    assert!(!sandbox.provides_filesystem());
    assert!(!sandbox.exec_allowed());
}

#[test]
fn a_fixed_host_answers_its_clock_and_the_system_host_moves_forward() {
    let fixed = HostEnv::fixed(Vec::new(), 1_700_000_000_000, 42);
    assert_eq!(fixed.timestamp_ms(), 1_700_000_000_000);
    assert_eq!(fixed.monotonic_ns(), 42);
    let system = HostEnv::system(Vec::new());
    assert!(
        system.timestamp_ms() > 1_700_000_000_000,
        "the system clock is after 2023"
    );
    let first = system.monotonic_ns();
    assert!(
        system.monotonic_ns() >= first,
        "the monotonic clock never runs backwards"
    );
}

#[test]
fn narrowing_builders_only_reduce_what_the_host_allows() {
    let host = HostEnv::system(Vec::new())
        .with_exec_timeout_secs(5)
        .with_exec_capture_limit(1024);
    assert_eq!(host.exec_timeout(), Duration::from_secs(5));
    assert_eq!(host.exec_capture_limit(), 1024);
    let wider = host
        .with_exec_timeout_secs(3600)
        .with_exec_capture_limit(usize::MAX);
    assert_eq!(
        wider.exec_timeout(),
        Duration::from_secs(5),
        "a limit is never raised"
    );
    assert_eq!(wider.exec_capture_limit(), 1024, "a limit is never raised");
    assert!(!wider.clone().without_exec().exec_allowed());
    assert!(!wider.clone().without_filesystem().provides_filesystem());
    assert!(wider.provides_filesystem());
}

#[test]
fn a_read_only_host_keeps_the_filesystem_but_refuses_every_write() {
    let host = HostEnv::system(Vec::new()).without_filesystem_writes();
    assert!(host.provides_filesystem());
    let path = std::env::temp_dir().join("bn-host-env-never-written");
    assert!(!bn_rt::FsEntryPolicy::allows_path(
        host.filesystem(),
        &path,
        true
    ));
}

#[test]
fn a_filesystem_root_that_cannot_be_opened_is_refused() {
    let missing = std::env::temp_dir().join("bn-host-env-no-such-root-ever");
    let refused = HostEnv::system(Vec::new()).with_filesystem_roots(vec![missing], Vec::new());
    assert_eq!(
        refused.err(),
        Some("filesystem policy root cannot be opened")
    );
}

#[test]
fn libraries_are_registered_by_name_and_found_by_name() {
    let mut host = HostEnv::system(Vec::new());
    assert!(!host.has_library("Probe"));
    host.register_library("Probe", std::sync::Arc::new(|| Box::new(Nothing)));
    assert!(host.has_library("Probe"));
    let host = host.with_library("Other", std::sync::Arc::new(|| Box::new(Nothing)));
    assert!(host.has_library("Other") && host.has_library("Probe"));
    let replaced = host.with_libraries(crate::provider::Providers::default());
    assert!(
        !replaced.has_library("Probe"),
        "with_libraries replaces the registry"
    );
}

#[test]
fn a_cloned_host_keeps_its_arguments_policy_and_random_state() {
    let host = HostEnv::system(vec!["a".into(), "b".into()]).with_exec_capture_limit(7);
    host.random_state()
        .store(99, std::sync::atomic::Ordering::Relaxed);
    let copy = host.clone();
    assert_eq!(copy.exec_capture_limit(), 7);
    assert_eq!(
        copy.random_state()
            .load(std::sync::atomic::Ordering::Relaxed),
        99
    );
    assert!(
        format!("{copy:?}").contains("\"a\""),
        "the debug form names the arguments"
    );
}

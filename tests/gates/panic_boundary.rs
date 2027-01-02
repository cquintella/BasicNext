// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Every `extern "C"` entry of the runtime that compiled code, a native
//! library or a runtime thread calls runs its body inside the panic boundary:
//! a panic that reaches an `extern "C"` frame aborts the process instead of
//! failing the call. The few entries outside it are listed with the reason.

use std::collections::BTreeSet;
use std::path::PathBuf;

use bn_duplication_gate::{Source, production_files, unguarded_extern_c};

/// The crates whose `extern "C"` entries must enter the boundary.
const ENTRIES: &[&str] = &[
    "crates/bn_copy_abi/src",
    "crates/bn_rt/src",
    "crates/bn_interp/src",
    "crates/bn_os_process/src",
];

/// What enters the boundary: `guarded` and its two forms, `catch_unwind`
/// itself, and the helpers of `bn_rt` that call `guarded` around the body.
const BOUNDARIES: &[&str] = &[
    "guarded",
    "guarded_or_end",
    "guarded_or_report",
    "catch_unwind",
    "console_status_call",
    "console_i32_call",
    "keyboard_i32_call",
];

const READS_BYTES: &str = "on hot paths; only reads bytes";
const RELEASE_QUEUE: &str = "release_queue_abi runs its steps in the boundary";
const SIGNAL_HANDLER: &str =
    "system calls and atomics only; a panic is not safe in a signal handler, caught or not";

/// Entries without a boundary in their body, each with the reason. A line
/// whose entry is gone or has entered the boundary must leave the list.
const OUTSIDE: &[(&str, &str)] = &[
    ("crates/bn_rt/src/string.rs: bn_rt_str_len", READS_BYTES),
    ("crates/bn_rt/src/string.rs: bn_rt_str_eq", READS_BYTES),
    ("crates/bn_rt/src/string.rs: bn_rt_str_cmp", READS_BYTES),
    (
        "crates/bn_rt/src/stack_abi.rs: bn_rt_release_open",
        RELEASE_QUEUE,
    ),
    (
        "crates/bn_rt/src/stack_abi.rs: bn_rt_release_defer",
        RELEASE_QUEUE,
    ),
    (
        "crates/bn_rt/src/stack_abi.rs: bn_rt_release_close",
        RELEASE_QUEUE,
    ),
    (
        "crates/bn_rt/src/stack_abi.rs: bn_rt_release_drain",
        RELEASE_QUEUE,
    ),
    (
        "crates/bn_os_process/src/lib.rs: end_groups_at_exit",
        SIGNAL_HANDLER,
    ),
    (
        "crates/bn_os_process/src/lib.rs: end_groups_then_cancel",
        SIGNAL_HANDLER,
    ),
    (
        "crates/bn_os_process/src/lib.rs: end_groups_then_reraise",
        SIGNAL_HANDLER,
    ),
    (
        "crates/bn_os_process/src/lib.rs: on_console_event",
        SIGNAL_HANDLER,
    ),
    (
        "crates/bn_os_process/src/standard_stream.rs: note",
        "runs before main: system calls and an atomic, no part of the Rust runtime",
    ),
    (
        "crates/bn_rt/src/terminal/posix_signal.rs: handle_termination_signal",
        SIGNAL_HANDLER,
    ),
    (
        "crates/bn_rt/src/terminal/posix_signal.rs: handle_stop_signal",
        SIGNAL_HANDLER,
    ),
];

fn root() -> PathBuf {
    crate::support::gate_root()
}

/// The entries of `source` that call none of [`BOUNDARIES`].
fn outside(source: &Source) -> BTreeSet<String> {
    BOUNDARIES
        .iter()
        .map(|boundary| BTreeSet::from_iter(unguarded_extern_c(source, boundary)))
        .reduce(|left, right| &left & &right)
        .unwrap_or_default()
}

#[test]
fn extern_c_entries_enter_the_panic_boundary() {
    let mut files = Vec::new();
    for entry in ENTRIES {
        let read = production_files(&root(), &[entry]).expect("read the entry files");
        assert!(!read.is_empty(), "no file was read in {entry}");
        files.extend(read);
    }
    let found: BTreeSet<String> = files
        .iter()
        .flat_map(|(path, text)| outside(&Source::new("", path, text)))
        .collect();
    let listed: BTreeSet<String> = OUTSIDE
        .iter()
        .map(|(entry, _)| (*entry).to_owned())
        .collect();
    let new: Vec<_> = found.difference(&listed).collect();
    assert!(
        new.is_empty(),
        "gate rule PANIC-BOUNDARY: extern \"C\" entries outside the panic boundary (call one of {BOUNDARIES:?} around the body): {new:#?}"
    );
    let stale: Vec<_> = listed.difference(&found).collect();
    assert!(
        stale.is_empty(),
        "gate rule PANIC-BOUNDARY: listed entries that no longer need it: {stale:#?}"
    );
}

#[test]
fn panic_boundary_finds_a_planted_entry() {
    let planted = concat!(
        "extern \"C\" fn bare() -> i32 {\n    1\n}\n",
        "extern \"C\" fn inside() -> i32 {\n    guarded_or_end(|| 1)\n}\n",
        "extern \"C\" fn helper() -> i32 {\n    console_i32_call(|| 1)\n}\n",
    );
    let found = outside(&Source::new("", "planted.rs", planted));
    assert_eq!(found, BTreeSet::from(["planted.rs: bare".to_owned()]));
}

// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Registry of the `HOST` capability providers. `HOST` is part of the language
//! (`language/0.7/0.7.md`), so every capability is always built: the
//! large ones are crates (`bn_host_net`, `bn_host_fs`, and `bn_host_exec`
//! behind the `exec` shell here), the small shells (`clock`, `random`,
//! `console`, `exec`) live in this directory. `BN*` libraries are registered
//! in `crate::libraries` (same crate) and never mix with these.

pub mod clock;
mod config;
pub mod console;
pub mod env;
pub(crate) mod exec;
pub mod keyboard;
pub mod random;

use std::sync::Arc;

use bn_interp::provider::Providers;

/// The HOST capabilities this build of `bn` ships, keyed by the segment after
/// `HOST.` (`"Net"`, `"FileSystem"`, …). `HOST.NumProcs`/`HOST.Args` are
/// language surface and stay in the core.
#[must_use]
pub(crate) fn default_hosts() -> Providers {
    let mut hosts = Providers::default();
    hosts.register(
        bn_host_net::NAME,
        Arc::new(|| Box::new(bn_host_net::NetProvider::default())),
    );
    hosts.register(
        bn_host_fs::NAME,
        Arc::new(|| Box::new(bn_host_fs::FsProvider)),
    );
    hosts.register(exec::NAME, Arc::new(|| Box::new(exec::ExecProvider)));
    hosts.register(env::NAME, Arc::new(|| Box::new(env::EnvProvider)));
    hosts.register(config::NAME, Arc::new(|| Box::new(config::ConfigProvider)));
    hosts.register(clock::NAME, Arc::new(|| Box::new(clock::ClockProvider)));
    hosts.register(random::NAME, Arc::new(|| Box::new(random::RandomProvider)));
    hosts.register(
        console::NAME,
        Arc::new(|| Box::new(console::ConsoleProvider::with_restore_stdout(false))),
    );
    hosts.register(
        keyboard::NAME,
        Arc::new(|| Box::new(keyboard::KeyboardProvider::default())),
    );
    hosts
}

pub(crate) fn live_stdout_hosts() -> Providers {
    let mut hosts = default_hosts();
    hosts.register(
        console::NAME,
        Arc::new(|| Box::new(console::ConsoleProvider::with_restore_stdout(true))),
    );
    hosts
}

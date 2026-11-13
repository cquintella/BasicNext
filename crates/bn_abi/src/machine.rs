// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! The machine name a library writes into a record. It is not a host-table
//! call and not a `HOST.Env` read, so no policy applies.

/// The machine's host name, as `uname` (Unix) or `COMPUTERNAME` (Windows)
/// gives it; empty where the platform has none.
#[must_use]
pub fn machine_host() -> String {
    #[cfg(all(unix, not(target_os = "wasi")))]
    let name = rustix::system::uname()
        .nodename()
        .to_str()
        .ok()
        .map(str::to_owned);
    #[cfg(windows)]
    let name = std::env::var("COMPUTERNAME").ok();
    #[cfg(not(any(windows, all(unix, not(target_os = "wasi")))))]
    let name: Option<String> = None;
    name.filter(|name| !name.is_empty()).unwrap_or_default()
}

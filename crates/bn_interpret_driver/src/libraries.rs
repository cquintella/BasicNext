// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Registry of the `BN*` library providers this build of `bn` ships. Each
//! library is its own crate (`bn_lib_*`) behind a Cargo feature; a build
//! without a feature simply does not register that library, and a program
//! importing it gets `LIBRARY_PROVIDER_UNAVAILABLE` at the first call.

pub use bn_interp::provider::Providers;

/// How the binary adds the libraries it was built with to every execution:
/// a `bni` assembled outside the core registers its libraries here, through
/// `cli::Protocols::libraries`. Set once, before any command runs.
static COMPOSITION: std::sync::OnceLock<fn(&mut Providers)> = std::sync::OnceLock::new();

/// Records the binary's library registration. The first call wins: a
/// process has one composition.
pub fn compose(register: fn(&mut Providers)) {
    let _ = COMPOSITION.set(register);
}

/// The libraries this build of `bn` ships.
#[must_use]
pub(crate) fn default_libraries() -> Providers {
    #[allow(unused_mut)] // With no library feature the registry stays empty.
    let mut libraries = Providers::default();
    #[cfg(feature = "native-libraries")]
    bn_distribution::register(&mut libraries);
    if let Some(register) = COMPOSITION.get() {
        register(&mut libraries);
    }
    libraries
}

#[cfg(test)]
#[path = "libraries_tests.rs"]
mod tests;

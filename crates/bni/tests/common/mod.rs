// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Helpers the `bni` integration-test binaries share.

#[path = "../../../../tests/support/test_directory.rs"]
mod test_directory;

pub(crate) use test_directory::TestDirectory;

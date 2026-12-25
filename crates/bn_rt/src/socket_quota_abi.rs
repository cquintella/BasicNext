// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.
//! The host slots of the socket quota (0.7.md, `HOST.Net`): one count for the
//! process, whichever library opens the socket. A library image has a counter
//! of its own, so it counts here.

use std::ffi::c_void;

use bn_abi::{BN_OK, HOST_ERR_OTHER};

/// `socket_reserve`: takes a place in the quota, if one is free.
pub(crate) extern "C" fn socket_reserve(_host: *mut c_void) -> i32 {
    crate::ffi_boundary_abi::guarded(HOST_ERR_OTHER, || {
        if reserve() { BN_OK } else { HOST_ERR_OTHER }
    })
}

/// `socket_release`: gives one place back.
pub(crate) extern "C" fn socket_release(_host: *mut c_void) -> i32 {
    crate::ffi_boundary_abi::guarded(HOST_ERR_OTHER, || {
        release();
        BN_OK
    })
}

#[cfg(feature = "net")]
use bn_core_net::{release_local_socket as release, try_acquire_local_socket as reserve};

/// A runtime built without `HOST.Net` grants no socket.
#[cfg(not(feature = "net"))]
fn reserve() -> bool {
    false
}

#[cfg(not(feature = "net"))]
fn release() {}

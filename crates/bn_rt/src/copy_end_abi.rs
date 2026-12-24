// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! The host slot that tells a library the end of a module copy
//! (`value-memory-abi.md`, "End of a module copy").

use std::ffi::c_void;

use bn_abi::{BN_OK, BnCopyEndAction, HOST_ERR_INVALID_INPUT, HOST_ERR_OTHER};

/// `copy_at_end`: `action(data)` runs when the module copy of this call ends.
pub(crate) extern "C" fn copy_at_end(
    _host: *mut c_void,
    action: Option<BnCopyEndAction>,
    data: u64,
) -> i32 {
    crate::ffi_boundary_abi::guarded(HOST_ERR_OTHER, || {
        let Some(action) = action else {
            return HOST_ERR_INVALID_INPUT;
        };
        bn_copy_abi::at_end(action, data);
        BN_OK
    })
}

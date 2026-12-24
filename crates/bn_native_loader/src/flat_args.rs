// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Typed reads of the flat argument list of one C ABI call.

use bn_abi::thunk::Failure;

use crate::dispatch::{ERR_UNSUPPORTED_SIGNATURE, FlatArg};

pub(crate) fn flat_i32(args: &[FlatArg], idx: usize) -> Result<i32, Failure> {
    match args.get(idx) {
        Some(FlatArg::I32(v)) => Ok(*v),
        _ => Err(Failure {
            status: ERR_UNSUPPORTED_SIGNATURE,
        }),
    }
}

pub(crate) fn flat_u64(args: &[FlatArg], idx: usize) -> Result<u64, Failure> {
    match args.get(idx) {
        Some(FlatArg::U64(v)) => Ok(*v),
        _ => Err(Failure {
            status: ERR_UNSUPPORTED_SIGNATURE,
        }),
    }
}

pub(crate) fn flat_f64(args: &[FlatArg], idx: usize) -> Result<f64, Failure> {
    match args.get(idx) {
        Some(FlatArg::F64(v)) => Ok(*v),
        _ => Err(Failure {
            status: ERR_UNSUPPORTED_SIGNATURE,
        }),
    }
}

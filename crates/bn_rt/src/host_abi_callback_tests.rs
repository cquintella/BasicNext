// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicUsize, Ordering};

use bn_abi::callback::{BnCallbackPayload, BnCallbackValueKind};

use super::*;
use crate::arc_abi::{bn_rt_arc_release, register_library, resolve_library};

const CLASS: &str = "Library.Class";
const ADDRESS: u64 = 0x10;

fn handle(id: u64) -> BnCallbackValue {
    BnCallbackValue {
        kind: BnCallbackValueKind::Handle,
        payload: BnCallbackPayload { handle: id },
        ..BnCallbackValue::null()
    }
}

#[test]
fn a_callback_has_its_own_objects_and_its_caller_keeps_its_own() {
    static ENDS: AtomicUsize = AtomicUsize::new(0);
    extern "C" fn end(_payload: *mut c_void) {
        ENDS.fetch_add(1, Ordering::SeqCst);
    }

    let id = register_library(CLASS.to_owned(), ADDRESS, Some(end));
    let copy_id = bn_copy_abi::bn_copy_abi_id();
    let foreign = 1_u64 << 62;
    let arguments = [handle(id), handle(foreign)];
    let token = bn_rt_callback_copy_enter(arguments.as_ptr(), 2, 0);
    assert!(!token.is_null());
    assert_ne!(bn_copy_abi::bn_copy_abi_id(), copy_id);
    let made = register_library(CLASS.to_owned(), ADDRESS, Some(end));
    let own = bn_rt_callback_adopt(token, 0, id);
    assert_eq!(resolve_library(own, CLASS), Some(ADDRESS));
    assert_ne!(own, made, "the caller's id names another object here");
    assert_eq!(
        bn_rt_callback_adopt(token, 1, foreign),
        foreign,
        "a handle only its library reads stays as it is"
    );
    bn_rt_callback_copy_leave(token);
    assert_eq!(ENDS.load(Ordering::SeqCst), 1, "what the callback made");
    assert_eq!(bn_copy_abi::bn_copy_abi_id(), copy_id);
    assert_eq!(resolve_library(id, CLASS), Some(ADDRESS));
    assert_eq!(bn_rt_arc_release(id, 0, 0), 0);
    assert_eq!(ENDS.load(Ordering::SeqCst), 2);
}

#[test]
fn the_block_holds_what_was_asked_for_and_is_aligned() {
    for bytes in [0, 1, 16, 17, 4096] {
        assert!(size_of_val(statics_block(bytes).as_slice()) >= bytes);
    }
    let token = bn_rt_callback_copy_enter(null(), 0, 17);
    let block = bn_rt_callback_copy_statics(token).cast::<StaticsUnit>();
    assert!(block.is_aligned() && !block.is_null());
    bn_rt_callback_copy_leave(token);
}

#[test]
fn a_missing_token_is_refused() {
    assert!(bn_rt_callback_copy_statics(null_mut()).is_null());
    assert_eq!(bn_rt_callback_adopt(null(), 0, 7), 0);
    bn_rt_callback_copy_leave(null_mut());
}

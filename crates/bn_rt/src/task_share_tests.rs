// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicUsize, Ordering};

use bn_abi::callback::BnCallbackPayload;

use super::*;
use crate::arc_abi::{bn_rt_arc_release, register_library, resolve_library, run_in_fresh_core};

const CLASS: &str = "Library.Class";
const ADDRESS: u64 = 0x10;

fn cell(kind: BnCallbackValueKind, integer: i64) -> BnCallbackValue {
    BnCallbackValue {
        kind,
        payload: BnCallbackPayload { integer },
        ..BnCallbackValue::null()
    }
}

#[test]
fn a_task_uses_the_object_under_its_own_id_and_the_last_holder_ends_it() {
    static ENDS: AtomicUsize = AtomicUsize::new(0);
    extern "C" fn end(_payload: *mut c_void) {
        ENDS.fetch_add(1, Ordering::SeqCst);
    }

    let id = register_library(CLASS.to_owned(), ADDRESS, Some(end));
    let arguments = [
        cell(BnCallbackValueKind::Integer, id.cast_signed()),
        cell(BnCallbackValueKind::Handle, id.cast_signed()),
        cell(BnCallbackValueKind::Handle, 0),
    ];
    let context = bn_rt_task_share(arguments.as_ptr(), 3);
    assert!(!context.is_null());
    run_in_fresh_core(|| {
        assert_eq!(
            resolve_library(id, CLASS),
            None,
            "the caller's id is not known"
        );
        let own = bn_rt_task_adopt(context, 1);
        assert_eq!(resolve_library(own, CLASS), Some(ADDRESS));
        assert_eq!(bn_rt_task_adopt(context, 0), 0, "an integer is no object");
        assert_eq!(bn_rt_task_adopt(context, 2), 0, "no object");
        assert_eq!(bn_rt_task_adopt(context, 3), 0, "no argument");
    });
    assert_eq!(bn_rt_arc_release(id, 0, 0), 0);
    assert_eq!(ENDS.load(Ordering::SeqCst), 0, "the context holds it");
    bn_rt_task_share_drop(context);
    assert_eq!(ENDS.load(Ordering::SeqCst), 1);
}

#[test]
fn unreadable_arguments_and_contexts_are_refused() {
    assert!(bn_rt_task_share(null(), 1).is_null());
    let one = [cell(BnCallbackValueKind::Handle, 0)];
    let past = CORE_TASK_MAX_ARGUMENTS + 1;
    assert!(bn_rt_task_share(one.as_ptr(), past).is_null());
    assert_eq!(bn_rt_task_adopt(null(), 0), 0);
    bn_rt_task_share_drop(null_mut());
}

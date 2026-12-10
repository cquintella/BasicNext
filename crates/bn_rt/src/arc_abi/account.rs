// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Bounded LIFO work for native STATIC ownership accounting.

use std::cell::RefCell;
use std::ffi::c_void;

pub(super) type AccountVisitor = extern "C" fn(*mut c_void);
const ARC_ACCOUNT_PENDING_MAX: usize = 1_048_576;

thread_local! {
    static ACCOUNT_PENDING: RefCell<Vec<(*mut c_void, AccountVisitor)>> = const { RefCell::new(Vec::new()) };
}

pub(super) fn push(object: *mut c_void, visitor: Option<AccountVisitor>) -> bool {
    if object.is_null() {
        return true;
    }
    let Some(visitor) = visitor else {
        return false;
    };
    ACCOUNT_PENDING
        .try_with(|pending| {
            let Ok(mut pending) = pending.try_borrow_mut() else {
                return false;
            };
            if pending.len() >= ARC_ACCOUNT_PENDING_MAX || pending.try_reserve(1).is_err() {
                return false;
            }
            pending.push((object, visitor));
            true
        })
        .unwrap_or(false)
}

pub(super) fn drain() -> bool {
    loop {
        let next =
            ACCOUNT_PENDING.try_with(|pending| pending.try_borrow_mut().map(|mut work| work.pop()));
        match next {
            Ok(Ok(Some((object, visitor)))) => visitor(object),
            Ok(Ok(None)) => return true,
            _ => return false,
        }
    }
}

pub(super) fn abort_pending() -> ! {
    super::record_failure(super::RuntimeFailure {
        code: super::INVALID_IR_CODE,
        facts: vec![(
            "detail",
            bn_catalog::text("memory", "arc.account_work_limit").to_owned(),
        )],
    });
    super::abort_recorded_failure();
}

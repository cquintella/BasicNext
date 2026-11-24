// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! A compiled call of a library member with the `stop` result convention
//! (`T|stop:ID+ID`). After the call `bnc` passes its status here; a stop
//! records the failure its site reports. The site's texts for the declared ids
//! were rendered at compile time with the member's name; only a broken
//! contract needs a fact from the call (what the library reported).

use std::ffi::{CStr, c_char};

use bn_abi::{BN_STOP, bn_ctx, bn_report};

use crate::trap_abi::{RuntimeFailure, record_failure};

/// The diagnostic of a library that breaks the convention.
const CONTRACT_BROKEN: &str = "LIBRARY_CONTRACT_BROKEN";
/// Separates the member from its declared ids in the constant `bnc` passes:
/// `BNAbiShapes.Scale\u{1f}A+B`.
const MEMBER_END: char = '\u{1f}';
/// Separates the declared ids (`A+B`).
const DECLARED_SEPARATOR: char = '+';

/// Records the failure of a `stop` call that returned `status`: the declared
/// id its report names, or `LIBRARY_CONTRACT_BROKEN`. A zero status records
/// nothing. `call` is a constant of the compiled program: the member
/// (`BNAbiShapes.Scale`) and its declared ids.
#[allow(
    unsafe_code,
    reason = "C ABI: the compiled program passes its context and a constant"
)]
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_library_stop(ctx: *const bn_ctx, status: i32, call: *const c_char) {
    if status == 0 {
        return;
    }
    let constant: &'static str = if call.is_null() {
        ""
    } else {
        // SAFETY: `bnc` passes a NUL-terminated constant of the program,
        // which lives until it exits.
        unsafe { CStr::from_ptr::<'static>(call) }
            .to_str()
            .unwrap_or_default()
    };
    let (member, declared) = constant.split_once(MEMBER_END).unwrap_or((constant, ""));
    let reported = stop_id(ctx);
    record_failure(failure(member, declared, &reported));
}

/// The id a stop's report names; empty when the report is not a stop.
#[allow(
    unsafe_code,
    reason = "reads bounded report text and clears the caller's report"
)]
fn stop_id(ctx: *const bn_ctx) -> String {
    let report = report_of(ctx);
    if report.is_null() {
        return String::new();
    }
    let id = if code_of(report) == BN_STOP {
        // SAFETY: `report` is non-null and its message pointer was written by `bn_report_set`.
        unsafe { bn_abi::bounded_text(message_of(report)) }.unwrap_or_default()
    } else {
        String::new()
    };
    // SAFETY: `report` is non-null and owned by the caller's frame.
    unsafe { bn_abi::bn_report_clear(report) };
    id
}

/// The failure of a stop: one of `declared` when `reported` names it, else a
/// broken contract naming `member` and what it reported.
fn failure(member: &str, declared: &'static str, reported: &str) -> RuntimeFailure {
    if let Some(id) = declared
        .split(DECLARED_SEPARATOR)
        .find(|id| !id.is_empty() && *id == reported)
    {
        return RuntimeFailure {
            code: id,
            facts: Vec::new(),
        };
    }
    let detail = if reported.is_empty() {
        bn_catalog::fill("modules", "library_stop.unnamed", &[("member", &member)])
    } else {
        bn_catalog::fill(
            "modules",
            "library_stop.undeclared",
            &[("member", &member), ("reported", &reported)],
        )
    };
    RuntimeFailure {
        code: CONTRACT_BROKEN,
        facts: vec![("detail", detail)],
    }
}

#[allow(unsafe_code, reason = "reads the report pointer of a non-null context")]
fn report_of(ctx: *const bn_ctx) -> *mut bn_report {
    if ctx.is_null() {
        return std::ptr::null_mut();
    }
    // SAFETY: `ctx` is non-null and is the context the call was given.
    unsafe { (*ctx).report }
}

#[allow(unsafe_code, reason = "reads the code of a non-null report")]
fn code_of(report: *mut bn_report) -> i32 {
    // SAFETY: the caller checked that `report` is non-null.
    unsafe { (*report).code }
}

#[allow(unsafe_code, reason = "reads the message pointer of a non-null report")]
fn message_of(report: *mut bn_report) -> *const c_char {
    // SAFETY: the caller checked that `report` is non-null.
    unsafe { (*report).message }
}

#[cfg(test)]
mod tests {
    use super::failure;

    const DECLARED: &str = "NUMERIC_OVERFLOW+VECTOR_LENGTH_MISMATCH";

    #[test]
    fn a_declared_stop_records_its_own_id() {
        let recorded = failure("BNAbiShapes.Dot", DECLARED, "VECTOR_LENGTH_MISMATCH");
        assert_eq!(recorded.code, "VECTOR_LENGTH_MISMATCH");
        assert!(recorded.facts.is_empty(), "the site holds the whole text");
    }

    #[test]
    fn an_undeclared_or_unnamed_stop_is_a_broken_contract() {
        for reported in [
            "INDEX_OUT_OF_BOUNDS",
            "",
            "NUMERIC_OVERFLOW+VECTOR_LENGTH_MISMATCH",
        ] {
            let recorded = failure("BNAbiShapes.Scale", DECLARED, reported);
            assert_eq!(recorded.code, "LIBRARY_CONTRACT_BROKEN", "{reported:?}");
            let (name, detail) = &recorded.facts[0];
            assert_eq!(*name, "detail");
            assert!(detail.contains("BNAbiShapes.Scale"), "{detail}");
        }
    }
}

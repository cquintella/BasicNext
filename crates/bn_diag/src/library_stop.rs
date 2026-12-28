// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! The run-time diagnostic of a library member with the `stop` result
//! convention (`T|stop:ID+ID`). The library names only the id; the host fills
//! the facts from the member's name, so `bni` and `bnc` print the same text.
//! A library that breaks the convention is `LIBRARY_CONTRACT_BROKEN`.

use crate::DiagId;

/// An empty input has no element: the index and the bound of its
/// `INDEX_OUT_OF_BOUNDS` are both zero.
const EMPTY_INPUT_POSITION: &str = "0";

/// Default cause text for an ordinary out-of-bounds index access.
#[must_use]
pub fn index_bounds_cause() -> &'static str {
    bn_catalog::text("modules", "index_bounds.cause")
}

/// Default help text for an ordinary out-of-bounds index access.
#[must_use]
pub fn index_bounds_help() -> &'static str {
    bn_catalog::text("modules", "index_bounds.help")
}

/// The facts of `id` named by `member` (`BNAbiShapes.Scale`), in the order of the
/// id's schema; `None` for an id no host can fill, which a descriptor may not
/// declare.
#[must_use]
pub fn facts(id: DiagId, member: &str) -> Option<Vec<(&'static str, String)>> {
    Some(match id {
        DiagId::NUMERIC_OVERFLOW => vec![(
            "operation",
            bn_catalog::fill("modules", "library_stop.operation", &[("member", &member)]),
        )],
        DiagId::INDEX_OUT_OF_BOUNDS => vec![
            ("index", EMPTY_INPUT_POSITION.to_owned()),
            ("bound", EMPTY_INPUT_POSITION.to_owned()),
            (
                "context",
                bn_catalog::fill(
                    "modules",
                    "library_stop.empty_input",
                    &[("member", &member)],
                ),
            ),
            (
                "cause",
                bn_catalog::fill(
                    "modules",
                    "library_stop.empty_input.cause",
                    &[("member", &member)],
                ),
            ),
            (
                "help",
                bn_catalog::text("modules", "library_stop.empty_input.help").to_owned(),
            ),
        ],
        DiagId::VECTOR_LENGTH_MISMATCH => vec![
            (
                "message",
                bn_catalog::fill(
                    "modules",
                    "library_stop.lengths_differ",
                    &[("member", &member)],
                ),
            ),
            (
                "cause",
                bn_catalog::fill(
                    "modules",
                    "library_stop.lengths_differ.cause",
                    &[("member", &member)],
                ),
            ),
            (
                "help",
                bn_catalog::text("modules", "library_stop.lengths_differ.help").to_owned(),
            ),
        ],
        DiagId::FORMAT_OUT_OF_RANGE => vec![(
            "message",
            bn_catalog::fill(
                "modules",
                "library_stop.civil_range",
                &[("member", &member)],
            ),
        )],
        DiagId::ALLOCATION_TOO_LARGE => vec![(
            "detail",
            bn_catalog::fill(
                "modules",
                "library_stop.allocation_limit",
                &[("member", &member)],
            ),
        )],
        _ => return None,
    })
}

/// The name a stop names `member` of `library` by: `BNAbiShapes.Scale`. A typed
/// member (`Scale_INT64`) is named by the public member it serves, as the
/// program wrote it.
#[must_use]
pub fn member_name(library: &str, member: &str) -> String {
    let public = bn_types::typed_member_public_name(member).unwrap_or(member);
    format!("{library}.{public}")
}

/// The `detail` of a broken contract, `detail`, met while the program was in
/// `called`: the member it called, then the native one `detail` names.
#[must_use]
pub fn reached_from(called: &str, detail: &str) -> String {
    bn_catalog::fill(
        "modules",
        "library_stop.reached_from",
        &[("called", &called), ("detail", &detail)],
    )
}

/// Whether a descriptor may declare `id` as a stop: a host can fill its facts.
#[must_use]
pub fn is_declarable(id: DiagId) -> bool {
    facts(id, "").is_some()
}

/// The `detail` of `LIBRARY_CONTRACT_BROKEN` when `member` stopped with
/// `reported`, an id its record does not declare.
#[must_use]
pub fn undeclared(member: &str, reported: &str) -> String {
    bn_catalog::fill(
        "modules",
        "library_stop.undeclared",
        &[("member", &member), ("reported", &reported)],
    )
}

/// The `detail` of `LIBRARY_CONTRACT_BROKEN` when `member` returned the stop
/// status without naming a run-time error.
#[must_use]
pub fn unnamed(member: &str) -> String {
    bn_catalog::fill("modules", "library_stop.unnamed", &[("member", &member)])
}

#[cfg(test)]
#[path = "library_stop_tests.rs"]
mod tests;

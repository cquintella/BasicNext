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
        ],
        DiagId::VECTOR_LENGTH_MISMATCH => vec![(
            "message",
            bn_catalog::fill(
                "modules",
                "library_stop.lengths_differ",
                &[("member", &member)],
            ),
        )],
        DiagId::FORMAT_OUT_OF_RANGE => vec![(
            "message",
            bn_catalog::fill(
                "modules",
                "library_stop.civil_range",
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
mod tests {
    use super::*;

    #[test]
    fn every_declarable_id_fills_its_schema_and_names_the_member() {
        for id in [
            DiagId::NUMERIC_OVERFLOW,
            DiagId::INDEX_OUT_OF_BOUNDS,
            DiagId::VECTOR_LENGTH_MISMATCH,
            DiagId::FORMAT_OUT_OF_RANGE,
        ] {
            let facts = facts(id, "BNAbiShapes.Dot").expect("declarable");
            let args = facts
                .iter()
                .map(|(name, value)| {
                    (
                        (*name).to_owned(),
                        crate::DiagnosticValue::Text(value.clone()),
                    )
                })
                .collect();
            let position = bn_source::Position {
                source_id: bn_source::SourceId(1),
                revision: bn_source::Revision(1),
                offset: 0,
                line: 1,
                column: 1,
            };
            let label = crate::Label {
                span: bn_source::Span {
                    start: position,
                    end: position,
                },
                style: crate::LabelStyle::Primary,
                text: None,
            };
            crate::Diagnostic::structured(id, args, vec![label]).expect("the schema is filled");
            assert!(
                facts
                    .iter()
                    .any(|(_, value)| value.contains("BNAbiShapes.Dot")),
                "{id:?} names the member"
            );
            assert!(is_declarable(id));
        }
    }

    #[test]
    fn a_typed_member_is_named_by_its_public_form() {
        assert_eq!(member_name("BNAbiShapes", "ABS_INT64"), "BNAbiShapes.ABS");
        assert_eq!(member_name("BNAbiShapes", "Dot"), "BNAbiShapes.Dot");
    }

    #[test]
    fn an_id_no_host_can_fill_is_not_declarable() {
        assert!(!is_declarable(DiagId::DIVISION_BY_ZERO));
        assert!(!is_declarable(DiagId::LIBRARY_CONTRACT_BROKEN));
    }

    #[test]
    fn a_broken_contract_names_the_member_and_what_it_reported() {
        let detail = undeclared("BNAbiShapes.ABS", "INDEX_OUT_OF_BOUNDS");
        assert!(detail.contains("BNAbiShapes.ABS") && detail.contains("INDEX_OUT_OF_BOUNDS"));
        assert!(unnamed("BNAbiShapes.ABS").contains("BNAbiShapes.ABS"));
    }
}

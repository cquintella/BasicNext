// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Every decision the specification cites is recorded. A date in a
//! `(BDFL decision, YYYY-MM-DD)` marker of `language/0.6/*.md` must also
//! appear in the version table or the History of `0.6.md`, so the change log
//! names every rule a reader may meet. Dates that predate the gate are a
//! ratchet: they may only leave the list, when their History entry is written.

use std::{collections::BTreeSet, fs, path::Path};

const SPEC_DIR: &str = "language/0.6";
const LOG: &str = "language/0.6/0.6.md";
const MARKER: &str = "BDFL decision";
const HISTORY_HEADING: &str = "## History";
/// Marker dates with no entry yet when the gate was added; remove a date when
/// its entry is written, never add one.
const KNOWN_UNRECORDED: [&str; 9] = [
    "2026-10-05",
    "2026-10-06",
    "2026-10-10",
    "2026-11-01",
    "2026-11-04",
    "2026-11-05",
    "2026-11-06",
    "2026-11-07",
    "2026-11-15",
];

/// The `YYYY-MM-DD` dates in `text`.
fn dates(text: &str) -> Vec<String> {
    let bytes = text.as_bytes();
    (0..bytes.len().saturating_sub(9))
        .filter(|&start| {
            let candidate = &bytes[start..start + 10];
            candidate
                .iter()
                .enumerate()
                .all(|(index, byte)| match index {
                    4 | 7 => *byte == b'-',
                    _ => byte.is_ascii_digit(),
                })
        })
        .map(|start| text[start..start + 10].to_owned())
        .collect()
}

/// Dates of the markers: the dates in the text that follows each marker,
/// up to the closing parenthesis (`BDFL decisions, 2026-10-27 and 2026-10-28`).
fn marker_dates(text: &str) -> BTreeSet<String> {
    text.match_indices(MARKER)
        .flat_map(|(start, _)| {
            let rest = &text[start..];
            let end = rest.find(')').unwrap_or(rest.len());
            dates(&rest[..end])
        })
        .collect()
}

/// Dates the change log records: the version table rows and the History.
fn recorded_dates(log: &str) -> BTreeSet<String> {
    let table = log
        .lines()
        .filter(|line| line.starts_with("| 0."))
        .flat_map(dates);
    let history = log
        .split_once(HISTORY_HEADING)
        .map(|(_, history)| dates(history))
        .unwrap_or_default();
    table.chain(history).collect()
}

#[test]
fn every_decision_the_specification_cites_is_in_its_change_log() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut cited = BTreeSet::new();
    for entry in fs::read_dir(root.join(SPEC_DIR)).expect("read the specification") {
        let path = entry.expect("specification entry").path();
        if path.extension().is_some_and(|extension| extension == "md") {
            cited.extend(marker_dates(
                &fs::read_to_string(&path).expect("read a specification file"),
            ));
        }
    }
    let recorded = recorded_dates(&fs::read_to_string(root.join(LOG)).expect("read 0.6.md"));
    let known: BTreeSet<String> = KNOWN_UNRECORDED
        .iter()
        .map(|date| (*date).to_owned())
        .collect();
    let unrecorded: Vec<_> = cited
        .difference(&recorded)
        .filter(|date| !known.contains(*date))
        .collect();
    let stale: Vec<_> = known
        .iter()
        .filter(|date| recorded.contains(*date) || !cited.contains(*date))
        .collect();
    assert!(
        unrecorded.is_empty() && stale.is_empty(),
        "decision dates cited in {SPEC_DIR} with no version-table row or History entry in {LOG}: {unrecorded:?}\n\
         dates to remove from KNOWN_UNRECORDED (now recorded or no longer cited): {stale:?}"
    );
}

#[test]
fn marker_dates_read_one_and_several_dates_and_nothing_else() {
    let text =
        "a (BDFL decision, 2026-10-12) b (BDFL decisions, 2026-10-27 and 2026-10-28) c 2026-01-01";
    let found: Vec<String> = marker_dates(text).into_iter().collect();
    assert_eq!(found, ["2026-10-12", "2026-10-27", "2026-10-28"]);
}

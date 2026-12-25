// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! The text catalog: no message is hard-coded.
//! Every text a user can read and every contract name lives in
//! `share/bn/catalog/<domain>.txt`, one `key = value` per line. The build
//! script turns every entry into a constant, `bn_catalog::<domain>::<KEY>`
//! (AC2: a reference to a missing entry is a compile error); the files are
//! embedded, so `bni`, `bnc` and compiled programs need no file at run time.
//!
//! `tests/catalog_keys.rs` checks that every entry of a file is used.

#![expect(clippy::panic, clippy::string_slice, reason = "third-tier lint")]

use std::fmt::Display;

pub use bn_catalog_build::{const_name, escape};

include!(concat!(env!("OUT_DIR"), "/catalog.rs"));

/// The `key = value` entries of one catalog file, in file order, with each
/// value unescaped.
///
/// # Panics
///
/// When the file is malformed; the build script has already parsed every
/// embedded file, so this only fails on text that did not come from it.
#[must_use]
pub fn parse(contents: &str) -> Vec<(&str, String)> {
    bn_catalog_build::parse(contents).unwrap_or_else(|error| panic!("{error}"))
}

/// The value of `key` in `domain` among `entries`, a table the build script
/// generated (sorted by domain and key). A library with a catalog of its own
/// reads it through here too.
#[must_use]
pub fn find(
    entries: &'static [(&'static str, &'static str, &'static str)],
    domain: &str,
    key: &str,
) -> Option<&'static str> {
    entries
        .binary_search_by(|(entry_domain, entry_key, _)| {
            (*entry_domain, *entry_key).cmp(&(domain, key))
        })
        .ok()
        .and_then(|index| entries.get(index))
        .map(|(_, _, value)| *value)
}

/// The text of `key` in `domain`.
///
/// # Panics
///
/// When the catalog has no such entry: a defect of the caller, which
/// `tests/catalog_keys.rs` catches before a release.
#[must_use]
pub fn text(domain: &str, key: &str) -> &'static str {
    find(ENTRIES, domain, key).unwrap_or_else(|| panic!("{domain}:{key}"))
}

/// The whitespace-separated words of `key` in `domain`.
pub fn words(domain: &str, key: &str) -> impl Iterator<Item = &'static str> {
    text(domain, key).split_whitespace()
}

/// The text of `key` with each `{name}` replaced by its value; a `{…}` with
/// no value stays as written.
#[must_use]
pub fn fill(domain: &str, key: &str, values: &[(&str, &dyn Display)]) -> String {
    format(text(domain, key), values)
}

/// `template` with each `{name}` replaced by its value; a `{…}` with no
/// value stays as written. `template` is a catalog constant.
#[must_use]
pub fn format(template: &str, values: &[(&str, &dyn Display)]) -> String {
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        if let Some(close) = after.find('}') {
            let name = &after[..close];
            match values.iter().find(|(wanted, _)| *wanted == name) {
                Some((_, value)) => out.push_str(&value.to_string()),
                None => out.push_str(&rest[open..=open + close + 1]),
            }
            rest = &after[close + 1..];
        } else {
            out.push_str(&rest[open..]);
            rest = "";
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
#[path = "lib_tests.rs"]
mod tests;

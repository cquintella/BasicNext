// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! `BNLog` contract names and texts, from this library's own catalog
//! (`catalog/bnlog.txt`, one `key = value` per line), generated at build
//! time with the core's generator. Code refers to a key; the value lives
//! only in the data file.

/// The generated constants (one per entry) and entry table.
pub mod generated {
    include!(concat!(env!("OUT_DIR"), "/catalog.rs"));
}

/// The domain of this catalog.
const DOMAIN: &str = "bnlog";

/// The value of `key`.
///
/// # Panics
///
/// When the catalog has no such entry: a defect of the caller, caught by
/// `every_used_key_is_in_the_data_file` and `tests/gates/catalog_keys.rs`.
#[must_use]
pub fn text(key: &str) -> &'static str {
    let index = generated::ENTRIES
        .binary_search_by(|(domain, entry, _)| (*domain, *entry).cmp(&(DOMAIN, key)))
        .unwrap_or_else(|_| panic!("{DOMAIN}:{key}"));
    generated::ENTRIES[index].2
}

/// The text of `key` with each `{name}` replaced by its value.
#[must_use]
pub fn fill(key: &str, values: &[(&str, &dyn std::fmt::Display)]) -> String {
    bn_catalog::format(text(key), values)
}

/// The whitespace-separated words of `key`.
pub fn words(key: &str) -> impl Iterator<Item = &'static str> {
    text(key).split_whitespace()
}

/// Every key the crate reads; `catalog_keys_match_the_data_file` checks the
/// data file holds each (`tests/catalog_keys.rs` checks the whole file).
#[cfg(test)]
pub(crate) const KEYS: &[&str] = &[
    "format.json",
    "format.syslog",
    "syslog.nil",
    "format.apache",
    "apache.remote",
    "apache.method",
    "apache.path",
    "apache.protocol",
    "apache.status",
    "apache.bytes",
    "apache.referrer",
    "apache.user_agent",
    "apache.duration_ms",
    "apache.header_prefix",
    "apache.absent",
    "apache.zone",
    "apache.month",
    "sensitive.exact",
    "sensitive.marker",
    "error.invalid_format.message",
    "error.invalid_format.cause",
    "error.apache_level.message",
    "error.apache_level.cause",
    "error.capability.cause",
    "what.label",
    "what.destination",
    "what.field_value",
    "what.level",
    "what.timeout",
    "destination.console",
    "destination.null",
    "capability.console",
    "capability.filesystem",
    "allows.console",
    "allows.filesystem",
    "event.service",
    "event.request_id",
    "event.route",
    "event.user",
    "event.detail",
    "event.code",
    "op.logger.error",
    "op.logger.warn",
    "op.logger.info",
    "op.logger.http",
    "op.logger.verbose",
    "op.logger.debug",
    "op.logger.silly",
    "op.logger.new",
    "op.logger.access",
    "op.logger.set_level",
    "op.logger.set_defaults",
    "op.logger.set_access_defaults",
    "op.logger.flush",
    "op.logger.close",
];

#[cfg(test)]
mod tests {
    use super::KEYS;

    #[test]
    fn catalog_keys_match_the_data_file() {
        let mut expected = KEYS.to_vec();
        expected.sort_unstable();
        let source = super::generated::FILES
            .iter()
            .find(|(domain, _)| *domain == super::DOMAIN)
            .map(|(_, contents)| *contents)
            .unwrap_or_default();
        let mut found: Vec<&str> = bn_catalog::parse(source)
            .into_iter()
            .map(|(key, _)| key)
            .collect();
        found.sort_unstable();
        for key in &expected {
            assert!(found.contains(key), "bnlog.txt lacks {key}");
        }
    }
}

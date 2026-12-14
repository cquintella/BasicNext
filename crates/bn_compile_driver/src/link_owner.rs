// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Runtime ownership provenance at the final link boundary, delegating archive
//! symbol-table parsing to `bn_cli::native_archive`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use bn_cli::native_archive::archive_defined_symbols;

const RUNTIME_PREFIX: &str = "bn_rt_";
const REPORT_PREFIX: &str = "bn_report_";
const LAYOUT_VERIFIER_SYMBOL: &str = "bn_abi_verify_layout";
const STRING_OWNER_SYMBOL: &str = "bn_rt_str_release";
const ARC_OWNER_SYMBOL: &str = "bn_rt_arc_release";
const POLICY_OWNER_SYMBOL: &str = bn_llvm::POLICY_FILESYSTEM_ROOT_SYMBOL;
const REPORT_OWNER_SYMBOL: &str = "bn_report_set";

/// Checks that `bn_rt` owns the STRING, ARC, policy and report runtime
/// definitions and that no static provider archive defines a competing runtime
/// symbol. Returns the provenance detail for the companion link log.
pub(crate) fn verify_runtime_ownership(
    bn_rt_path: &Path,
    provider_archives: &[(String, PathBuf)],
) -> Result<String, String> {
    for (archive_name, archive_path) in provider_archives {
        let symbols = archive_defined_symbols(archive_path)?;
        for (symbol, object) in &symbols {
            if is_runtime_service_symbol(symbol) {
                return Err(format!("{archive_name}({object}):{symbol}"));
            }
        }
    }
    let rt_symbols = archive_defined_symbols(bn_rt_path)?;
    let rt_file = bn_rt_path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("bn_rt");
    let string_obj = require_symbol(&rt_symbols, rt_file, STRING_OWNER_SYMBOL)?;
    let arc_obj = require_symbol(&rt_symbols, rt_file, ARC_OWNER_SYMBOL)?;
    let policy_obj = require_symbol(&rt_symbols, rt_file, POLICY_OWNER_SYMBOL)?;
    let report_obj = require_symbol(&rt_symbols, rt_file, REPORT_OWNER_SYMBOL)?;
    Ok([
        format!("runtime={rt_file}"),
        format!("string={rt_file}:{string_obj}({STRING_OWNER_SYMBOL})"),
        format!("arc={rt_file}:{arc_obj}({ARC_OWNER_SYMBOL})"),
        format!("policy={rt_file}:{policy_obj}({POLICY_OWNER_SYMBOL})"),
        format!("report={rt_file}:{report_obj}({REPORT_OWNER_SYMBOL})"),
    ]
    .join(" "))
}

fn is_runtime_service_symbol(symbol: &str) -> bool {
    symbol.starts_with(RUNTIME_PREFIX)
        || symbol.starts_with(REPORT_PREFIX)
        || symbol == LAYOUT_VERIFIER_SYMBOL
}

fn require_symbol<'a>(
    symbols: &'a BTreeMap<String, String>,
    rt_file: &str,
    symbol: &str,
) -> Result<&'a str, String> {
    symbols
        .get(symbol)
        .map(String::as_str)
        .ok_or_else(|| format!("{rt_file}:{symbol}"))
}

#[cfg(test)]
#[path = "link_owner_tests.rs"]
mod tests;

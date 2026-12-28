// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Verifies that `ResultConvention::from_flags` resolves all 8 boolean
//! combinations identically across payload types and that the duplicate
//! resolution window exemption is gone from `tests/shared_logic.allow`.

#![allow(
    clippy::panic,
    clippy::expect_used,
    unreachable_pub,
    reason = "integration test suite"
)]

#[path = "support/mod.rs"]
mod support;

use std::fs;

use bn_ir::binding::{AbiType, ResultConvention, ResultFlags};
use support::workspace_root;

#[test]
fn result_convention_from_flags_covers_all_eight_boolean_combinations() {
    for abi in [
        AbiType::Float64,
        AbiType::Int64,
        AbiType::String,
        AbiType::Handle,
    ] {
        // `FLOAT OR NA` is the only `T OR NA` result, and it may declare stops
        // (value-memory-abi.md, "Native member result statuses").
        let value_or_na = (abi == AbiType::Float64).then_some(ResultConvention::ValueOrNa(abi));
        assert_eq!(
            ResultConvention::from_flags(
                abi,
                ResultFlags {
                    has_na: false,
                    has_error: false,
                    has_stops: false,
                }
            ),
            Some(ResultConvention::Value(abi))
        );
        assert_eq!(
            ResultConvention::from_flags(
                abi,
                ResultFlags {
                    has_na: false,
                    has_error: true,
                    has_stops: false,
                }
            ),
            Some(ResultConvention::ValueOrError(abi))
        );
        assert_eq!(
            ResultConvention::from_flags(
                abi,
                ResultFlags {
                    has_na: true,
                    has_error: false,
                    has_stops: false,
                }
            ),
            value_or_na
        );
        assert_eq!(
            ResultConvention::from_flags(
                abi,
                ResultFlags {
                    has_na: true,
                    has_error: true,
                    has_stops: false,
                }
            ),
            Some(ResultConvention::ValueOrNaOrError(abi))
        );
        assert_eq!(
            ResultConvention::from_flags(
                abi,
                ResultFlags {
                    has_na: false,
                    has_error: false,
                    has_stops: true,
                }
            ),
            Some(ResultConvention::ValueOrStop(abi))
        );
        assert_eq!(
            ResultConvention::from_flags(
                abi,
                ResultFlags {
                    has_na: false,
                    has_error: true,
                    has_stops: true,
                }
            ),
            None
        );
        assert_eq!(
            ResultConvention::from_flags(
                abi,
                ResultFlags {
                    has_na: true,
                    has_error: false,
                    has_stops: true,
                }
            ),
            value_or_na
        );
        assert_eq!(
            ResultConvention::from_flags(
                abi,
                ResultFlags {
                    has_na: true,
                    has_error: true,
                    has_stops: true,
                }
            ),
            None
        );
    }
}

#[test]
fn shared_logic_allowlist_has_no_binding_resolve_window() {
    let allowlist = fs::read_to_string(workspace_root().join("tests/shared_logic.allow"))
        .expect("read shared_logic.allow");
    assert!(
        !allowlist.contains("module_binding_resolve.rs|crates/bn_thunk_build/src/resolve.rs"),
        "binding resolution duplicate window still listed in shared_logic.allow"
    );
}

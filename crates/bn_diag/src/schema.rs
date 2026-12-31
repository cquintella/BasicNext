// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Argument schemas for the diagnostic registry.

use super::{ArgumentKind, ArgumentSpec};

const fn text(name: &'static str) -> ArgumentSpec {
    ArgumentSpec {
        name,
        kind: ArgumentKind::Text,
        required: true,
    }
}

/// The argument that replaces the help of the catalog.
pub(super) const HELP: &str = "help";

const fn optional(name: &'static str) -> ArgumentSpec {
    ArgumentSpec {
        name,
        kind: ArgumentKind::Text,
        required: false,
    }
}

pub(super) const LEGACY_MESSAGE: &[ArgumentSpec] = &[text("message")];
pub(super) const EXPLAINED: &[ArgumentSpec] = &[text("message"), text("cause"), text("help")];
pub(super) const NAME: &[ArgumentSpec] = &[text("name")];
pub(super) const LEXICAL: &[ArgumentSpec] = &[text("found"), text("expected")];
pub(super) const PARSE: &[ArgumentSpec] = &[text("expected"), text("context")];
pub(super) const PARSE_RULE: &[ArgumentSpec] = &[text("rule")];
pub(super) const LIMIT: &[ArgumentSpec] = &[text("limit")];
pub(super) const PATH_LIMIT: &[ArgumentSpec] = &[text("path"), text("limit")];
pub(super) const NAME_CONTEXT: &[ArgumentSpec] = &[text("name"), text("context")];
pub(super) const NAME_CONTEXT_RELEASE: &[ArgumentSpec] =
    &[text("name"), text("context"), text("release")];
pub(super) const OPERATION: &[ArgumentSpec] = &[text("operation")];
pub(super) const INDEX_OUT_OF_BOUNDS: &[ArgumentSpec] = &[
    text("index"),
    text("bound"),
    text("context"),
    text("cause"),
    text("help"),
];
pub(super) const TYPE_MISMATCH: &[ArgumentSpec] = &[
    text("expected"),
    text("actual"),
    text("context"),
    optional(HELP),
];
pub(super) const MODULE: &[ArgumentSpec] = &[text("module")];
pub(super) const CONTEXT: &[ArgumentSpec] = &[text("context")];
pub(super) const TARGET_SUPPORT: &[ArgumentSpec] = &[text("target"), text("detail")];
pub(super) const DETAIL: &[ArgumentSpec] = &[text("detail")];
pub(super) const PATH: &[ArgumentSpec] = &[text("path")];
pub(super) const PATH_DETAIL: &[ArgumentSpec] = &[text("path"), text("detail")];

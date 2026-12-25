// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Stable diagnostic facts shared by frontend, IR and backend crates.
#![allow(
    clippy::panic,
    clippy::expect_used,
    clippy::string_slice,
    clippy::let_underscore_must_use,
    clippy::allow_attributes_without_reason,
    unreachable_pub,
    reason = "third-tier lint"
)]
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::path::Path;
use std::sync::OnceLock;

use bn_source::{Position, Revision, SourceFile, SourceId, Span};

mod catalog;
mod fixed_facts;
pub mod library_stop;
pub mod trap_texts;

pub use catalog::{Catalog, RenderedDiagnostic, diagnostic_directory_from_config};
use catalog::{render_structured_message, validate_arguments};

/// Stable diagnostic identity: a validated handle into the single
/// [`REGISTRY`] table. Every identity is a `const` on this type
/// (`DiagId::TYPE_MISMATCH`); there is no way to construct an identity whose
/// code is not a registry row.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct DiagId(u16);

/// One registry row: machine code, Fluent message id, default severity and the
/// typed argument contract.
#[derive(Clone, Copy, Debug)]
pub(crate) struct DiagDesc {
    pub code: &'static str,
    pub fluent_id: &'static str,
    pub severity: Severity,
    pub schema: &'static [ArgumentSpec],
}

mod schema {
    use super::{ArgumentKind, ArgumentSpec};

    const fn text(name: &'static str) -> ArgumentSpec {
        ArgumentSpec {
            name,
            kind: ArgumentKind::Text,
        }
    }

    pub(super) const LEGACY_MESSAGE: &[ArgumentSpec] = &[text("message")];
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
    pub(super) const INDEX_OUT_OF_BOUNDS: &[ArgumentSpec] =
        &[text("index"), text("bound"), text("context")];
    pub(super) const TYPE_MISMATCH: &[ArgumentSpec] =
        &[text("expected"), text("actual"), text("context")];
    pub(super) const MODULE: &[ArgumentSpec] = &[text("module")];
    pub(super) const CONTEXT: &[ArgumentSpec] = &[text("context")];
    pub(super) const TARGET_SUPPORT: &[ArgumentSpec] = &[text("target"), text("detail")];
    pub(super) const DETAIL: &[ArgumentSpec] = &[text("detail")];
    pub(super) const PATH: &[ArgumentSpec] = &[text("path")];
    pub(super) const PATH_DETAIL: &[ArgumentSpec] = &[text("path"), text("detail")];
}

/// Declares the registry once: the `const DiagId::NAME` handles and the
/// `REGISTRY` rows come from the same list, so an index can never drift.
/// A registry entry's code: the one given, or the entry's own name when the
/// code is the name (stated once).
macro_rules! registry_code {
    ($name:ident, $code:literal) => {
        $code
    };
    ($name:ident) => {
        stringify!($name)
    };
}

macro_rules! diagnostic_registry {
    ($( $name:ident { $( code: $code:literal, )? fluent: $fluent:literal, severity: $severity:ident, schema: $schema:ident } ),+ $(,)?) => {
        #[allow(non_camel_case_types, clippy::upper_case_acronyms)]
        #[repr(u16)]
        enum RegistryKey { $( $name ),+ }

        impl DiagId {
            $( pub const $name: DiagId = DiagId(RegistryKey::$name as u16); )+
        }

        static REGISTRY: &[DiagDesc] = &[
            $( DiagDesc {
                code: registry_code!($name $(, $code)?),
                fluent_id: $fluent,
                severity: Severity::$severity,
                schema: schema::$schema,
            } ),+
        ];

        const _: () = assert!(REGISTRY.len() <= u16::MAX as usize, "DiagId index is u16");
    };
}

diagnostic_registry! {
    LEXICAL { code: "E0001", fluent: "lexical-error", severity: Error, schema: LEXICAL },
    PARSE { code: "E0100", fluent: "parse-error", severity: Error, schema: PARSE },
    PARSE_RULE { code: "E0101", fluent: "parse-rule", severity: Error, schema: PARSE_RULE },
    NESTING_TOO_DEEP { code: "NESTING_TOO_DEEP", fluent: "nesting-too-deep", severity: Error, schema: LIMIT },
    SOURCE_TOO_LARGE { code: "SOURCE_TOO_LARGE", fluent: "source-too-large", severity: Error, schema: PATH_LIMIT },
    TYPE_MISMATCH { code: "TYPE_MISMATCH", fluent: "type-mismatch", severity: Error, schema: TYPE_MISMATCH },
    NUMERIC_OVERFLOW { code: "NUMERIC_OVERFLOW", fluent: "numeric-overflow", severity: Error, schema: OPERATION },
    INVALID_IR { code: "INVALID_IR", fluent: "invalid-ir", severity: Error, schema: DETAIL },
    IR_LOWERING { code: "IR_LOWERING", fluent: "ir-lowering", severity: Error, schema: DETAIL },
    MODULE_NOT_FOUND { code: "MODULE_NOT_FOUND", fluent: "module-not-found", severity: Error, schema: PATH },
    BINDING_INVALID { fluent: "binding-invalid", severity: Error, schema: PATH_DETAIL },
    BNC { code: "BNC", fluent: "bnc", severity: Error, schema: DETAIL },
    BNC_ENGINE { code: "BNC_ENGINE", fluent: "bnc-engine", severity: Error, schema: DETAIL },
    DOUBLE_RELEASE { code: "DOUBLE_RELEASE", fluent: "double-release", severity: Error, schema: DETAIL },
    FUNCTION_NOT_FOUND { code: "FUNCTION_NOT_FOUND", fluent: "function-not-found", severity: Error, schema: DETAIL },
    USE_AFTER_RELEASE { code: "USE_AFTER_RELEASE", fluent: "use-after-release", severity: Error, schema: DETAIL },
    TARGET_UNSUPPORTED_ENTRYPOINT { code: "TARGET_UNSUPPORTED_ENTRYPOINT", fluent: "target-unsupported-entrypoint", severity: Error, schema: TARGET_SUPPORT },
    TARGET_UNSUPPORTED_HOST { code: "TARGET_UNSUPPORTED_HOST", fluent: "target-unsupported-host", severity: Error, schema: TARGET_SUPPORT },
    TARGET_UNSUPPORTED_OP { code: "TARGET_UNSUPPORTED_OP", fluent: "target-unsupported-op", severity: Error, schema: TARGET_SUPPORT },
    TARGET_UNSUPPORTED_TYPE { code: "TARGET_UNSUPPORTED_TYPE", fluent: "target-unsupported-type", severity: Error, schema: TARGET_SUPPORT },
    UNUSED_BINDING { code: "UNUSED_BINDING", fluent: "unused-binding", severity: Warning, schema: NAME },
    UNUSED_IMPORT { code: "UNUSED_IMPORT", fluent: "unused-import", severity: Warning, schema: MODULE },
    UNREACHABLE_CODE { code: "UNREACHABLE_CODE", fluent: "unreachable-code", severity: Warning, schema: CONTEXT },
    LANGUAGE_VERSION { fluent: "language-version", severity: Warning, schema: PATH_DETAIL },
    ALLOCATION_SIZE_INVALID { code: "ALLOCATION_SIZE_INVALID", fluent: "ALLOCATION_SIZE_INVALID", severity: Error, schema: DETAIL },
    ALLOCATION_TOO_LARGE { code: "ALLOCATION_TOO_LARGE", fluent: "ALLOCATION_TOO_LARGE", severity: Error, schema: DETAIL },
    ASYNC_RETURN_TYPE { code: "ASYNC_RETURN_TYPE", fluent: "ASYNC_RETURN_TYPE", severity: Error, schema: LEGACY_MESSAGE },
    ASYNC_TARGET { code: "ASYNC_TARGET", fluent: "ASYNC_TARGET", severity: Error, schema: LEGACY_MESSAGE },
    AWAIT_TIMEOUT { code: "AWAIT_TIMEOUT", fluent: "AWAIT_TIMEOUT", severity: Error, schema: LEGACY_MESSAGE },
    BUILD_EMISSION_FAILED { code: "BUILD_EMISSION_FAILED", fluent: "BUILD_EMISSION_FAILED", severity: Error, schema: LEGACY_MESSAGE },
    BUILD_TOOLCHAIN_UNAVAILABLE { code: "BUILD_TOOLCHAIN_UNAVAILABLE", fluent: "BUILD_TOOLCHAIN_UNAVAILABLE", severity: Error, schema: LEGACY_MESSAGE },
    CONFIG_INVALID { code: "CONFIG_INVALID", fluent: "CONFIG_INVALID", severity: Error, schema: LEGACY_MESSAGE },
    DEBUG_TERMINATED { code: "DEBUG_TERMINATED", fluent: "DEBUG_TERMINATED", severity: Error, schema: LEGACY_MESSAGE },
    START_ERROR { fluent: "start-error", severity: Error, schema: DETAIL },
    DIVISION_BY_ZERO { code: "DIVISION_BY_ZERO", fluent: "DIVISION_BY_ZERO", severity: Error, schema: OPERATION },
    DUPLICATE_INTERFACE { code: "DUPLICATE_INTERFACE", fluent: "DUPLICATE_INTERFACE", severity: Error, schema: LEGACY_MESSAGE },
    DUPLICATE_NAME { code: "DUPLICATE_NAME", fluent: "DUPLICATE_NAME", severity: Error, schema: NAME },
    EVAL_START_PROMOTED { code: "EVAL_START_PROMOTED", fluent: "EVAL_START_PROMOTED", severity: Warning, schema: LEGACY_MESSAGE },
    EXECUTION_POLICY_DENIED { code: "EXECUTION_POLICY_DENIED", fluent: "EXECUTION_POLICY_DENIED", severity: Error, schema: DETAIL },
    FORMAT_OUT_OF_RANGE { code: "FORMAT_OUT_OF_RANGE", fluent: "FORMAT_OUT_OF_RANGE", severity: Error, schema: LEGACY_MESSAGE },
    HANDLER_NOT_FOUND { code: "HANDLER_NOT_FOUND", fluent: "HANDLER_NOT_FOUND", severity: Error, schema: LEGACY_MESSAGE },
    HOST_START_SCOPE { code: "HOST_START_SCOPE", fluent: "HOST_START_SCOPE", severity: Error, schema: LEGACY_MESSAGE },
    HOST_CAPABILITY_UNAVAILABLE { code: "HOST_CAPABILITY_UNAVAILABLE", fluent: "HOST_CAPABILITY_UNAVAILABLE", severity: Error, schema: DETAIL },
    LIBRARY_CONTRACT_BROKEN { code: "LIBRARY_CONTRACT_BROKEN", fluent: "LIBRARY_CONTRACT_BROKEN", severity: Error, schema: DETAIL },
    LIBRARY_LOAD_REFUSED { fluent: "library-load-refused", severity: Error, schema: DETAIL },
    LIBRARY_PROVIDER_UNAVAILABLE { code: "LIBRARY_PROVIDER_UNAVAILABLE", fluent: "LIBRARY_PROVIDER_UNAVAILABLE", severity: Error, schema: DETAIL },
    HOST_IMPORT_SCOPE { code: "HOST_IMPORT_SCOPE", fluent: "HOST_IMPORT_SCOPE", severity: Error, schema: LEGACY_MESSAGE },
    IMPORTED_START { code: "IMPORTED_START", fluent: "IMPORTED_START", severity: Error, schema: LEGACY_MESSAGE },
    IMPORT_CYCLE { code: "IMPORT_CYCLE", fluent: "IMPORT_CYCLE", severity: Error, schema: DETAIL },
    IMPORT_EXPORT_NOT_FOUND { code: "IMPORT_EXPORT_NOT_FOUND", fluent: "IMPORT_EXPORT_NOT_FOUND", severity: Error, schema: DETAIL },
    INDEX_OUT_OF_BOUNDS { code: "INDEX_OUT_OF_BOUNDS", fluent: "INDEX_OUT_OF_BOUNDS", severity: Error, schema: INDEX_OUT_OF_BOUNDS },
    INHERITANCE_CYCLE { code: "INHERITANCE_CYCLE", fluent: "INHERITANCE_CYCLE", severity: Error, schema: LEGACY_MESSAGE },
    INPUT_ERROR { code: "INPUT_ERROR", fluent: "INPUT_ERROR", severity: Error, schema: DETAIL },
    INPUT_PROMPT_TYPE { code: "INPUT_PROMPT_TYPE", fluent: "INPUT_PROMPT_TYPE", severity: Error, schema: LEGACY_MESSAGE },
    INVALID_ALTERNATIVE_USE { code: "INVALID_ALTERNATIVE_USE", fluent: "INVALID_ALTERNATIVE_USE", severity: Error, schema: LEGACY_MESSAGE },
    INVALID_CONSTRUCTOR { code: "INVALID_CONSTRUCTOR", fluent: "INVALID_CONSTRUCTOR", severity: Error, schema: LEGACY_MESSAGE },
    INVALID_DATE { code: "INVALID_DATE", fluent: "INVALID_DATE", severity: Error, schema: DETAIL },
    DESTRUCTOR_RECEIVER_ESCAPE { fluent: "destructor-receiver-escape", severity: Error, schema: DETAIL },
    INVALID_DESTRUCTOR { code: "INVALID_DESTRUCTOR", fluent: "INVALID_DESTRUCTOR", severity: Error, schema: LEGACY_MESSAGE },
    INVALID_ERROR_ARGUMENT { fluent: "invalid-error-argument", severity: Error, schema: DETAIL },
    INVALID_EXIT_CODE { code: "INVALID_EXIT_CODE", fluent: "INVALID_EXIT_CODE", severity: Error, schema: DETAIL },
    INVALID_EXPONENT { code: "INVALID_EXPONENT", fluent: "INVALID_EXPONENT", severity: Error, schema: DETAIL },
    INVALID_FILE_MODE { code: "INVALID_FILE_MODE", fluent: "INVALID_FILE_MODE", severity: Error, schema: LEGACY_MESSAGE },
    INVALID_FOR_STEP { code: "INVALID_FOR_STEP", fluent: "INVALID_FOR_STEP", severity: Error, schema: LEGACY_MESSAGE },
    INVALID_HOST_ARGS_USE { code: "INVALID_HOST_ARGS_USE", fluent: "INVALID_HOST_ARGS_USE", severity: Error, schema: LEGACY_MESSAGE },
    INVALID_INPUT { code: "INVALID_INPUT", fluent: "INVALID_INPUT", severity: Error, schema: DETAIL },
    INVALID_LOOP_CONTROL { code: "INVALID_LOOP_CONTROL", fluent: "INVALID_LOOP_CONTROL", severity: Error, schema: LEGACY_MESSAGE },
    INVALID_NATIVE_DECLARATION { fluent: "invalid-native-declaration", severity: Error, schema: DETAIL },
    INVALID_NUMERIC_CONVERSION { code: "INVALID_NUMERIC_CONVERSION", fluent: "INVALID_NUMERIC_CONVERSION", severity: Error, schema: LEGACY_MESSAGE },
    INVALID_OVERRIDE { code: "INVALID_OVERRIDE", fluent: "INVALID_OVERRIDE", severity: Error, schema: LEGACY_MESSAGE },
    INVALID_POINTER_TYPE { code: "INVALID_POINTER_TYPE", fluent: "INVALID_POINTER_TYPE", severity: Error, schema: LEGACY_MESSAGE },
    INVALID_RELEASE_TARGET { code: "INVALID_RELEASE_TARGET", fluent: "INVALID_RELEASE_TARGET", severity: Error, schema: LEGACY_MESSAGE },
    INVALID_SHIFT_COUNT { code: "INVALID_SHIFT_COUNT", fluent: "INVALID_SHIFT_COUNT", severity: Error, schema: DETAIL },
    INVALID_START { code: "INVALID_START", fluent: "INVALID_START", severity: Error, schema: DETAIL },
    INVALID_SUPER { code: "INVALID_SUPER", fluent: "INVALID_SUPER", severity: Error, schema: LEGACY_MESSAGE },
    INVALID_TIME { code: "INVALID_TIME", fluent: "INVALID_TIME", severity: Error, schema: DETAIL },
    INVALID_TIMEZONE { code: "INVALID_TIMEZONE", fluent: "INVALID_TIMEZONE", severity: Error, schema: DETAIL },
    INVALID_VALUE { code: "INVALID_VALUE", fluent: "INVALID_VALUE", severity: Error, schema: DETAIL },
    INVALID_VECTOR_DIMENSION { code: "INVALID_VECTOR_DIMENSION", fluent: "INVALID_VECTOR_DIMENSION", severity: Error, schema: LEGACY_MESSAGE },
    INVALID_VECTOR_TYPE { code: "INVALID_VECTOR_TYPE", fluent: "INVALID_VECTOR_TYPE", severity: Error, schema: LEGACY_MESSAGE },
    IO { code: "IO", fluent: "IO", severity: Error, schema: LEGACY_MESSAGE },
    LIMIT { code: "LIMIT", fluent: "LIMIT", severity: Error, schema: LEGACY_MESSAGE },
    MISSING_RETURN { code: "MISSING_RETURN", fluent: "MISSING_RETURN", severity: Error, schema: LEGACY_MESSAGE },
    MODULE_LIMIT { code: "MODULE_LIMIT", fluent: "MODULE_LIMIT", severity: Error, schema: DETAIL },
    MODULE_NOT_RESOLVED { code: "MODULE_NOT_RESOLVED", fluent: "MODULE_NOT_RESOLVED", severity: Error, schema: LEGACY_MESSAGE },
    NAME_NOT_FOUND { code: "NAME_NOT_FOUND", fluent: "NAME_NOT_FOUND", severity: Error, schema: NAME_CONTEXT },
    NOT_CALLABLE { code: "NOT_CALLABLE", fluent: "NOT_CALLABLE", severity: Error, schema: LEGACY_MESSAGE },
    NOT_FOUND { code: "NOT_FOUND", fluent: "NOT_FOUND", severity: Error, schema: LEGACY_MESSAGE },
    NULL_POINTER_ACCESS { code: "NULL_POINTER_ACCESS", fluent: "NULL_POINTER_ACCESS", severity: Error, schema: LEGACY_MESSAGE },
    OVERRIDE_REQUIRED { code: "OVERRIDE_REQUIRED", fluent: "OVERRIDE_REQUIRED", severity: Error, schema: LEGACY_MESSAGE },
    OVERRIDE_WITHOUT_BASE { code: "OVERRIDE_WITHOUT_BASE", fluent: "OVERRIDE_WITHOUT_BASE", severity: Error, schema: LEGACY_MESSAGE },
    OUTPUT_ERROR { code: "OUTPUT_ERROR", fluent: "OUTPUT_ERROR", severity: Error, schema: LEGACY_MESSAGE },
    OUT_OF_RANGE { fluent: "out-of-range", severity: Error, schema: DETAIL },
    PARSE_ERROR { code: "PARSE_ERROR", fluent: "PARSE_ERROR", severity: Error, schema: LEGACY_MESSAGE },
    POINTER_LENGTH_MISMATCH { code: "POINTER_LENGTH_MISMATCH", fluent: "POINTER_LENGTH_MISMATCH", severity: Error, schema: LEGACY_MESSAGE },
    POINTER_TYPE_MISMATCH { code: "POINTER_TYPE_MISMATCH", fluent: "POINTER_TYPE_MISMATCH", severity: Error, schema: LEGACY_MESSAGE },
    PRIVATE_ACCESS { code: "PRIVATE_ACCESS", fluent: "PRIVATE_ACCESS", severity: Error, schema: LEGACY_MESSAGE },
    PROTECTED_ACCESS { code: "PROTECTED_ACCESS", fluent: "PROTECTED_ACCESS", severity: Error, schema: LEGACY_MESSAGE },
    PROCESS_LOG_WRITE { code: "PROCESS_LOG_WRITE", fluent: "PROCESS_LOG_WRITE", severity: Error, schema: LEGACY_MESSAGE },
    REQUEST_INVALID { code: "REQUEST_INVALID", fluent: "REQUEST_INVALID", severity: Error, schema: LEGACY_MESSAGE },
    RESOURCE_LIMIT { code: "RESOURCE_LIMIT", fluent: "RESOURCE_LIMIT", severity: Error, schema: LEGACY_MESSAGE },
    RETAIN_OVERFLOW { code: "RETAIN_OVERFLOW", fluent: "RETAIN_OVERFLOW", severity: Error, schema: LEGACY_MESSAGE },
    SCRAPER_INPUT { code: "SCRAPER_INPUT", fluent: "SCRAPER_INPUT", severity: Error, schema: LEGACY_MESSAGE },
    SERVER_STATE { code: "SERVER_STATE", fluent: "SERVER_STATE", severity: Error, schema: LEGACY_MESSAGE },
    SESSION_CONFIG { code: "SESSION_CONFIG", fluent: "SESSION_CONFIG", severity: Error, schema: LEGACY_MESSAGE },
    SESSION_REDEFINITION_IN_USE { code: "SESSION_REDEFINITION_IN_USE", fluent: "SESSION_REDEFINITION_IN_USE", severity: Error, schema: NAME_CONTEXT_RELEASE },
    STALE_HANDLE { code: "STALE_HANDLE", fluent: "STALE_HANDLE", severity: Error, schema: LEGACY_MESSAGE },
    START_NOT_FOUND { code: "START_NOT_FOUND", fluent: "START_NOT_FOUND", severity: Error, schema: LEGACY_MESSAGE },
    STATIC_INITIALIZATION_CYCLE { code: "STATIC_INITIALIZATION_CYCLE", fluent: "STATIC_INITIALIZATION_CYCLE", severity: Error, schema: LEGACY_MESSAGE },
    TLS_PROVIDER_UNAVAILABLE { code: "TLS_PROVIDER_UNAVAILABLE", fluent: "TLS_PROVIDER_UNAVAILABLE", severity: Error, schema: LEGACY_MESSAGE },
    TYPE_NAME_AS_VALUE { code: "TYPE_NAME_AS_VALUE", fluent: "TYPE_NAME_AS_VALUE", severity: Error, schema: LEGACY_MESSAGE },
    UNINITIALIZED_VALUE { code: "UNINITIALIZED_VALUE", fluent: "UNINITIALIZED_VALUE", severity: Error, schema: LEGACY_MESSAGE },
    UNKNOWN_TYPE { code: "UNKNOWN_TYPE", fluent: "UNKNOWN_TYPE", severity: Error, schema: LEGACY_MESSAGE },
    UNRESOLVED_TYPE { code: "UNRESOLVED_TYPE", fluent: "UNRESOLVED_TYPE", severity: Error, schema: LEGACY_MESSAGE },
    VECTOR_LENGTH_MISMATCH { code: "VECTOR_LENGTH_MISMATCH", fluent: "VECTOR_LENGTH_MISMATCH", severity: Error, schema: LEGACY_MESSAGE },
    WEB_LISTEN { code: "WEB_LISTEN", fluent: "WEB_LISTEN", severity: Error, schema: LEGACY_MESSAGE },
    STACK_OVERFLOW { fluent: "stack-overflow", severity: Error, schema: NAME },
}

impl DiagId {
    #[must_use]
    pub(crate) fn desc(self) -> &'static DiagDesc {
        &REGISTRY[usize::from(self.0)]
    }

    #[must_use]
    pub fn fluent_id(self) -> &'static str {
        self.desc().fluent_id
    }

    #[must_use]
    pub(crate) fn from_fluent_id(id: &str) -> Option<Self> {
        Self::all()
            .find(|candidate| candidate.fluent_id() == id)
            .or_else(|| Self::from_code(id))
    }

    #[must_use]
    pub fn code(self) -> &'static str {
        self.desc().code
    }

    #[must_use]
    pub fn from_code(code: &str) -> Option<Self> {
        Self::all().find(|id| id.code() == code)
    }

    /// Every registered identity, in table order.
    pub fn all() -> impl Iterator<Item = Self> {
        // The const assertion on `REGISTRY` guarantees `try_from` never fails.
        (0..REGISTRY.len())
            .filter_map(|index| u16::try_from(index).ok())
            .map(Self)
    }

    #[must_use]
    pub fn severity(self) -> Severity {
        self.desc().severity
    }

    #[must_use]
    pub fn warnings_allowed(self) -> bool {
        matches!(self.severity(), Severity::Warning)
    }

    /// Typed argument contract for this identity.
    #[must_use]
    pub fn argument_schema(self) -> &'static [ArgumentSpec] {
        self.desc().schema
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Severity {
    Error,
    Warning,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Level {
    Allow,
    Warn,
    Error,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LabelStyle {
    Primary,
    Secondary,
}

mod policy;
pub use policy::WarningPolicy;
use policy::{parse_config_string, strip_config_comment};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Label {
    pub span: Span,
    pub style: LabelStyle,
    pub text: Option<String>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ArgumentKind {
    Text,
    Signed,
    Unsigned,
    Boolean,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ArgumentSpec {
    pub name: &'static str,
    pub kind: ArgumentKind,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum DiagnosticValue {
    Text(String),
    Signed(i64),
    Unsigned(u64),
    Boolean(bool),
}

impl fmt::Display for DiagnosticValue {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Text(value) => formatter.write_str(value),
            Self::Signed(value) => value.fmt(formatter),
            Self::Unsigned(value) => value.fmt(formatter),
            Self::Boolean(value) => value.fmt(formatter),
        }
    }
}

impl DiagnosticValue {
    #[must_use]
    pub const fn kind(&self) -> ArgumentKind {
        match self {
            Self::Text(_) => ArgumentKind::Text,
            Self::Signed(_) => ArgumentKind::Signed,
            Self::Unsigned(_) => ArgumentKind::Unsigned,
            Self::Boolean(_) => ArgumentKind::Boolean,
        }
    }
}

impl From<String> for DiagnosticValue {
    fn from(value: String) -> Self {
        Self::Text(value)
    }
}

impl From<&str> for DiagnosticValue {
    fn from(value: &str) -> Self {
        Self::Text(value.into())
    }
}

impl From<i64> for DiagnosticValue {
    fn from(value: i64) -> Self {
        Self::Signed(value)
    }
}

impl From<u64> for DiagnosticValue {
    fn from(value: u64) -> Self {
        Self::Unsigned(value)
    }
}

impl From<bool> for DiagnosticValue {
    fn from(value: bool) -> Self {
        Self::Boolean(value)
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DiagnosticSpec {
    pub id: DiagId,
    /// Severity after warning policy, retained as a fact rather than encoded in prose.
    pub effective_severity: Severity,
    pub args: Vec<(String, DiagnosticValue)>,
    pub labels: Vec<Label>,
}

#[derive(Debug, Default)]
pub struct DiagnosticSink {
    specs: Vec<DiagnosticSpec>,
    levels: HashMap<DiagId, Level>,
    seen: HashSet<(DiagId, Span)>,
}

impl DiagnosticSink {
    /// Emits a cheap, unformatted diagnostic specification.
    pub fn emit(
        &mut self,
        id: DiagId,
        args: Vec<(String, DiagnosticValue)>,
        labels: Vec<Label>,
    ) -> bool {
        let level = self
            .levels
            .get(&id)
            .copied()
            .unwrap_or(match id.severity() {
                Severity::Error => Level::Error,
                Severity::Warning => Level::Warn,
            });
        if level == Level::Allow {
            return false;
        }
        if let Some(primary) = labels
            .iter()
            .find(|label| label.style == LabelStyle::Primary)
            && !self.seen.insert((id, primary.span))
        {
            return false;
        }
        let effective_severity = match level {
            Level::Allow => unreachable!("allowed diagnostics return before storage"),
            Level::Warn => Severity::Warning,
            Level::Error => Severity::Error,
        };
        self.specs.push(DiagnosticSpec {
            id,
            effective_severity,
            args,
            labels,
        });
        true
    }

    /// Applies an effective warning level. Hard errors cannot be suppressed.
    ///
    /// # Errors
    ///
    /// Returns an error when `Level::Allow` is requested for a hard diagnostic.
    pub fn set_level(&mut self, id: DiagId, level: Level) -> Result<(), &'static str> {
        if level == Level::Allow && !id.warnings_allowed() {
            return Err("hard diagnostics cannot be allowed");
        }
        self.levels.insert(id, level);
        Ok(())
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.specs.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.specs.is_empty()
    }

    #[must_use]
    pub fn specs(&self) -> &[DiagnosticSpec] {
        &self.specs
    }
}

#[derive(Clone, Debug)]
pub struct Diagnostic {
    pub code: &'static str,
    pub message: Box<str>,
    pub span: Span,
    pub structured: Option<Box<DiagnosticSpec>>,
}

impl Diagnostic {
    #[must_use]
    pub fn lexical(message: impl Into<String>, span: Span) -> Self {
        Self {
            code: "E0001",
            message: message.into().into_boxed_str(),
            span,
            structured: None,
        }
    }

    /// # Errors
    ///
    /// Returns an error when the labels or typed arguments violate the
    /// registered diagnostic contract.
    pub fn structured(
        id: DiagId,
        args: Vec<(String, DiagnosticValue)>,
        labels: Vec<Label>,
    ) -> Result<Self, String> {
        let span = labels
            .iter()
            .find(|label| label.style == LabelStyle::Primary)
            .ok_or_else(|| format!("diagnostic {} has no primary label", id.code()))?
            .span;
        let spec = DiagnosticSpec {
            id,
            effective_severity: id.severity(),
            args,
            labels,
        };
        validate_arguments(&spec)?;
        let message = render_structured_message(&spec);
        Ok(Self {
            code: id.code(),
            message: message.into_boxed_str(),
            span,
            structured: Some(Box::new(spec)),
        })
    }

    /// Builds a source-less structured diagnostic: no primary label and a
    /// synthetic zero span, for tool-boundary producers (e.g. `bnc`) that carry
    /// structured facts but have no BN source identity. Renders identically to
    /// [`Self::structured`].
    ///
    /// # Errors
    ///
    /// Returns an error when the arguments violate the code's schema.
    pub fn structured_source_less(
        id: DiagId,
        args: Vec<(String, DiagnosticValue)>,
    ) -> Result<Self, String> {
        let spec = DiagnosticSpec {
            id,
            effective_severity: id.severity(),
            args,
            labels: Vec::new(),
        };
        validate_arguments(&spec)?;
        let message = render_structured_message(&spec);
        let zero = Position {
            source_id: SourceId(0),
            revision: Revision(0),
            offset: 0,
            line: 0,
            column: 0,
        };
        Ok(Self {
            code: id.code(),
            message: message.into_boxed_str(),
            span: Span::new(zero, zero),
            structured: Some(Box::new(spec)),
        })
    }

    /// Creates a lexical diagnostic from the offending token and expectation.
    ///
    /// # Errors
    ///
    /// Returns an error when either required lexical fact is absent or has the
    /// wrong type.
    pub fn lexical_facts(
        found: impl Into<String>,
        expected: impl Into<String>,
        span: Span,
    ) -> Result<Self, String> {
        Self::structured(
            DiagId::LEXICAL,
            vec![
                ("found".into(), found.into().into()),
                ("expected".into(), expected.into().into()),
            ],
            vec![Label {
                span,
                style: LabelStyle::Primary,
                text: None,
            }],
        )
    }

    /// Creates a parser diagnostic from the required token and syntactic
    /// context.
    ///
    /// # Errors
    ///
    /// Returns an error when the parser facts do not satisfy the registry
    /// contract.
    pub fn parse_facts(
        expected: impl Into<String>,
        context: impl Into<String>,
        span: Span,
    ) -> Result<Self, String> {
        Self::structured(
            DiagId::PARSE,
            vec![
                ("expected".into(), expected.into().into()),
                ("context".into(), context.into().into()),
            ],
            vec![Label {
                span,
                style: LabelStyle::Primary,
                text: None,
            }],
        )
    }

    /// A syntax error that breaks a grammar rule rather than missing a token
    /// (`CONST requires an initializer`).
    ///
    /// # Errors
    ///
    /// Returns an error if the registry schema changes.
    pub(crate) fn parse_rule_facts(rule: impl Into<String>, span: Span) -> Result<Self, String> {
        Self::structured(
            DiagId::PARSE_RULE,
            vec![("rule".into(), rule.into().into())],
            vec![Label {
                span,
                style: LabelStyle::Primary,
                text: None,
            }],
        )
    }

    /// A parser message as its diagnostic: `expected X` is `E0100` with `X`
    /// as the expected fact; any other message states a rule (`E0101`).
    ///
    /// # Errors
    ///
    /// Returns an error if the registry schema changes.
    pub fn parse_message(message: &str, span: Span) -> Result<Self, String> {
        message.strip_prefix("expected ").map_or_else(
            || Self::parse_rule_facts(message, span),
            |expected| {
                Self::parse_facts(
                    expected,
                    bn_catalog::text("frontend", "msg.current_declaration_or_statement"),
                    span,
                )
            },
        )
    }

    fn build_single_text(id: DiagId, message: String, span: Span) -> Result<Self, String> {
        let [only] = id.argument_schema() else {
            return Err(message);
        };
        if only.kind != ArgumentKind::Text {
            return Err(message);
        }
        Self::structured(
            id,
            vec![(only.name.into(), DiagnosticValue::Text(message.clone()))],
            vec![Label {
                span,
                style: LabelStyle::Primary,
                text: None,
            }],
        )
        .map_err(|_| message)
    }

    /// Builds a structured diagnostic for an identity expecting one [`ArgumentKind::Text`].
    #[must_use]
    pub fn try_single_text(id: DiagId, message: impl Into<String>, span: Span) -> Option<Self> {
        Self::build_single_text(id, message.into(), span).ok()
    }

    /// Builds a structured diagnostic for a single free-text identity (`debug`
    /// panics; `release` falls back to an unstructured diagnostic).
    ///
    /// # Panics
    ///
    /// Panics in debug builds if `id` does not accept one [`ArgumentKind::Text`].
    #[must_use]
    pub fn single_text(id: DiagId, message: impl Into<String>, span: Span) -> Self {
        Self::build_single_text(id, message.into(), span).unwrap_or_else(|message| {
            #[cfg(debug_assertions)]
            {
                let _ = (&message, span, id);
                panic!("Diagnostic::single_text expects a single Text argument");
            }
            #[cfg(not(debug_assertions))]
            Self {
                code: id.code(),
                message: message.into(),
                span,
                structured: None,
            }
        })
    }

    /// Builds a `NAME_NOT_FOUND` diagnostic with `name`, `context`, and primary `span`.
    ///
    /// # Panics
    ///
    /// Panics if the `NAME_NOT_FOUND` registry schema changes.
    #[must_use]
    pub fn name_not_found(name: impl Into<String>, context: impl Into<String>, span: Span) -> Self {
        Self::structured(
            DiagId::NAME_NOT_FOUND,
            vec![
                ("name".into(), DiagnosticValue::Text(name.into())),
                ("context".into(), DiagnosticValue::Text(context.into())),
            ],
            vec![Label {
                span,
                style: LabelStyle::Primary,
                text: None,
            }],
        )
        .expect("name-not-found diagnostic schema")
    }

    /// Builds an `INDEX_OUT_OF_BOUNDS` diagnostic with `index`, `bound`, `context`, and primary `span`.
    ///
    /// # Panics
    ///
    /// Panics if the `INDEX_OUT_OF_BOUNDS` registry schema changes.
    #[must_use]
    pub fn index_out_of_bounds(
        index: impl fmt::Display,
        bound: impl fmt::Display,
        context: impl fmt::Display,
        span: Span,
    ) -> Self {
        Self::structured(
            DiagId::INDEX_OUT_OF_BOUNDS,
            vec![
                ("index".into(), DiagnosticValue::Text(index.to_string())),
                ("bound".into(), DiagnosticValue::Text(bound.to_string())),
                ("context".into(), DiagnosticValue::Text(context.to_string())),
            ],
            vec![Label {
                span,
                style: LabelStyle::Primary,
                text: None,
            }],
        )
        .expect("index-out-of-bounds diagnostic schema")
    }

    /// Builds a `TYPE_MISMATCH` diagnostic with `expected`, `actual`, `context`, and primary `span`.
    ///
    /// # Panics
    ///
    /// Panics if the `TYPE_MISMATCH` registry schema changes.
    #[must_use]
    pub fn type_mismatch(
        expected: impl Into<String>,
        actual: impl Into<String>,
        context: impl Into<String>,
        span: Span,
    ) -> Self {
        Self::structured(
            DiagId::TYPE_MISMATCH,
            vec![
                ("expected".into(), DiagnosticValue::Text(expected.into())),
                ("actual".into(), DiagnosticValue::Text(actual.into())),
                ("context".into(), DiagnosticValue::Text(context.into())),
            ],
            vec![Label {
                span,
                style: LabelStyle::Primary,
                text: None,
            }],
        )
        .expect("type-mismatch diagnostic schema")
    }

    /// Creates a diagnostic from facts that are independent of presentation.
    ///
    /// # Errors
    ///
    /// Returns an error when there is no primary label or the arguments do not
    /// match the registry schema for `id`.
    /// Converts diagnostics whose legacy code is already in the registry into
    /// the structured form consumed by the Fluent catalog.
    #[must_use]
    pub fn spec(&self) -> Option<DiagnosticSpec> {
        if let Some(spec) = &self.structured {
            return Some((**spec).clone());
        }
        let id = DiagId::from_code(self.code)?;
        if id == DiagId::LEXICAL {
            return Some(DiagnosticSpec {
                id,
                effective_severity: id.severity(),
                args: vec![
                    ("found".into(), self.message.to_string().into()),
                    ("expected".into(), "a valid Basic Next token".into()),
                ],
                labels: vec![Label {
                    span: self.span,
                    style: LabelStyle::Primary,
                    text: None,
                }],
            });
        }
        if id == DiagId::PARSE {
            return Some(DiagnosticSpec {
                id,
                effective_severity: id.severity(),
                args: vec![
                    (
                        "expected".into(),
                        self.message
                            .strip_prefix("expected ")
                            .unwrap_or(self.message.as_ref())
                            .to_string()
                            .into(),
                    ),
                    (
                        "context".into(),
                        bn_catalog::text("frontend", "msg.current_declaration_or_statement").into(),
                    ),
                ],
                labels: vec![Label {
                    span: self.span,
                    style: LabelStyle::Primary,
                    text: None,
                }],
            });
        }
        if id == DiagId::INDEX_OUT_OF_BOUNDS {
            return Some(DiagnosticSpec {
                id,
                effective_severity: id.severity(),
                args: vec![
                    ("index".into(), "unknown".into()),
                    ("bound".into(), "unknown".into()),
                    ("context".into(), self.message.to_string().into()),
                ],
                labels: vec![Label {
                    span: self.span,
                    style: LabelStyle::Primary,
                    text: None,
                }],
            });
        }
        if id == DiagId::TYPE_MISMATCH {
            return Some(DiagnosticSpec {
                id,
                effective_severity: id.severity(),
                args: vec![
                    ("expected".into(), "the operation's expected type".into()),
                    ("actual".into(), "an incompatible value".into()),
                    ("context".into(), self.message.to_string().into()),
                ],
                labels: vec![Label {
                    span: self.span,
                    style: LabelStyle::Primary,
                    text: None,
                }],
            });
        }
        Some(DiagnosticSpec {
            id,
            effective_severity: id.severity(),
            args: vec![("message".into(), self.message.to_string().into())],
            labels: vec![Label {
                span: self.span,
                style: LabelStyle::Primary,
                text: None,
            }],
        })
    }

    /// Renders through the structured catalog when this legacy code has a
    /// registered mapping, preserving the old renderer for unmigrated codes.
    #[must_use]
    pub fn render_with_catalog(&self, source: &SourceFile, catalog: &Catalog) -> String {
        let Some(spec) = self.spec() else {
            return self.render(source);
        };
        let Ok(rendered) = catalog.render(&spec) else {
            return self.render(source);
        };
        render_catalog_diagnostic(source, &rendered)
    }

    /// The first line of the rendered diagnostic, which names no source.
    #[must_use]
    pub fn headline(&self, catalog: &Catalog) -> String {
        let rendered = self.spec().and_then(|spec| catalog.render(&spec).ok());
        let plain = || format!("error[{}]: {}", self.code, self.message);
        rendered.map_or_else(plain, |rendered| headline(&rendered))
    }

    /// Applies the effective warning level before rendering a catalog-backed
    /// diagnostic. Hard errors remain renderable at `Level::Error`.
    #[must_use]
    pub fn render_with_catalog_and_policy(
        &self,
        source: &SourceFile,
        catalog: &Catalog,
        policy: &WarningPolicy,
    ) -> String {
        let Some(spec) = self.spec() else {
            return self.render(source);
        };
        match policy.level(spec.id) {
            Level::Allow => String::new(),
            Level::Warn => self.render_with_catalog(source, catalog),
            Level::Error => {
                let mut promoted = spec;
                promoted.effective_severity = Severity::Error;
                catalog.render(&promoted).map_or_else(
                    |_| self.render(source),
                    |rendered| render_catalog_diagnostic(source, &rendered),
                )
            }
        }
    }

    #[must_use]
    pub fn render(&self, source: &SourceFile) -> String {
        let (excerpt, _) = excerpt(source, self.span.start(), "");
        format!("error[{}]: {}{excerpt}", self.code, self.message)
    }
}

fn headline(rendered: &RenderedDiagnostic) -> String {
    let severity = match rendered.severity {
        Severity::Error => "error",
        Severity::Warning => "warning",
    };
    let (code, title) = (&rendered.code, &rendered.title);
    format!("{severity}[{code}]: {title}: {}", rendered.message)
}

fn render_catalog_diagnostic(source: &SourceFile, rendered: &RenderedDiagnostic) -> String {
    if rendered.labels.is_empty() {
        // A tool diagnostic (no source position): no excerpt.
        return headline(rendered) + &explanation(rendered, 1);
    }
    let position = rendered.labels.first().map_or(
        Position {
            source_id: source.source_id,
            revision: source.revision,
            offset: 0,
            line: 1,
            column: 1,
        },
        |label| label.span.start(),
    );
    let label = rendered
        .labels
        .first()
        .and_then(|label| label.text.as_deref())
        .unwrap_or("");
    let (excerpt, width) = excerpt(source, position, label);
    headline(rendered) + &excerpt + &explanation(rendered, width)
}

/// The source excerpt under a diagnostic's first line, and its gutter width: as
/// wide as the line number, so every `|` lines up and `^` is under the column.
fn excerpt(source: &SourceFile, position: Position, label: &str) -> (String, usize) {
    let width = position.line.to_string().len();
    let gutter = " ".repeat(width);
    let label = format!("{}{label}", if label.is_empty() { "" } else { " " });
    let text = format!(
        "\n{gutter}--> {name}:{line}:{column}\n{gutter} |\n{line:>width$} | {text}\n{gutter} | {padding}^{label}",
        name = source.name,
        line = position.line,
        column = position.column,
        text = source.line(position.line),
        padding = " ".repeat(position.column.saturating_sub(1)),
    );
    (text, width)
}

/// The catalog's causes and help, one line each, indented to the gutter `width`
/// (every diagnostic explains itself: what happened and what to do).
fn explanation(rendered: &RenderedDiagnostic, width: usize) -> String {
    use std::fmt::Write as _;
    let mut text = String::new();
    for cause in &rendered.causes {
        let _ = write!(text, "\n{:width$} = cause: {cause}", "");
    }
    if let Some(help) = &rendered.help {
        let _ = write!(text, "\n{:width$} = help: {help}", "");
    }
    text
}
#[cfg(test)]
#[path = "lib_tests.rs"]
mod tests;

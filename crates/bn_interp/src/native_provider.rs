// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! A library provider that calls thunks generated from a binding descriptor.
//! The context is built for the call. A `STRUCT` is one pointer.

use std::io::Write;

use bn_abi::thunk::{Entry, FieldKind};
use bn_diag::Diagnostic;
use bn_ir::binding::BindingTable;
use bn_rt::Policy;
use bn_source::{Position, Revision, SourceId, Span};
use bn_value::Value;

/// Finds the thunk of one native symbol.
pub type ThunkLookup = fn(&str) -> Option<&'static Entry>;

/// The fields of one generated C struct, in declaration order.
pub type FieldLookup = fn(&str) -> Option<&'static [FieldKind]>;

/// One library served through thunks.
pub struct NativeProvider;

/// The host of one call: where the context writes and which policy it carries.
pub struct CallHost<'a> {
    /// The program's standard output.
    pub output: &'a mut dyn Write,
    /// The policy ceiling of this call.
    pub policy: Policy,
    /// The program imported `HOST.Console`.
    pub console: bool,
    /// The program imported `HOST.FileSystem`.
    pub filesystem: bool,
}

impl NativeProvider {
    /// Checks every native and handle symbol against `thunks`.
    ///
    /// # Errors
    ///
    /// Returns `BINDING_INVALID` when a symbol has no thunk, or the thunk's
    /// parameter list differs from the record.
    pub fn load(
        _library: &str,
        path: &str,
        _table: &BindingTable,
        _thunks: ThunkLookup,
        _fields: FieldLookup,
    ) -> Result<Self, Diagnostic> {
        Err(refused(path, "stub"))
    }

    /// Marshals `arguments`, builds the context, and calls the member's thunk.
    ///
    /// # Errors
    ///
    /// Returns a diagnostic when the member or an argument cannot be marshalled.
    /// A failing thunk is `Ok` of `Value::Error` carrying that call's report.
    pub fn invoke(
        &self,
        _host: CallHost<'_>,
        _member: &str,
        _arguments: &[Value],
    ) -> Result<Value, Diagnostic> {
        Err(refused("", "stub"))
    }
}

fn refused(path: &str, detail: &str) -> Diagnostic {
    let span = call_span();
    match Diagnostic::structured(
        bn_diag::DiagId::BINDING_INVALID,
        vec![
            ("path".into(), path.into()),
            ("detail".into(), detail.into()),
        ],
        vec![bn_diag::Label {
            span,
            style: bn_diag::LabelStyle::Primary,
            text: None,
        }],
    ) {
        Ok(diagnostic) => diagnostic,
        Err(text) => Diagnostic {
            code: bn_diag::DiagId::BINDING_INVALID.code(),
            message: text.into(),
            span,
            structured: None,
        },
    }
}

fn call_span() -> Span {
    let position = Position {
        source_id: SourceId::UNKNOWN,
        revision: Revision::UNKNOWN,
        offset: 0,
        line: 1,
        column: 1,
    };
    Span {
        start: position,
        end: position,
    }
}

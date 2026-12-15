// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Adapter over `bn_frontend`'s AST-backed module parser for `bn_thunk_build`.

use std::collections::{BTreeMap, BTreeSet};

use bn_frontend::binding_resolve::{BindingFieldKind, ParsedModule};
use bn_ir::binding::BindingTable;

/// A field type a generated C struct can carry.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FieldType {
    /// A borrowed STRING payload.
    String,
    /// An integer widened to `int64_t`.
    Int64,
}

/// One field of an exported struct.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Field {
    /// The field name, as declared.
    pub name: String,
    /// Its C type.
    pub kind: FieldType,
}

/// An exported struct, its fields in declaration order.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct StructDef {
    /// The struct name, as declared.
    pub name: String,
    /// The fields in declaration order.
    pub fields: Vec<Field>,
}

/// The declared types of one member.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Signature {
    /// Each parameter's type, as written (`INTEGER`, `FLOAT[]`, `Event`).
    pub parameters: Vec<String>,
    /// The first word of the result type (`INT64` for `INT64 OR Error`);
    /// empty for a constructor.
    pub result: String,
    /// The full return type after `AS` (`INT64 OR NA OR Error`); empty for a
    /// constructor.
    pub full_result: String,
    /// Whether this member is `STATIC` (or a free function).
    pub is_static: bool,
    /// Whether this declaration is bodyless (no `END FUNCTION`).
    pub bodyless: bool,
}

/// The members, handle classes, constants, and structs of one module source,
/// parsed through `bn_frontend`.
#[derive(Clone, Debug)]
pub struct ModuleSource {
    inner: ParsedModule,
    structs: BTreeMap<String, StructDef>,
    signatures: BTreeMap<String, Signature>,
}

impl ModuleSource {
    /// Parses `source` through `bn_frontend`'s lexer and parser.
    ///
    /// # Errors
    ///
    /// Returns the first lexer or parser error when `source` cannot be parsed.
    pub fn parse(source: &str) -> Result<Self, String> {
        let inner = ParsedModule::parse(source)?;
        let structs = inner
            .structs()
            .map(|def| {
                (
                    def.name.clone(),
                    StructDef {
                        name: def.name.clone(),
                        fields: def
                            .fields
                            .iter()
                            .map(|field| Field {
                                name: field.name.clone(),
                                kind: match field.kind {
                                    BindingFieldKind::String => FieldType::String,
                                    BindingFieldKind::Int64 => FieldType::Int64,
                                },
                            })
                            .collect(),
                    },
                )
            })
            .collect();
        let signatures = inner
            .signatures()
            .map(|(name, sig)| {
                (
                    name.to_owned(),
                    Signature {
                        parameters: sig.parameters.clone(),
                        result: sig.result.clone(),
                        full_result: sig.full_result.clone(),
                        is_static: sig.is_static,
                        bodyless: sig.bodyless,
                    },
                )
            })
            .collect();
        Ok(Self {
            inner,
            structs,
            signatures,
        })
    }

    /// Resolves `raw` against this module using `bn_frontend`'s canonical resolver.
    pub(crate) fn resolve_binding(&self, raw: BindingTable) -> Result<BindingTable, String> {
        self.inner.resolve_binding(raw)
    }

    /// The declared types of `member` (`Logger.New`, `TOHOUR`).
    #[must_use]
    pub fn signature(&self, member: &str) -> Option<&Signature> {
        self.signatures.get(member)
    }

    /// Every declared member signature, sorted by qualified name.
    pub fn signatures(&self) -> impl Iterator<Item = (&str, &Signature)> {
        self.signatures
            .iter()
            .map(|(name, sig)| (name.as_str(), sig))
    }

    /// Classes extending `HOST.NativeHandle`.
    #[must_use]
    pub fn native_handle_classes(&self) -> &BTreeSet<String> {
        self.inner.native_handle_classes()
    }

    /// Exported module constants `(name, canonical_type, canonical_value)`.
    #[must_use]
    pub fn exported_constants(&self) -> &[(String, String, String)] {
        self.inner.exported_constants()
    }

    /// The exported struct named `name`.
    #[must_use]
    pub fn struct_def(&self, name: &str) -> Option<&StructDef> {
        self.structs.get(name)
    }

    /// `ty` with an import alias replaced by its module (`Other.Box` is
    /// `OtherLib.Box`); a type of this module is returned as written.
    #[must_use]
    pub fn qualified(&self, ty: &str) -> String {
        self.inner.qualified(ty)
    }

    /// Every exported struct, by name.
    pub fn structs(&self) -> impl Iterator<Item = &StructDef> {
        self.structs.values()
    }
}

#[cfg(test)]
#[path = "module_tests.rs"]
mod tests;

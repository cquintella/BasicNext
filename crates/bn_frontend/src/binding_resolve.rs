// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Public AST-backed `binding 2` extraction and resolution interface.
//!
//! Used by `bn_thunk_build` so build-time thunk generation and `bn_frontend`
//! compilation share one lexer, parser, and `bn-interface-3` resolver.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use bn_ir::binding::BindingTable;

use crate::ast::{DeclarationKind, Item, Program, Statement, TypeAtom, TypeReference};
use crate::module_binding::resolve_module_binding;
use crate::source::SourceFile;

/// The C ABI type of a supported exported `STRUCT` field.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BindingFieldKind {
    String,
    Int64,
}

impl BindingFieldKind {
    /// How the field crosses the C boundary.
    #[must_use]
    pub const fn abi_kind(self) -> bn_abi::thunk::FieldKind {
        match self {
            Self::String => bn_abi::thunk::FieldKind::String,
            Self::Int64 => bn_abi::thunk::FieldKind::Int64,
        }
    }
}

/// One field of an exported `STRUCT` with C ABI storage.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BindingField {
    pub name: String,
    pub kind: BindingFieldKind,
}

/// An exported `STRUCT` whose fields are all C ABI representable.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BindingStruct {
    pub name: String,
    pub fields: Vec<BindingField>,
}

/// Declared Basic Next signature of one module function or class member.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BindingSignature {
    pub parameters: Vec<String>,
    pub result: String,
    pub full_result: String,
    pub is_static: bool,
    pub bodyless: bool,
}

/// Parsed `.bn` module interface extracted directly from the `bn_frontend` AST.
#[derive(Clone, Debug)]
pub struct ParsedModule {
    program: Arc<Program>,
    structs: BTreeMap<String, BindingStruct>,
    signatures: BTreeMap<String, BindingSignature>,
    imports: BTreeMap<String, String>,
    native_handle_classes: BTreeSet<String>,
    exported_constants: Vec<(String, String, String)>,
}

impl ParsedModule {
    /// Parses `source` with the real Basic Next lexer and parser and extracts
    /// its module interface declarations.
    ///
    /// # Errors
    ///
    /// Returns the first lexer or parser diagnostic message on invalid syntax.
    pub fn parse(source: &str) -> Result<Self, String> {
        let file = SourceFile::new("module.bn", source);
        let tokens = crate::lexer::lex(&file).map_err(|diag| diag.message.to_string())?;
        let program = crate::parser::parse(&tokens).map_err(|diag| diag.message.to_string())?;
        Ok(Self::from_program(Arc::new(program)))
    }

    /// Extracts module interface declarations from a parsed `Program`.
    #[must_use]
    pub fn from_program(program: Arc<Program>) -> Self {
        let mut structs = BTreeMap::new();
        let mut signatures = BTreeMap::new();
        let mut imports = BTreeMap::new();
        let mut native_handle_aliases = BTreeSet::new();
        let mut native_handle_classes = BTreeSet::new();
        let mut exported_constants = Vec::new();
        let host_word = bn_catalog::text("frontend", "msg.host_3");

        for item in &program.items {
            match item {
                Item::Import { path, alias, .. } if path.len() == 2 && path[0] == host_word => {
                    let qualified = format!("{}.{}", path[0], path[1]);
                    if qualified == bn_types::HOST_NATIVE_HANDLE {
                        native_handle_aliases.insert(alias.clone());
                    }
                }
                Item::Import { path, alias, .. } if !path.is_empty() => {
                    imports.insert(alias.clone(), path.join("."));
                }
                Item::Constant {
                    exported: true,
                    name,
                    type_ref,
                    initializer,
                    ..
                } => {
                    exported_constants.push((
                        name.clone(),
                        canonical_const_type(type_ref),
                        canonical_const_value(initializer),
                    ));
                }
                Item::Declaration {
                    kind: DeclarationKind::Struct,
                    name,
                    statements,
                    ..
                } => {
                    if let Some(def) = extract_struct(name, statements) {
                        structs.insert(name.clone(), def);
                    }
                }
                Item::Declaration {
                    kind: DeclarationKind::Function,
                    name,
                    bodyless,
                    signature: Some(sig),
                    ..
                } => {
                    signatures.insert(name.clone(), build_free_signature(sig, *bodyless));
                }
                Item::Declaration {
                    kind: DeclarationKind::Class,
                    name,
                    base_class,
                    statements,
                    ..
                } => {
                    if let Some(base) = base_class
                        && base.alternatives.len() == 1
                    {
                        let base_name = atom_dotted_name(&base.alternatives[0]);
                        if base_name == bn_types::HOST_NATIVE_HANDLE
                            || native_handle_aliases.contains(&base_name)
                        {
                            native_handle_classes.insert(name.clone());
                        }
                    }
                    collect_class_signatures(name, statements, &mut signatures);
                }
                Item::Import { .. }
                | Item::Constant {
                    exported: false, ..
                }
                | Item::Declaration { .. } => {}
            }
        }

        Self {
            program,
            structs,
            signatures,
            imports,
            native_handle_classes,
            exported_constants,
        }
    }

    /// Looks up a declared member signature (`Class.Member` or free function).
    #[must_use]
    pub fn signature(&self, member: &str) -> Option<&BindingSignature> {
        self.signatures.get(member)
    }

    /// Iterates every declared member signature in sorted order.
    pub fn signatures(&self) -> impl Iterator<Item = (&str, &BindingSignature)> {
        self.signatures
            .iter()
            .map(|(name, sig)| (name.as_str(), sig))
    }

    /// Classes extending `HOST.NativeHandle`.
    #[must_use]
    pub fn native_handle_classes(&self) -> &BTreeSet<String> {
        &self.native_handle_classes
    }

    /// Exported constants `(name, canonical_type, canonical_value)`.
    #[must_use]
    pub fn exported_constants(&self) -> &[(String, String, String)] {
        &self.exported_constants
    }

    /// Looks up an exported struct definition.
    #[must_use]
    pub fn struct_def(&self, name: &str) -> Option<&BindingStruct> {
        self.structs.get(name)
    }

    /// Iterates every exported struct definition.
    pub fn structs(&self) -> impl Iterator<Item = &BindingStruct> {
        self.structs.values()
    }

    /// Qualifies `ty` using module imports (`Other.Box` -> `OtherLib.Box`).
    #[must_use]
    pub fn qualified(&self, ty: &str) -> String {
        match ty.split_once('.') {
            Some((alias, name)) => self
                .imports
                .get(alias)
                .map_or_else(|| ty.to_owned(), |module| format!("{module}.{name}")),
            None => self
                .imports
                .get(ty)
                .cloned()
                .unwrap_or_else(|| ty.to_owned()),
        }
    }

    /// Resolves `raw` against this module using the canonical frontend resolver.
    ///
    /// # Errors
    ///
    /// Returns a diagnostic message on any descriptor mismatch or invalid override.
    pub fn resolve_binding(&self, raw: BindingTable) -> Result<BindingTable, String> {
        resolve_module_binding(&self.program, raw)
    }
}

/// Parses `source` and resolves `raw` against it using the canonical frontend resolver.
///
/// # Errors
///
/// Returns why `source` could not be parsed or why `raw` does not match `source`.
pub fn resolve_binding_source(source: &str, raw: BindingTable) -> Result<BindingTable, String> {
    ParsedModule::parse(source)?.resolve_binding(raw)
}

fn collect_class_signatures(
    class_name: &str,
    statements: &[Statement],
    signatures: &mut BTreeMap<String, BindingSignature>,
) {
    for statement in statements {
        let Statement::MemberFunction {
            name,
            is_static,
            parameters,
            signature,
            body,
            ..
        } = statement
        else {
            continue;
        };
        let params = signature
            .as_ref()
            .map_or(parameters.as_slice(), |sig| sig.parameters.as_slice())
            .iter()
            .map(|p| format_type_reference(&p.type_ref))
            .collect();
        let full_result = signature
            .as_ref()
            .map(|sig| format_type_reference(&sig.return_type))
            .unwrap_or_default();
        let result = signature
            .as_ref()
            .map(|sig| payload_type_word(&sig.return_type, &full_result))
            .unwrap_or_default();
        signatures.insert(
            format!("{class_name}.{name}"),
            BindingSignature {
                parameters: params,
                result,
                full_result,
                is_static: *is_static || name == "CONSTRUCTOR",
                bodyless: name != "DESTRUCTOR"
                    && body
                        .as_ref()
                        .is_none_or(|block| block.statements.is_empty()),
            },
        );
    }
}

fn build_free_signature(sig: &crate::ast::FunctionSignature, bodyless: bool) -> BindingSignature {
    let full_result = format_type_reference(&sig.return_type);
    BindingSignature {
        parameters: sig
            .parameters
            .iter()
            .map(|p| format_type_reference(&p.type_ref))
            .collect(),
        result: payload_type_word(&sig.return_type, &full_result),
        full_result,
        is_static: true,
        bodyless,
    }
}

fn extract_struct(name: &str, statements: &[Statement]) -> Option<BindingStruct> {
    let mut fields = Vec::new();
    for statement in statements {
        let Statement::Binding { name, type_ref, .. } = statement else {
            continue;
        };
        if type_ref.alternatives.len() != 1 {
            return None;
        }
        let atom = &type_ref.alternatives[0];
        if !atom.parts.is_empty() || !atom.dimensions.is_empty() {
            return None;
        }
        let kind = match atom.name.as_str() {
            "STRING" => BindingFieldKind::String,
            "INTEGER" => BindingFieldKind::Int64,
            _ => return None,
        };
        fields.push(BindingField {
            name: name.clone(),
            kind,
        });
    }
    Some(BindingStruct {
        name: name.to_owned(),
        fields,
    })
}

fn atom_dotted_name(atom: &TypeAtom) -> String {
    let mut name = atom.name.clone();
    let mut parts = atom.parts.iter();
    while matches!(parts.next(), Some(part) if part == "Dot") {
        let Some(part) = parts.next() else { break };
        name.push('.');
        name.push_str(part);
    }
    name
}

fn canonical_const_type(type_ref: &TypeReference) -> String {
    let Some(atom) = type_ref.alternatives.first() else {
        return String::new();
    };
    match atom.name.as_str() {
        "INTEGER" => "INT32".to_owned(),
        "FLOAT" => "FLOAT64".to_owned(),
        other => other.to_owned(),
    }
}

fn canonical_const_value(initializer: &crate::ast::Expression) -> String {
    use crate::ast::{ExpressionKind, Literal};
    match &initializer.kind {
        ExpressionKind::Literal(
            Literal::Integer(v) | Literal::Float(v) | Literal::Special(v) | Literal::String(v),
        ) => v.clone(),
        ExpressionKind::Literal(Literal::Boolean(b)) => {
            if *b { "TRUE" } else { "FALSE" }.to_owned()
        }
        ExpressionKind::Literal(Literal::Null) => "NULL".to_owned(),
        ExpressionKind::Literal(Literal::NotAvailable) => "NA".to_owned(),
        ExpressionKind::Literal(Literal::EndOfFile) => "EOF".to_owned(),
        _ => String::new(),
    }
}

fn format_type_reference(type_ref: &TypeReference) -> String {
    type_ref
        .alternatives
        .iter()
        .map(format_type_atom)
        .collect::<Vec<_>>()
        .join(" OR ")
}

fn format_type_atom(atom: &TypeAtom) -> String {
    let mut out = atom.name.clone();
    let mut no_space_before_next = false;
    for part in &atom.parts {
        match part.as_str() {
            "Dot" => {
                out.push('.');
                no_space_before_next = true;
            }
            "LeftBracket" => {
                out.push('[');
                no_space_before_next = true;
            }
            "RightBracket" => {
                out.push(']');
                no_space_before_next = false;
            }
            "LeftParen" => {
                out.push('(');
                no_space_before_next = true;
            }
            "RightParen" => {
                out.push(')');
                no_space_before_next = false;
            }
            "Comma" => {
                out.push_str(", ");
                no_space_before_next = true;
            }
            word => {
                if !no_space_before_next {
                    out.push(' ');
                }
                out.push_str(word);
                no_space_before_next = false;
            }
        }
    }
    out
}

fn payload_type_word(type_ref: &TypeReference, full: &str) -> String {
    if type_ref.alternatives.len() == 2
        && type_ref.alternatives.iter().any(|a| a.name == "Error")
        && type_ref.alternatives.iter().any(|a| a.name == "NA")
    {
        return full.to_owned();
    }
    type_ref
        .alternatives
        .iter()
        .find(|atom| !matches!(atom.name.as_str(), "Error" | "NA"))
        .map(format_type_atom)
        .unwrap_or_default()
}

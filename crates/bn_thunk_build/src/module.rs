// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! What the generator reads from a library's `<Module>.bn`: the declared
//! parameter and result types of each member, handle classes extending
//! `HOST.NativeHandle`, exported constants, and exported structs.

use std::collections::{BTreeMap, BTreeSet};

const FUNCTION_WORD: &str = "FUNCTION ";
const CLASS_WORD: &str = "CLASS ";
const CLASS_END: &str = "END CLASS";
const FUNCTION_END: &str = "END FUNCTION";
const INTERFACE_WORD: &str = "INTERFACE ";
const INTERFACE_END: &str = "END INTERFACE";
const STRUCT_WORD: &str = "EXPORT STRUCT ";
const STRUCT_END: &str = "END STRUCT";
const EXPORT_CONST_WORD: &str = "EXPORT CONST ";
const TYPE_SEPARATOR: &str = " AS ";
const COMMENT: &str = "//";
const IMPORT_WORD: &str = "IMPORT ";
const HOST_NATIVE_HANDLE: &str = "HOST.NativeHandle";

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

/// The members, handle classes, constants, and structs of one module source.
#[derive(Clone, Debug, Default)]
pub struct ModuleSource {
    structs: BTreeMap<String, StructDef>,
    signatures: BTreeMap<String, Signature>,
    /// `IMPORT <Module> AS <alias>`, by alias.
    imports: BTreeMap<String, String>,
    /// Classes extending `HOST.NativeHandle` (or its imported alias).
    native_handle_classes: BTreeSet<String>,
    /// Exported module constants `(name, canonical_type, canonical_value)`.
    exported_constants: Vec<(String, String, String)>,
}

impl ModuleSource {
    /// Reads `source`. A member of a class is named `Class.Member`, as the
    /// descriptor names it; a module function by its own name. Interface
    /// members are skipped: no descriptor record serves them.
    ///
    /// # Errors
    ///
    /// Returns the offending line when a declaration cannot be read.
    pub fn parse(source: &str) -> Result<Self, String> {
        let mut module = Self::default();
        let lines: Vec<&str> = source
            .lines()
            .map(|line| line.split(COMMENT).next().unwrap_or_default().trim())
            .filter(|line| !line.is_empty())
            .collect();
        let mut class: Option<String> = None;
        let mut interface = false;
        let mut open_struct: Option<Option<StructDef>> = None;
        let mut in_body = false;
        let mut index = 0;
        while index < lines.len() {
            let trimmed = lines[index];
            index += 1;
            if in_body {
                if trimmed == FUNCTION_END {
                    in_body = false;
                }
                continue;
            }
            if let Some(maybe_def) = open_struct.as_mut() {
                if trimmed == STRUCT_END {
                    if let Some(Some(done)) = open_struct.take() {
                        module.structs.insert(done.name.clone(), done);
                    }
                } else if trimmed.contains(TYPE_SEPARATOR)
                    && let Some(def) = maybe_def.as_mut()
                {
                    if let Some(parsed) = field(trimmed)? {
                        def.fields.push(parsed);
                    } else {
                        *maybe_def = None;
                    }
                }
                continue;
            }
            if let Some(import) = trimmed.strip_prefix(IMPORT_WORD) {
                if let Some((module_name, alias)) = import.split_once(TYPE_SEPARATOR) {
                    module
                        .imports
                        .insert(alias.trim().to_owned(), module_name.trim().to_owned());
                }
                continue;
            }
            if let Some(const_rest) = trimmed.strip_prefix(EXPORT_CONST_WORD) {
                if let Some(parsed) = parse_exported_constant(const_rest) {
                    module.exported_constants.push(parsed);
                }
                continue;
            }
            if let Some(name) = trimmed.strip_prefix(STRUCT_WORD) {
                open_struct = Some(Some(StructDef {
                    name: name.trim().to_owned(),
                    fields: Vec::new(),
                }));
            } else if trimmed == CLASS_END {
                class = None;
            } else if trimmed == INTERFACE_END {
                interface = false;
            } else if let Some(rest) = after_word(trimmed, INTERFACE_WORD) {
                interface = !rest.is_empty();
            } else if let Some(rest) = after_word(trimmed, CLASS_WORD) {
                let name = rest.split_whitespace().next().map(str::to_owned);
                if let Some(ref class_name) = name
                    && extends_native_handle(rest, &module.imports)
                {
                    module.native_handle_classes.insert(class_name.clone());
                }
                class = name;
            } else if let Some(rest) = after_word(trimmed, FUNCTION_WORD) {
                if interface {
                    continue;
                }
                let is_static = class.is_none() || has_modifier(trimmed, "STATIC");
                let bodyless = is_bodyless_line(&lines, index, class.is_some());
                if !bodyless {
                    in_body = true;
                }
                let (name, signature) = member(rest, trimmed, is_static, bodyless)?;
                let key = class
                    .as_ref()
                    .map_or_else(|| name.clone(), |owner| format!("{owner}.{name}"));
                module.signatures.insert(key, signature);
            }
        }
        if open_struct.is_some() {
            return Err(format!("unclosed struct before {STRUCT_END}"));
        }
        Ok(module)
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
        &self.native_handle_classes
    }

    /// Exported module constants `(name, canonical_type, canonical_value)`.
    #[must_use]
    pub fn exported_constants(&self) -> &[(String, String, String)] {
        &self.exported_constants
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
        match ty.split_once('.') {
            Some((alias, name)) => self
                .imports
                .get(alias)
                .map_or_else(|| ty.to_owned(), |module| format!("{module}.{name}")),
            None => ty.to_owned(),
        }
    }

    /// Every exported struct, by name.
    pub fn structs(&self) -> impl Iterator<Item = &StructDef> {
        self.structs.values()
    }
}

fn extends_native_handle(class_header: &str, imports: &BTreeMap<String, String>) -> bool {
    let words: Vec<&str> = class_header.split_whitespace().collect();
    let Some(pos) = words.iter().position(|&w| w == "EXTENDS") else {
        return false;
    };
    let Some(&base) = words.get(pos + 1) else {
        return false;
    };
    base == HOST_NATIVE_HANDLE
        || imports
            .get(base)
            .is_some_and(|target| target == HOST_NATIVE_HANDLE)
}

fn is_bodyless_line(lines: &[&str], next_index: usize, in_class: bool) -> bool {
    let Some(&next) = lines.get(next_index) else {
        return true;
    };
    if next == FUNCTION_END {
        return false;
    }
    if in_class {
        if next == CLASS_END {
            return true;
        }
        let first = next.split_whitespace().next().unwrap_or_default();
        if matches!(
            first,
            "PUBLIC" | "PRIVATE" | "PROTECTED" | "STATIC" | "OVERRIDE" | "FUNCTION"
        ) {
            return true;
        }
        if first == "CONST" {
            return !has_end_function_before(lines, next_index, true);
        }
        false
    } else {
        let first = next.split_whitespace().next().unwrap_or_default();
        if matches!(
            first,
            "EXPORT" | "CLASS" | "STRUCT" | "INTERFACE" | "FUNCTION"
        ) {
            return true;
        }
        if next.starts_with("ASYNC FUNCTION ") {
            return true;
        }
        if first == "CONST" {
            return !has_end_function_before(lines, next_index, false);
        }
        false
    }
}

fn has_end_function_before(lines: &[&str], start: usize, in_class: bool) -> bool {
    for &line in &lines[start..] {
        if line == FUNCTION_END {
            return true;
        }
        let first = line.split_whitespace().next().unwrap_or_default();
        if in_class {
            if line == CLASS_END
                || matches!(
                    first,
                    "PUBLIC" | "PRIVATE" | "PROTECTED" | "STATIC" | "OVERRIDE" | "FUNCTION"
                )
            {
                return false;
            }
        } else if matches!(
            first,
            "EXPORT" | "CLASS" | "STRUCT" | "INTERFACE" | "FUNCTION"
        ) {
            return false;
        }
    }
    false
}

fn has_modifier(line: &str, modifier: &str) -> bool {
    for word in line.split_whitespace() {
        if word == "FUNCTION" {
            return false;
        }
        if word == modifier {
            return true;
        }
    }
    false
}

fn parse_exported_constant(rest: &str) -> Option<(String, String, String)> {
    let (lhs, rhs) = rest.split_once('=')?;
    let value = rhs.trim();
    let (name, explicit_ty) = match lhs.split_once(TYPE_SEPARATOR) {
        Some((n, t)) => (n.trim(), Some(t.trim())),
        None => (lhs.trim(), None),
    };
    let canonical_ty = match explicit_ty {
        Some("INTEGER") => "INT32",
        Some("FLOAT") => "FLOAT64",
        Some(other) => other,
        None => infer_const_type(value),
    };
    let canonical_val = value
        .strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .unwrap_or(value);
    Some((
        name.to_owned(),
        canonical_ty.to_owned(),
        canonical_val.to_owned(),
    ))
}

fn infer_const_type(value: &str) -> &'static str {
    if value == "TRUE" || value == "FALSE" {
        "BOOLEAN"
    } else if value.starts_with('"') && value.ends_with('"') {
        "STRING"
    } else if value.contains('.') {
        "FLOAT64"
    } else {
        "INT32"
    }
}

/// The text after `word` when `line` is a declaration that starts with it,
/// after any `EXPORT`, `PUBLIC`, `PRIVATE`, `PROTECTED`, `STATIC` or `OVERRIDE` prefix.
fn after_word<'a>(line: &'a str, word: &str) -> Option<&'a str> {
    let mut rest = line;
    loop {
        if let Some(found) = rest.strip_prefix(word) {
            return Some(found.trim());
        }
        let (first, tail) = rest.split_once(' ')?;
        if !matches!(
            first,
            "EXPORT" | "PUBLIC" | "PRIVATE" | "PROTECTED" | "STATIC" | "OVERRIDE"
        ) {
            return None;
        }
        rest = tail.trim_start();
    }
}

fn member(
    rest: &str,
    line: &str,
    is_static: bool,
    bodyless: bool,
) -> Result<(String, Signature), String> {
    let (name, after_name) = rest
        .split_once('(')
        .ok_or_else(|| format!("no parameter list: {line}"))?;
    let mut depth = 1usize;
    let mut close_at = None;
    for (idx, ch) in after_name.char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    close_at = Some(idx);
                    break;
                }
            }
            _ => {}
        }
    }
    let close_at = close_at.ok_or_else(|| format!("unclosed parameter list: {line}"))?;
    let inside = after_name
        .get(..close_at)
        .ok_or_else(|| format!("unclosed parameter list: {line}"))?;
    let after = after_name.get(close_at + 1..).unwrap_or_default();
    let parameters = if inside.trim().is_empty() {
        Vec::new()
    } else {
        split_top_level_params(inside)
            .into_iter()
            .map(|parameter| {
                parameter
                    .split_once(TYPE_SEPARATOR)
                    .map(|(_, ty)| ty.trim().to_owned())
                    .ok_or_else(|| format!("untyped parameter: {line}"))
            })
            .collect::<Result<_, _>>()?
    };
    let full_result = after
        .trim()
        .strip_prefix(TYPE_SEPARATOR.trim_start())
        .map(|ty| ty.trim().to_owned())
        .unwrap_or_default();
    let result = if full_result.is_empty() {
        String::new()
    } else if matches!(full_result.as_str(), "Error OR NA" | "NA OR Error") {
        full_result.clone()
    } else {
        full_result
            .split_whitespace()
            .next()
            .unwrap_or_default()
            .to_owned()
    };
    Ok((
        name.trim().to_owned(),
        Signature {
            parameters,
            result,
            full_result,
            is_static,
            bodyless,
        },
    ))
}

fn split_top_level_params(inside: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut depth = 0usize;
    let mut start = 0usize;
    for (idx, ch) in inside.char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => {
                if let Some(part) = inside.get(start..idx) {
                    parts.push(part);
                }
                start = idx + 1;
            }
            _ => {}
        }
    }
    if let Some(part) = inside.get(start..) {
        parts.push(part);
    }
    parts
}

fn field(line: &str) -> Result<Option<Field>, String> {
    let (name, ty) = line
        .split_once(TYPE_SEPARATOR)
        .ok_or_else(|| format!("untyped field: {line}"))?;
    let base_ty = ty.split('=').next().unwrap_or_default().trim();
    let kind = match base_ty {
        "STRING" => FieldType::String,
        "INTEGER" => FieldType::Int64,
        _ => return Ok(None),
    };
    Ok(Some(Field {
        name: name.trim().to_owned(),
        kind,
    }))
}

#[cfg(test)]
#[path = "module_tests.rs"]
mod tests;

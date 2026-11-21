// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! What the generator reads from a library's `<Module>.bn`: the declared
//! parameter and result types of each member, and the exported structs. The
//! module is the library's declaration, so these lines are its shape; a body
//! is never read.

use std::collections::BTreeMap;

const FUNCTION_WORD: &str = "FUNCTION ";
const CLASS_WORD: &str = "CLASS ";
const CLASS_END: &str = "END CLASS";
const INTERFACE_WORD: &str = "INTERFACE ";
const INTERFACE_END: &str = "END INTERFACE";
const STRUCT_WORD: &str = "EXPORT STRUCT ";
const STRUCT_END: &str = "END STRUCT";
const TYPE_SEPARATOR: &str = " AS ";
const COMMENT: &str = "//";
const IMPORT_WORD: &str = "IMPORT ";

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
}

/// The members and structs of one module source.
#[derive(Clone, Debug, Default)]
pub struct ModuleSource {
    structs: BTreeMap<String, StructDef>,
    signatures: BTreeMap<String, Signature>,
    /// `IMPORT <Module> AS <alias>`, by alias.
    imports: BTreeMap<String, String>,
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
        let mut class: Option<String> = None;
        let mut interface = false;
        let mut open_struct: Option<Option<StructDef>> = None;
        for line in source.lines() {
            let trimmed = line.split(COMMENT).next().unwrap_or_default().trim();
            if trimmed.is_empty() {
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
                class = rest.split_whitespace().next().map(str::to_owned);
            } else if let Some(rest) = after_word(trimmed, FUNCTION_WORD) {
                if interface {
                    continue;
                }
                let (name, signature) = member(rest, trimmed)?;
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

    /// The exported struct named `name`.
    #[must_use]
    pub fn struct_def(&self, name: &str) -> Option<&StructDef> {
        self.structs.get(name)
    }

    /// `ty` with an import alias replaced by its module (`Data.DataFrame` is
    /// `BNData.DataFrame`); a type of this module is returned as written.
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

/// The text after `word` when `line` is a declaration that starts with it,
/// after any `EXPORT`, `PUBLIC`, `PRIVATE`, `PROTECTED` or `STATIC` prefix.
fn after_word<'a>(line: &'a str, word: &str) -> Option<&'a str> {
    let mut rest = line;
    loop {
        if let Some(found) = rest.strip_prefix(word) {
            return Some(found.trim());
        }
        let (first, tail) = rest.split_once(' ')?;
        if !matches!(
            first,
            "EXPORT" | "PUBLIC" | "PRIVATE" | "PROTECTED" | "STATIC"
        ) {
            return None;
        }
        rest = tail.trim_start();
    }
}

fn member(rest: &str, line: &str) -> Result<(String, Signature), String> {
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
    let result = after
        .trim()
        .strip_prefix(TYPE_SEPARATOR.trim_start())
        .map(|ty| {
            let trimmed = ty.trim();
            if matches!(trimmed, "Error OR NA" | "NA OR Error") {
                trimmed
            } else {
                trimmed.split_whitespace().next().unwrap_or_default()
            }
        })
        .unwrap_or_default()
        .to_owned();
    Ok((name.trim().to_owned(), Signature { parameters, result }))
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
mod tests {
    use super::*;

    const SOURCE: &str = "\
// A comment with FUNCTION Fake() in it\n\
EXPORT STRUCT Event\n\
    code AS INTEGER\n\
    text AS STRING\n\
END STRUCT\n\
EXPORT INTERFACE Value\n\
    FUNCTION Skipped() AS INTEGER\n\
END INTERFACE\n\
EXPORT CLASS Logger IMPLEMENTS Value\n\
    PUBLIC STATIC FUNCTION New(label AS STRING, sizes AS INTEGER[]) AS Logger OR Error\n\
    END FUNCTION\n\
    PUBLIC FUNCTION CONSTRUCTOR(start AS INT64)\n\
    END FUNCTION\n\
END CLASS\n\
EXPORT FUNCTION TOHOUR(stamp AS INT64) AS INTEGER\n\
END FUNCTION\n";

    #[test]
    fn members_are_named_as_the_descriptor_names_them() {
        let module = ModuleSource::parse(SOURCE).expect("parse");
        let new = module.signature("Logger.New").expect("Logger.New");
        assert_eq!(new.parameters, ["STRING", "INTEGER[]"]);
        assert_eq!(new.result, "Logger");
        let constructor = module.signature("Logger.CONSTRUCTOR").expect("constructor");
        assert_eq!(constructor.parameters, ["INT64"]);
        assert!(constructor.result.is_empty());
        assert_eq!(
            module.signature("TOHOUR").expect("TOHOUR").result,
            "INTEGER"
        );
        assert!(module.signature("Skipped").is_none());
        assert!(module.signature("Value.Skipped").is_none());
        assert!(module.signature("Fake").is_none());
    }

    #[test]
    fn structs_keep_their_field_order() {
        let module = ModuleSource::parse(SOURCE).expect("parse");
        let event = module.struct_def("Event").expect("Event");
        let kinds: Vec<FieldType> = event.fields.iter().map(|field| field.kind).collect();
        assert_eq!(kinds, [FieldType::Int64, FieldType::String]);
    }

    #[test]
    fn an_unclosed_struct_or_parameter_list_is_refused() {
        assert!(ModuleSource::parse("EXPORT STRUCT A\n    x AS INTEGER\n").is_err());
        assert!(ModuleSource::parse("FUNCTION F(a AS INTEGER\n").is_err());
        let skipped =
            ModuleSource::parse("EXPORT STRUCT A\n    x AS FLOAT\nEND STRUCT\n").expect("parse");
        assert!(skipped.struct_def("A").is_none());
    }
}

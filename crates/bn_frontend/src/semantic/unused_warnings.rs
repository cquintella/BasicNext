// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Unused-import and unused-binding warning collection for analyzed modules.

#![allow(clippy::wildcard_imports)]
use super::*;
use crate::diagnostic::DiagId;

pub(crate) fn unused_import_warnings(
    program: &Program,
    model: &SemanticModel,
    type_alias_uses: &HashSet<String>,
) -> Vec<Diagnostic> {
    let used_symbols = model
        .expressions
        .iter()
        .filter_map(|expression| expression.symbol_id)
        .collect::<HashSet<_>>();
    // The capabilities the imported libraries write through (`uses`).
    let library_uses = program
        .items
        .iter()
        .filter_map(|item| match item {
            Item::Import { path, .. } if path.len() == 1 => {
                model.library_capabilities.get(&path[0])
            }
            _ => None,
        })
        .flatten()
        .collect::<HashSet<_>>();
    program
        .items
        .iter()
        .filter_map(|item| {
            let Item::Import {
                exported,
                path,
                alias,
                span,
            } = item
            else {
                return None;
            };
            let grants_capability = grants_library_capability(path, &library_uses);
            if *exported || type_alias_uses.contains(alias) || grants_capability {
                return None;
            }
            let symbol = model
                .symbols
                .iter()
                .find(|symbol| symbol.name == *alias && symbol.span == *span)?;
            (!used_symbols.contains(&symbol.id)).then(|| {
                Diagnostic::structured(
                    DiagId::UNUSED_IMPORT,
                    vec![("module".into(), DiagnosticValue::Text(alias.clone()))],
                    vec![Label {
                        span: *span,
                        style: LabelStyle::Primary,
                        text: None,
                    }],
                )
                .expect("unused import diagnostic schema")
            })
        })
        .collect()
}

/// An imported library writes through the `HOST` capabilities its binding
/// descriptor names (`uses`), and a program imports every capability it
/// uses directly: such an import is used even with no member access, and
/// removing it would break the program.
fn grants_library_capability(path: &[String], library_uses: &HashSet<&String>) -> bool {
    matches!(path, [host, capability] if host == bn_catalog::text("frontend", "msg.host_3")
        && library_uses.contains(capability))
}

pub(crate) fn unused_binding_warnings(program: &Program, model: &SemanticModel) -> Vec<Diagnostic> {
    let used_symbols = model
        .expressions
        .iter()
        .filter_map(|expression| expression.symbol_id)
        .collect::<HashSet<_>>();
    let used_members = model
        .expressions
        .iter()
        .filter_map(|expression| expression.member_target.as_ref())
        .chain(&model.destructured_fields)
        .filter_map(|target| Some((target.owner.as_deref()?, target.name.as_str())))
        .collect::<HashSet<_>>();
    let mut candidates = Vec::new();
    for item in &program.items {
        match item {
            Item::Constant { .. } | Item::Import { .. } => {}
            Item::Declaration {
                kind: DeclarationKind::Class,
                name,
                statements,
                ..
            } => class_binding_candidates(name, statements, &mut candidates),
            // A STRUCT field is a member read through a value (`r.name`), never a
            // local; every field is public, so an exported STRUCT's fields may be
            // read by another module.
            Item::Declaration {
                kind: DeclarationKind::Struct,
                name,
                exported,
                statements,
                ..
            } => {
                if !*exported {
                    class_binding_candidates(name, statements, &mut candidates);
                }
            }
            Item::Declaration { statements, .. } => {
                binding_candidates(statements, &mut candidates);
            }
        }
    }
    candidates.extend(
        model
            .symbols
            .iter()
            .filter(|symbol| model.tested_names.contains(&symbol.id))
            .map(|symbol| BindingCandidate {
                name: symbol.name.clone(),
                span: symbol.span,
                member_owner: None,
            }),
    );
    candidates
        .into_iter()
        .filter_map(|candidate| {
            let BindingCandidate {
                name,
                span,
                member_owner,
            } = candidate;
            let symbol = model
                .symbols
                .iter()
                .find(|symbol| symbol.name == name && symbol.span == span)?;
            let member_used = member_owner.as_deref().is_some_and(|owner| {
                used_members.iter().any(|(used_owner, used_name)| {
                    *used_name == name
                        && (*used_owner == owner || used_owner.rsplit('.').next() == Some(owner))
                })
            });
            (!used_symbols.contains(&symbol.id) && !member_used).then(|| {
                Diagnostic::structured(
                    DiagId::UNUSED_BINDING,
                    vec![("name".into(), DiagnosticValue::Text(name.clone()))],
                    vec![Label {
                        span,
                        style: LabelStyle::Primary,
                        text: None,
                    }],
                )
                .expect("unused binding diagnostic schema")
            })
        })
        .collect()
}

struct BindingCandidate {
    name: String,
    span: Span,
    member_owner: Option<String>,
}

fn class_binding_candidates(
    owner: &str,
    statements: &[Statement],
    candidates: &mut Vec<BindingCandidate>,
) {
    for statement in statements {
        match statement {
            Statement::Binding {
                name,
                additional_names,
                additional_name_spans,
                visibility,
                span,
                ..
            } if !matches!(
                *visibility,
                Some(crate::ast::Visibility::Public | crate::ast::Visibility::Protected)
            ) =>
            {
                candidates.push(BindingCandidate {
                    name: name.clone(),
                    span: *span,
                    member_owner: Some(owner.to_string()),
                });
                candidates.extend(additional_names.iter().enumerate().map(|(index, name)| {
                    BindingCandidate {
                        name: name.clone(),
                        span: additional_name_spans.get(index).copied().unwrap_or(*span),
                        member_owner: Some(owner.to_string()),
                    }
                }));
            }
            Statement::Binding { .. } => {}
            Statement::MemberFunction {
                body: Some(body), ..
            } => binding_candidates(&body.statements, candidates),
            _ => binding_candidates(std::slice::from_ref(statement), candidates),
        }
    }
}

fn binding_candidates(statements: &[Statement], candidates: &mut Vec<BindingCandidate>) {
    for statement in statements {
        match statement {
            Statement::Binding {
                name,
                additional_names,
                additional_name_spans,
                span,
                ..
            } => {
                candidates.push(BindingCandidate {
                    name: name.clone(),
                    span: *span,
                    member_owner: None,
                });
                candidates.extend(additional_names.iter().enumerate().map(|(index, name)| {
                    BindingCandidate {
                        name: name.clone(),
                        span: additional_name_spans.get(index).copied().unwrap_or(*span),
                        member_owner: None,
                    }
                }));
            }
            Statement::If {
                branches,
                otherwise,
                ..
            } => {
                for branch in branches {
                    binding_candidates(&branch.body.statements, candidates);
                }
                if let Some(otherwise) = otherwise {
                    binding_candidates(&otherwise.statements, candidates);
                }
            }
            Statement::While { body, .. }
            | Statement::Repeat { body, .. }
            | Statement::For { body, .. }
            | Statement::MemberFunction {
                body: Some(body), ..
            } => binding_candidates(&body.statements, candidates),
            _ => {}
        }
    }
}

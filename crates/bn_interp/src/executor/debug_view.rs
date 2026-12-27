// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! What an interactive debugger sees at a pause (`bni dap`): the bindings
//! and values of the frame, with each object shown from the ARC core (class,
//! id, strong count; its fields and an `[arc]` child), and every live
//! object (proposal `arc-shared-core-0.6.5`, "Inspection").

#![allow(clippy::wildcard_imports)]
use super::ownership::id_of;
use super::*;

/// The bindings of a frame as they are at an instruction, by name. Keeping them
/// copies no `STRING` and no vector: their text is made when they are shown.
#[derive(Clone, Debug)]
pub struct KeptBindings(Vec<KeptBinding>);

#[derive(Clone, Debug)]
pub struct KeptBinding {
    pub name: String,
    kept: Kept,
}

#[derive(Clone, Debug)]
enum Kept {
    Value(Value),
    /// What is said of an object inside another one.
    Text(String),
    /// An object and its fields, which only its run reads.
    Object {
        text: String,
        children: Vec<KeptBinding>,
    },
}

impl Kept {
    fn text(&self) -> String {
        match self {
            Self::Value(value) => debug_text(value),
            Self::Text(text) | Self::Object { text, .. } => text.clone(),
        }
    }
}

impl KeptBinding {
    fn shown(&self) -> DebugVariable {
        DebugVariable {
            name: self.name.clone(),
            value: self.kept.text(),
            children: match &self.kept {
                Kept::Object { children, .. } => children.iter().map(Self::shown).collect(),
                Kept::Value(_) | Kept::Text(_) => Vec::new(),
            },
        }
    }
}

impl KeptBindings {
    /// The bindings as a debugger shows them.
    #[must_use]
    pub fn shown(&self) -> Vec<DebugVariable> {
        self.iter().map(KeptBinding::shown).collect()
    }

    /// The bindings, by name.
    pub fn iter(&self) -> std::slice::Iter<'_, KeptBinding> {
        self.0.iter()
    }
}

impl<'a> IntoIterator for &'a KeptBindings {
    type Item = &'a KeptBinding;
    type IntoIter = std::slice::Iter<'a, KeptBinding>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

/// What a debugger sees of a frame, whose text is made when it is shown.
#[derive(Clone, Debug)]
pub struct KeptView {
    pub variables: KeptBindings,
    /// Every live object of the ARC core.
    pub arc: Vec<DebugVariable>,
}

impl KeptView {
    #[must_use]
    pub fn shown(&self) -> DebugView {
        DebugView {
            variables: self.variables.shown(),
            arc: self.arc.clone(),
        }
    }
}

impl Executor<'_, '_> {
    /// The frame's bindings and values, and the core's live objects.
    pub(crate) fn debug_view(
        &self,
        function: &Function,
        symbols: &SymbolSlots,
        span: Span,
    ) -> KeptView {
        let arc = self
            .arc
            .snapshot()
            .into_iter()
            .map(|object| DebugVariable {
                name: object.id.to_string(),
                value: format!("{} (strong {})", object.class, object.strong),
                children: Vec::new(),
            })
            .collect();
        KeptView {
            variables: self.debug_bindings(function, symbols, span),
            arc,
        }
    }

    /// The frame's bindings, by name.
    pub(crate) fn debug_bindings(
        &self,
        function: &Function,
        symbols: &SymbolSlots,
        span: Span,
    ) -> KeptBindings {
        let frame = self.ownership_frames.last();
        let mut bindings = symbols
            .iter()
            .filter(|(symbol, _)| self.is_reached(*symbol, span))
            .map(|(symbol, value)| {
                let is_weak = frame.is_some_and(|frame| frame.is_weak(symbol));
                let name = function
                    .symbol_names
                    .get(&symbol)
                    .cloned()
                    .unwrap_or_else(|| format!("symbol#{}", symbol.value()));
                let kept = self.kept(value, is_weak);
                KeptBinding { name, kept }
            })
            .collect::<Vec<_>>();
        bindings.sort_by(|left, right| left.name.cmp(&right.name));
        KeptBindings(bindings)
    }

    /// Whether the statement at `span` can name `symbol`.
    pub(super) fn is_reached(&self, symbol: SymbolId, span: Span) -> bool {
        self.debug_reach.is_none_or(|reach| reach(symbol, span))
    }

    /// One binding or value: an object (or a weak binding to one) is shown
    /// from the core, with its fields and an `[arc]` child; anything else as
    /// its value.
    fn kept(&self, value: &Value, weak: bool) -> Kept {
        let Value::Object { handle, class } = value else {
            return Kept::Value(value.clone());
        };
        let id = id_of(*handle);
        let Some(info) = self.arc.info(id) else {
            return Kept::Text(if weak { "→ dead (NULL)" } else { "dead" }.into());
        };
        let shown = format!("{}{}", info.class, info.id);
        let text = if weak {
            format!("→ {shown} (alive)")
        } else {
            format!("{shown} (strong {})", info.strong)
        };
        let mut children = self
            .module
            .field_layouts
            .get(class.as_ref())
            .zip(
                self.objects
                    .get(*handle, 0, bn_source::Span::unknown())
                    .ok(),
            )
            .map(|(layout, instance)| {
                layout
                    .fields
                    .iter()
                    .zip(instance.fields.iter())
                    .map(|(entry, field)| {
                        let name = usize::try_from(entry.id.value())
                            .ok()
                            .and_then(|index| self.module.field_names.get(index))
                            .cloned()
                            .unwrap_or_default();
                        (name, field)
                    })
                    .filter(|(name, _)| !bn_ir::names::is_hidden_field(name))
                    .map(|(name, field)| KeptBinding {
                        name,
                        kept: match field {
                            Value::Object { .. } => Kept::Text(self.debug_field(field)),
                            other => Kept::Value(other.clone()),
                        },
                    })
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        children.push(KeptBinding {
            name: "[arc]".into(),
            kept: Kept::Text(format!(
                "id {}, strong {}, generation {}",
                info.id,
                info.strong,
                info.id.generation()
            )),
        });
        Kept::Object { text, children }
    }

    /// The text of one value, as a binding that holds it shows.
    pub(super) fn debug_value(&self, value: &Value) -> String {
        self.kept(value, false).text()
    }

    /// A field's value, one level deep: an object shows as `Class#id`.
    pub(super) fn debug_field(&self, field: &Value) -> String {
        match field {
            Value::Object { handle, .. } => self.arc.info(id_of(*handle)).map_or_else(
                || "dead".into(),
                |info| format!("{}{} (strong {})", info.class, info.id, info.strong),
            ),
            other => debug_text(other),
        }
    }
}

/// A value that is not an object, as a debugger shows it
/// (`language/0.7/ide-tooling.md`): a scalar is the text `PRINT` writes and
/// its canonical type name, a `STRING` between double quotes; `NULL`, `NA`,
/// `EOF` and every other value, the text `PRINT` writes.
fn debug_text(value: &Value) -> String {
    let type_name = match value {
        Value::Integer(_, ty) => bn_types::integer_type_name(*ty),
        Value::Float(_, ty) => bn_types::float_type_name(*ty),
        Value::Boolean(_) => bn_catalog::text("protocol", "debug.boolean_type"),
        Value::String(text) => {
            let quoted = bn_catalog::fill("protocol", "debug.quoted_text", &[("text", text)]);
            return typed(&quoted, bn_catalog::text("protocol", "debug.string_type"));
        }
        other => return crate::render::render(other),
    };
    typed(&crate::render::render(value), type_name)
}

fn typed(text: &str, type_name: &str) -> String {
    bn_catalog::fill(
        "protocol",
        "debug.typed_value",
        &[("text", &text), ("type", &type_name)],
    )
}

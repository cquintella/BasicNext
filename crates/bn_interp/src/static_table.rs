// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! The values of the `STATIC` fields of a program. Each field that ever held
//! a value owns one slot; the names only resolve to that slot, one map per
//! class looked up by the borrowed names, so an access builds no key and no
//! value is stored by name.

use std::collections::HashMap;

use bn_value::Value;

#[derive(Clone, Debug, Default)]
pub(crate) struct StaticTable {
    /// Class name, then field name, to the field's index in `values`.
    slots: HashMap<String, HashMap<String, usize>>,
    /// One entry per field that ever held a value; `None` once taken out.
    values: Vec<Option<Value>>,
}

impl StaticTable {
    fn slot(&self, class: &str, field: &str) -> Option<usize> {
        self.slots.get(class)?.get(field).copied()
    }

    pub(crate) fn get(&self, class: &str, field: &str) -> Option<&Value> {
        self.values.get(self.slot(class, field)?)?.as_ref()
    }

    /// Stores `value`; returns the value it replaces. Allocates the names only
    /// for a field that never had a value.
    pub(crate) fn insert(&mut self, class: &str, field: &str, value: Value) -> Option<Value> {
        if let Some(index) = self.slot(class, field) {
            return self.values.get_mut(index)?.replace(value);
        }
        let index = self.values.len();
        self.values.push(Some(value));
        self.slots
            .entry(class.to_owned())
            .or_default()
            .insert(field.to_owned(), index);
        None
    }

    /// Takes the value out, leaving the field without one.
    pub(crate) fn remove(&mut self, class: &str, field: &str) -> Option<Value> {
        let index = self.slot(class, field)?;
        self.values.get_mut(index)?.take()
    }

    pub(crate) fn entries(&self) -> impl Iterator<Item = (&str, &str, &Value)> {
        self.slots.iter().flat_map(move |(class, fields)| {
            fields.iter().filter_map(move |(field, index)| {
                self.values
                    .get(*index)?
                    .as_ref()
                    .map(|value| (class.as_str(), field.as_str(), value))
            })
        })
    }

    /// Every field that holds a value, as `Class.field`, in name order.
    pub(crate) fn named_values(&self) -> Vec<(String, &Value)> {
        let mut named: Vec<(String, &Value)> = self
            .slots
            .iter()
            .flat_map(|(class, fields)| {
                fields.iter().filter_map(move |(field, index)| {
                    let value = self.values.get(*index)?.as_ref()?;
                    Some((format!("{class}.{field}"), value))
                })
            })
            .collect();
        named.sort_by(|left, right| left.0.cmp(&right.0));
        named
    }
}

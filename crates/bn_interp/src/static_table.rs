// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! The values of the `STATIC` fields of a program, by class and field. A
//! read or a write of a field that has a value builds no key: the table has
//! one map per class, looked up by the borrowed names.

use std::collections::HashMap;

use bn_value::Value;

#[derive(Clone, Debug, Default)]
pub(crate) struct StaticTable(HashMap<String, HashMap<String, Value>>);

impl StaticTable {
    pub(crate) fn get(&self, class: &str, field: &str) -> Option<&Value> {
        self.0.get(class)?.get(field)
    }

    /// Stores `value`; returns the value it replaces. Allocates the names only
    /// for a field that never had a value.
    pub(crate) fn insert(&mut self, class: &str, field: &str, value: Value) -> Option<Value> {
        if let Some(slot) = self
            .0
            .get_mut(class)
            .and_then(|fields| fields.get_mut(field))
        {
            return Some(std::mem::replace(slot, value));
        }
        self.0
            .entry(class.to_owned())
            .or_default()
            .insert(field.to_owned(), value)
    }

    /// Takes the value out, leaving the field without one.
    pub(crate) fn remove(&mut self, class: &str, field: &str) -> Option<Value> {
        self.0.get_mut(class)?.remove(field)
    }

    pub(crate) fn values(&self) -> impl Iterator<Item = &Value> {
        self.0.values().flat_map(HashMap::values)
    }
}

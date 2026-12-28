// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Whether a session value reaches an object of one class: the object
//! itself, or one held in a record field, a vector element, an object field
//! or a pointer's allocation. The walk is iterative and visits each object
//! and allocation once, so a cycle of objects ends it.

use std::collections::HashSet;

use bn_runtime::Handle;
use bn_value::Value;

use crate::session::SessionState;

/// One search for objects of `class` over the values of a session.
pub(crate) struct ClassReach<'a> {
    state: &'a SessionState,
    class: &'a str,
    /// Objects already searched for the current value.
    seen_objects: HashSet<Handle>,
    /// Allocations (of `POINTER`s) already searched for the current value;
    /// a separate heap, so its handles are a separate set.
    seen_allocations: HashSet<Handle>,
}

impl<'a> ClassReach<'a> {
    pub(crate) fn new(state: &'a SessionState, class: &'a str) -> Self {
        Self {
            state,
            class,
            seen_objects: HashSet::new(),
            seen_allocations: HashSet::new(),
        }
    }

    /// Whether `value` reaches an object of the class.
    pub(crate) fn reaches(&mut self, value: &Value) -> bool {
        self.seen_objects.clear();
        self.seen_allocations.clear();
        let mut pending: Vec<&Value> = vec![value];
        while let Some(value) = pending.pop() {
            match value {
                Value::Object { handle, class } => {
                    if class.as_ref() == self.class {
                        return true;
                    }
                    if self.seen_objects.insert(*handle)
                        && let Ok(instance) =
                            self.state
                                .objects
                                .get(*handle, 0, bn_source::Span::unknown())
                    {
                        pending.extend(instance.fields.iter());
                    }
                }
                Value::Vector(elements) => pending.extend(elements.iter()),
                Value::Record { record } => {
                    pending.extend((0..record.len()).filter_map(|slot| record.get(slot)));
                }
                Value::Pointer { handle, .. } if self.seen_allocations.insert(*handle) => {
                    let length = self
                        .state
                        .memory
                        .len(*handle, bn_source::Span::unknown())
                        .unwrap_or(0);
                    pending.extend((0..length).filter_map(|index| {
                        self.state
                            .memory
                            .get(*handle, index, bn_source::Span::unknown())
                            .ok()
                    }));
                }
                _ => {}
            }
        }
        false
    }
}

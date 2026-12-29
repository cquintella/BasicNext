// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! The lowered names of every method of a module graph (`Class.Method`,
//! `Class.$fields`, ...), and the owners those names have: an owner is
//! found by a lookup, not by a scan of every method on each member access.

use std::collections::HashSet;

/// How the lowered name of every `DESTRUCTOR` ends.
const DESTRUCTOR_SUFFIX: &str = ".DESTRUCTOR";

/// The method names of a module graph and their owners.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) struct MethodIndex {
    names: HashSet<String>,
    /// Every text that a name continues with a `.` (`A` and `A.B` for
    /// `A.B.Run`).
    owners: HashSet<String>,
    /// Whether a class of the graph declares or inherits a `DESTRUCTOR`.
    destructors: bool,
}

impl MethodIndex {
    pub(crate) fn new(names: HashSet<String>) -> Self {
        let mut index = Self::default();
        index.extend(names);
        index
    }

    pub(crate) fn extend(&mut self, names: HashSet<String>) {
        // Sets either way: the order only keeps the walk deterministic.
        let mut names: Vec<String> = names.into_iter().collect();
        names.sort_unstable();
        for name in names {
            self.destructors |= name.ends_with(DESTRUCTOR_SUFFIX);
            for (position, _) in name.match_indices('.') {
                self.owners.insert(name[..position].to_string());
            }
            self.names.insert(name);
        }
    }

    /// Whether `name` is a lowered method name.
    pub(crate) fn contains(&self, name: &str) -> bool {
        self.names.contains(name)
    }

    /// Whether a release may run code of the program.
    pub(crate) const fn has_destructors(&self) -> bool {
        self.destructors
    }

    /// Whether some method name is `owner` followed by a `.`.
    pub(crate) fn owns(&self, owner: &str) -> bool {
        self.owners.contains(owner)
    }

    /// Whether `owner.field` is a declared instance data field.
    pub(crate) fn is_field(&self, owner: &str, field: &str) -> bool {
        self.names.contains(&format!("{owner}.{field}.$field"))
    }

    /// Whether `owner.field` is a declared `STATIC` data field.
    pub(crate) fn is_static_field(&self, owner: &str, field: &str) -> bool {
        self.names
            .contains(&format!("{owner}.{field}.$static_field"))
    }
}

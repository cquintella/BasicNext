// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! The elements of a vector value, with the type an empty vector still has.

use crate::Value;

/// The elements of a vector value.
#[derive(Clone, Default)]
pub struct Elements {
    items: Vec<Value>,
    /// The `member_code` of the type of the vector, where its producer knows
    /// it: a vector without elements has nothing else to tell its type by.
    member: Option<u32>,
}

impl Elements {
    /// The elements of a vector of type `ty`.
    #[must_use]
    pub fn of(ty: &bn_types::Type, items: Vec<Value>) -> Self {
        Self {
            items,
            member: bn_types::alternatives::member_code(ty),
        }
    }

    /// The `member_code` of the type of the vector, when it is known.
    #[must_use]
    pub const fn member(&self) -> Option<u32> {
        self.member
    }
}

impl From<Vec<Value>> for Elements {
    fn from(items: Vec<Value>) -> Self {
        Self {
            items,
            member: None,
        }
    }
}

impl std::ops::Deref for Elements {
    type Target = Vec<Value>;

    fn deref(&self) -> &Self::Target {
        &self.items
    }
}

impl std::ops::DerefMut for Elements {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.items
    }
}

impl std::fmt::Debug for Elements {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.items.fmt(formatter)
    }
}

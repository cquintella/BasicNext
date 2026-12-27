// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! The operand types `=` and `<>` take.

use bn_types::Type;

use super::{is_numeric_pair, upcast::types_compatible};

/// Whether `=` takes operands of these types.
pub(super) fn is_comparable(left: &Type, right: &Type) -> bool {
    types_compatible(left, right)
        || types_compatible(right, left)
        || is_numeric_pair(left, right)
        || is_wider_alternative(left, right)
        || is_wider_alternative(right, left)
}

pub(super) fn is_alternative(ty: &Type) -> bool {
    matches!(ty, Type::Alternative(_))
}

/// Whether the alternative `wide` holds every member of the alternative `narrow`.
fn is_wider_alternative(wide: &Type, narrow: &Type) -> bool {
    let (Type::Alternative(_), Type::Alternative(members)) = (wide, narrow) else {
        return false;
    };
    members.iter().all(|member| types_compatible(member, wide))
}

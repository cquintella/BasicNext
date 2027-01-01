// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! A dimension of a vector type, and which dimension a declared one takes
//! (0.7.md, "Vectors").

/// A dimension of a [`crate::Type::Vector`].
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum Dimension {
    /// A length in the type, `T[3]`.
    Fixed(u64),
    /// A length that a local evaluates in its declaration, `T[n]`.
    Computed,
    /// Any length, `T[]`: a parameter, or the vector that an `IS` tests.
    Open,
}

impl Dimension {
    /// As the type is written: `[3]`, or `[]` for a length left to run time.
    /// A method, not `Display`, so that no other text takes it for a number.
    #[must_use]
    pub fn spelled(self) -> String {
        self.fixed()
            .map_or_else(|| "[]".to_owned(), |length| format!("[{length}]"))
    }

    /// The length when the type states it.
    #[must_use]
    pub const fn fixed(self) -> Option<u64> {
        match self {
            Self::Fixed(length) => Some(length),
            Self::Computed | Self::Open => None,
        }
    }

    /// Whether the length is known only when the program runs.
    #[must_use]
    pub const fn is_runtime(self) -> bool {
        self.fixed().is_none()
    }

    /// Whether a vector with the dimension `actual` may go where `self` is
    /// declared: a length in the type takes only that length, and one left to
    /// run time takes any, which a computed one then checks.
    #[must_use]
    pub const fn accepts(self, actual: Self) -> bool {
        match (self, actual) {
            (Self::Fixed(expected), Self::Fixed(actual)) => expected == actual,
            (Self::Fixed(_), Self::Computed | Self::Open) => false,
            (Self::Computed | Self::Open, _) => true,
        }
    }
}

/// Whether a vector of the dimensions `actual` may go where `expected` is
/// declared, one by one.
#[must_use]
pub fn dimensions_accept(expected: &[Dimension], actual: &[Dimension]) -> bool {
    expected.len() == actual.len()
        && expected
            .iter()
            .zip(actual)
            .all(|(expected, actual)| expected.accepts(*actual))
}

/// Whether a dimension is known only when the program runs.
#[must_use]
pub fn has_runtime_dimension(dimensions: &[Dimension]) -> bool {
    dimensions.iter().any(|dimension| dimension.is_runtime())
}

/// The number of elements, when every dimension is in the type and the product
/// fits.
#[must_use]
pub fn dimension_product(dimensions: &[Dimension]) -> Option<u64> {
    dimensions.iter().try_fold(1u64, |product, dimension| {
        product.checked_mul(dimension.fixed()?)
    })
}

#[cfg(test)]
#[path = "dimension_tests.rs"]
mod tests;

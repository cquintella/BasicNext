// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! The words `IS` tests besides the names of types (0.7.md, "`IS`
//! narrowing"): the one list the frontend, the interpreter and the debugger
//! read. Each matches over [`TestWord`], so a new word that one of them does
//! not answer is an error of the build.

/// A word `IS` tests that is not a scalar type ([`crate::scalar_test_type`])
/// nor a declared one.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TestWord {
    Null,
    NotAvailable,
    EndOfFile,
    NotANumber,
    Infinity,
    NegativeInfinity,
    Error,
    Date,
    Time,
    TimeZone,
}

impl TestWord {
    pub const ALL: [Self; 10] = [
        Self::Null,
        Self::NotAvailable,
        Self::EndOfFile,
        Self::NotANumber,
        Self::Infinity,
        Self::NegativeInfinity,
        Self::Error,
        Self::Date,
        Self::Time,
        Self::TimeZone,
    ];

    /// The word as a program writes it, and as the IR carries it.
    #[must_use]
    pub const fn spelling(self) -> &'static str {
        match self {
            Self::Null => "NULL",
            Self::NotAvailable => "NA",
            Self::EndOfFile => "EOF",
            Self::NotANumber => "NAN",
            Self::Infinity => "INF",
            Self::NegativeInfinity => "-INF",
            Self::Error => "Error",
            Self::Date => "DATE",
            Self::Time => "TIME",
            Self::TimeZone => "TIMEZONE",
        }
    }

    #[must_use]
    pub fn of(test: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|word| word.spelling() == test)
    }
}

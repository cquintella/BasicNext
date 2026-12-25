// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! A read-only expression a debugger asks about a paused program
//! (`language/0.7/ide-tooling.md`, "Expressions in the debugger"). It names no
//! call, so nothing of the program runs when it is evaluated.

use bn_types::Type;

use crate::{BinaryOp, Constant, UnaryOp};

/// One node of the expression.
#[derive(Clone, Debug)]
pub enum Watch {
    /// A literal; a number keeps its literal type, which takes that of the
    /// operand beside it.
    Constant { value: Constant, ty: Type },
    /// A binding of the paused function.
    Name(String),
    /// A field of an object, a `STRUCT` or an `Error`, or `Class.field`.
    Member { object: Box<Self>, name: String },
    /// An element of a vector, a region or a `STRING`.
    Index { object: Box<Self>, index: Box<Self> },
    Unary {
        operator: UnaryOp,
        operand: Box<Self>,
    },
    Binary {
        operator: BinaryOp,
        left: Box<Self>,
        right: Box<Self>,
    },
    /// `value IS test`.
    Is { value: Box<Self>, test: String },
}

/// The type of `left operator right`, or `None` when the operator does not
/// take these types. The frontend owns the rule.
pub type OperationType = fn(BinaryOp, &Type, &Type) -> Option<Type>;

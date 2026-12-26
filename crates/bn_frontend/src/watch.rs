// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Reads the expression a debugger evaluates in a paused program: the parser
//! of the language, then a closed subset with no call
//! (`language/0.7/ide-tooling.md`, "Expressions in the debugger").

pub use bn_ir::watch::Watch;
use bn_ir::{BinaryOp, Constant, UnaryOp};
use bn_limits::debug::{EXPRESSION_BYTES, EXPRESSION_DEPTH};
use bn_types::test_word::TestWord;

use crate::ast::{Expression, ExpressionKind, Literal};
use crate::diagnostic::Diagnostic;
use crate::lowering::module_constant;
use crate::module_graph::ModuleId;
use crate::semantic::{SemanticModel, constant_integer, literal_type, operator_type};
use crate::types::Type;

/// The `CONST` a name of the paused module stands for.
pub type Constants<'a> = &'a dyn Fn(&str) -> Option<Watch>;

/// Why an expression is not evaluated.
fn text(key: &str) -> String {
    bn_catalog::text("protocol", key).to_owned()
}

/// The message a user reads for `error`.
fn headline(error: &Diagnostic) -> String {
    error.headline(bn_diag::Catalog::embedded_global())
}

/// Reads `source` as an expression a debugger may evaluate; `constants` gives
/// the value of each name that is a `CONST`, which no frame holds.
///
/// # Errors
///
/// Returns the message for the client when `source` is not an expression, is
/// past a limit, or holds something outside the subset.
pub fn read(source: &str, constants: Constants<'_>) -> Result<Watch, String> {
    if source.len() > EXPRESSION_BYTES {
        return Err(bn_catalog::fill(
            "protocol",
            "debug.expression_too_long",
            &[("limit", &EXPRESSION_BYTES)],
        ));
    }
    let file = crate::source::SourceFile::new(String::new(), source);
    let tokens = crate::lexer::lex(&file).map_err(|error| headline(&error))?;
    let expression = crate::parser::parse_expression(&tokens).map_err(|error| headline(&error))?;
    lower(&expression, constants, EXPRESSION_DEPTH)
}

/// The type of `left operator right`, the rule of the language for operands
/// of these types.
#[must_use]
pub fn operation_type(operator: BinaryOp, left: &Type, right: &Type) -> Option<Type> {
    operator_type(operator.as_str(), left, right)
}

/// The `CONST` `name` of `module`, whose model is `model`.
#[must_use]
pub fn module_constant_named(model: &SemanticModel, module: ModuleId, name: &str) -> Option<Watch> {
    let value = model.module_constants.get(&(module, name.to_owned()))?;
    let symbol = model
        .symbols
        .iter()
        .find(|symbol| symbol.constant && symbol.name == name)?;
    Some(Watch::Constant {
        value: module_constant(value),
        ty: symbol.ty.clone(),
    })
}

fn lower(expression: &Expression, constants: Constants<'_>, depth: usize) -> Result<Watch, String> {
    let Some(depth) = depth.checked_sub(1) else {
        return Err(bn_catalog::fill(
            "protocol",
            "debug.expression_too_deep",
            &[("limit", &EXPRESSION_DEPTH)],
        ));
    };
    // An operation on integer constants is one constant (0.7.md, "Integer
    // constants without a destination").
    if let Some(value) = constant_integer(expression) {
        let value = value.to_string();
        return Ok(Watch::Constant {
            value: Constant::Integer(value.clone()),
            ty: Type::IntegerLiteral(value),
        });
    }
    let boxed = |inner: &Expression| lower(inner, constants, depth).map(Box::new);
    match &expression.kind {
        ExpressionKind::Literal(literal) => constant(literal),
        ExpressionKind::Name { name } => {
            Ok(constants(name).unwrap_or_else(|| Watch::Name(name.clone())))
        }
        ExpressionKind::Member { object, name } => Ok(Watch::Member {
            object: boxed(object)?,
            name: name.clone(),
        }),
        ExpressionKind::Index { object, index } => Ok(Watch::Index {
            object: boxed(object)?,
            index: boxed(index)?,
        }),
        ExpressionKind::Unary { operator, operand } => Ok(Watch::Unary {
            operator: UnaryOp::from_name(operator).ok_or_else(|| text("debug.not_read_only"))?,
            operand: boxed(operand)?,
        }),
        ExpressionKind::Binary {
            operator,
            left,
            right,
        } => match BinaryOp::from_name(operator) {
            Some(BinaryOp::Is) => Ok(Watch::Is {
                value: boxed(left)?,
                test: tested(right)?,
            }),
            Some(operator) => Ok(Watch::Binary {
                operator,
                left: boxed(left)?,
                right: boxed(right)?,
            }),
            None => Err(text("debug.not_read_only")),
        },
        _ => Err(text("debug.not_read_only")),
    }
}

fn constant(literal: &Literal) -> Result<Watch, String> {
    let value = match literal {
        Literal::Integer(value) => Constant::Integer(value.clone()),
        Literal::Float(value) | Literal::Special(value) => Constant::Float(value.clone()),
        Literal::String(value) => Constant::String(value.clone()),
        Literal::Boolean(value) => Constant::Boolean(*value),
        Literal::Null => Constant::Null,
        Literal::NotAvailable => Constant::NotAvailable,
        Literal::EndOfFile => Constant::EndOfFile,
        Literal::TypeName(_) => return Err(text("debug.not_read_only")),
    };
    Ok(Watch::Constant {
        value,
        ty: literal_type(literal),
    })
}

/// The name of an `IS` test. A type of another module is known there by the
/// alias of an `IMPORT`, which a debugger does not resolve.
fn tested(test: &Expression) -> Result<String, String> {
    match &test.kind {
        ExpressionKind::TypeTest { name: Some(_), .. } => Err(text("debug.not_read_only")),
        ExpressionKind::TypeTest { type_ref, .. } => match type_ref.alternatives.as_slice() {
            [atom] if atom.parts.is_empty() && atom.dimensions.is_empty() => Ok(atom.name.clone()),
            _ => Err(text("debug.unknown_type_test")),
        },
        ExpressionKind::Name { name } | ExpressionKind::Literal(Literal::TypeName(name)) => {
            Ok(name.clone())
        }
        ExpressionKind::Literal(Literal::Null) => Ok(TestWord::Null.spelling().to_owned()),
        ExpressionKind::Literal(Literal::NotAvailable) => {
            Ok(TestWord::NotAvailable.spelling().to_owned())
        }
        ExpressionKind::Literal(Literal::EndOfFile) => {
            Ok(TestWord::EndOfFile.spelling().to_owned())
        }
        ExpressionKind::Literal(Literal::Special(value)) => Ok(value.clone()),
        ExpressionKind::Unary { operator, operand } if operator == "Minus" => match &operand.kind {
            ExpressionKind::Literal(Literal::Special(value)) => Ok(format!("-{value}")),
            _ => Err(text("debug.unknown_type_test")),
        },
        _ => Err(text("debug.unknown_type_test")),
    }
}

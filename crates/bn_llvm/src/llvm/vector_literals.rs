// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

// Vector literals: the elements written to storage of the frame. A literal of
// constants is one constant of the program, copied there: an instruction for
// each element makes clang take a time that grows faster than their number.
#![allow(clippy::wildcard_imports)]
use super::*;
use crate::ir::{InstSink as _, LlvmInst as I, LlvmOperand as O, LlvmType as T};
use crate::names::{literal_global, value_reg as v};
use crate::vectors::*;

/// The vector literals of a function whose elements are all constants.
#[derive(Default)]
pub(crate) struct ConstantLiterals {
    /// The type and the elements of each, in the order of the function.
    literals: Vec<(ValueId, T, O)>,
    vectors: HashSet<ValueId>,
    /// The constants that only these literals use, which are not emitted.
    elements: HashSet<ValueId>,
}

impl ConstantLiterals {
    /// Finds them in `function`, whose values are used `uses` times and, for
    /// those of `redefined`, defined in more than one block.
    pub(crate) fn of(
        function: &Function,
        uses: &HashMap<ValueId, usize>,
        redefined: &HashSet<ValueId>,
    ) -> Self {
        let instructions = || function.blocks.iter().flat_map(|block| &block.instructions);
        let once = |value: &ValueId| uses.get(value) == Some(&1) && !redefined.contains(value);
        // Each constant, with the one it is the negation of.
        let mut constants = HashMap::<ValueId, (ConstantValue, Option<ValueId>)>::new();
        for instruction in instructions() {
            let (destination, value, operand) = match instruction {
                Instruction::Constant {
                    destination,
                    value,
                    ty,
                    ..
                } => (destination, scalar(value, ty), None),
                Instruction::Unary {
                    destination,
                    operator,
                    operand,
                    ty,
                    ..
                } => {
                    let known = constants.get(operand).map(|(value, _)| value);
                    let folded = fold_unary(operator.as_str(), known, ty);
                    (destination, folded, Some(*operand))
                }
                _ => continue,
            };
            if let Some(value) = value
                && once(destination)
            {
                constants.insert(*destination, (value, operand));
            }
        }
        let mut found = Self::default();
        for instruction in instructions() {
            let Instruction::Vector {
                destination,
                values,
                ty:
                    Type::Vector {
                        element,
                        dimensions,
                    },
                ..
            } = instruction
            else {
                continue;
            };
            let Some(elem) = llvm_type(element) else {
                continue;
            };
            if dimensions.len() != 1 || values.is_empty() {
                continue;
            }
            let operands: Option<Vec<(T, O)>> = values
                .iter()
                .map(|value| {
                    let (constant, _) = constants.get(value)?;
                    Some((elem.clone(), element_constant(constant, element, &elem)?))
                })
                .collect();
            if let Some(operands) = operands {
                for value in values {
                    let operand = constants.get(value).and_then(|(_, operand)| *operand);
                    found.elements.extend(operand);
                    found.elements.insert(*value);
                }
                found.vectors.insert(*destination);
                let ty = T::Array(operands.len(), Box::new(elem));
                found.literals.push((*destination, ty, O::array(operands)));
            }
        }
        found
    }

    /// Whether `value` is a constant that the literals hold.
    pub(crate) fn holds(&self, value: ValueId) -> bool {
        self.elements.contains(&value)
    }

    /// Defines the constant of each literal of the function `name`.
    pub(crate) fn define(&self, text: &mut crate::ir::LlvmModule, name: &str) {
        for (literal, ty, elements) in &self.literals {
            text.global(crate::ir::LlvmGlobal::private_constant(
                literal_global(name, literal.0),
                ty.clone(),
                elements.clone(),
            ));
        }
    }
}

/// The value of a numeric or `BOOLEAN` constant.
fn scalar(constant: &Constant, ty: &Type) -> Option<ConstantValue> {
    match constant {
        Constant::Integer(value) => {
            parse_integer(value).map(|value| ConstantValue::Integer(value, integer_kind(ty)))
        }
        Constant::Float(value) => {
            parse_float_constant(value).map(|value| typed_constant(ConstantValue::Float(value), ty))
        }
        Constant::Boolean(value) => Some(ConstantValue::Boolean(*value)),
        _ => None,
    }
}

/// `constant` as an element of the type `ty`, `None` when it takes an instruction
/// to become one.
fn element_constant(constant: &ConstantValue, ty: &Type, llvm_ty: &T) -> Option<O> {
    match (constant, ty) {
        (ConstantValue::Integer(value, _), Type::Integer(_)) => {
            Some(integer_constant(*value, llvm_ty))
        }
        (ConstantValue::Float(value), Type::Float(_)) => Some(float_constant(*value, ty)),
        (ConstantValue::Boolean(value), Type::Boolean) => Some(O::bool(*value)),
        _ => None,
    }
}

pub(crate) fn emit_vector(
    text: &mut crate::ir::LlvmModule,
    module: &Module,
    function: &Function,
    destination: ValueId,
    elements: &[ValueId],
    ty: &Type,
    analysis: &LoweringAnalysis<'_>,
) {
    let Type::Vector {
        element,
        dimensions,
    } = ty
    else {
        unreachable!("validated vector type");
    };
    let stored_type = if dimensions.len() == 1 {
        element.as_ref().clone()
    } else {
        Type::Vector {
            element: element.clone(),
            dimensions: dimensions[1..].to_vec(),
        }
    };
    let elem = llvm_type(&stored_type).expect("validated vector element");
    let len = literal_length(dimensions);
    let array = T::Array(len as usize, Box::new(elem.clone()));
    let dest = destination.0;
    let data = O::reg(format!("vecdata{dest}"));
    let at = |index: u64| vec![(T::I32, O::int(0)), (T::I32, O::uint(index))];
    if analysis.constant_literals.vectors.contains(&destination) {
        let bytes = emit_size(text, &array);
        let constant = O::global(literal_global(&function.name, destination.0));
        memcpy(text, data.clone(), constant, bytes);
    } else {
        for (index, element_id) in elements.iter().enumerate() {
            let slot = format!("vecslot{dest}_{index}");
            let gep = I::gep(array.clone(), data.clone(), at(index as u64));
            text.assign(&slot, gep);
            let source_ty = analysis
                .values
                .get(element_id)
                .expect("validated vector element value");
            if let Some(owner) = struct_owner(module, &stored_type) {
                struct_elements::emit_literal_element(text, &owner, O::reg(slot), v(*element_id));
                continue;
            }
            let operand = coerce_to_type(text, module, *element_id, source_ty, &stored_type);
            text.emit(I::store(elem.clone(), operand, O::reg(slot)));
        }
    }
    text.assign(format!("vecptr{dest}"), I::gep(array, data, at(0)));
    let pointer = O::reg(format!("vecptr{dest}"));
    emit_fat(
        text,
        format!("vecfat{dest}"),
        format!("v{dest}"),
        pointer,
        O::uint(u64::from(len)),
    );
}

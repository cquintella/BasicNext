// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

// Equality of alternative types: two values are equal when they hold the same
// member with equal values (0.7.md, "`NULL`, `NA`, `EOF`"). Both sides are
// brought to the general layout, their tags compared, and then the values of
// the one member they hold.
#![allow(clippy::wildcard_imports)]
use super::*;
use crate::binary::{common_type, emit_value_compare};
use crate::ir::{
    CastOp, FCmpCond, ICmpCond, InstSink, LlvmInst, LlvmOperand,
    LlvmType::{Double, I1, I32, I64, Ptr},
};
use crate::layout::{AlternativeLayout, general_members, is_struct_type, pointer_payload_member};
use bn_types::{
    Type,
    alternatives::{compared_members, member_code, member_taking},
};
use general_alternative::{extract, layout, stored_member, tag, wrap};

/// The members of `ty` as an operand beside `other`: its alternatives, or the
/// one member of `other` a value of `ty` is.
fn operand_members<'a>(ty: &'a Type, other: &'a Type) -> &'a [Type] {
    match (ty, other) {
        (Type::Alternative(members), _) => members,
        (_, Type::Alternative(members)) => std::slice::from_ref(stored_member(ty, members)),
        _ => std::slice::from_ref(ty),
    }
}

/// `operand_members`, each vector as the member of the alternative in which both
/// operands are compared.
fn compared_as(ty: &Type, other: &Type) -> Vec<Type> {
    let common = compared_members(ty, other).unwrap_or_default();
    operand_members(ty, other)
        .iter()
        .map(|member| member_taking(member, common).unwrap_or(member).clone())
        .collect()
}

/// Whether `ty` is an object or null, or a region: values whose identity is
/// the pointer, compared as they are.
fn is_identity(module: &Module, ty: &Type) -> bool {
    let is_object = |member: &Type| {
        !matches!(member, Type::String | Type::EndOfFile) && !is_struct_type(module, member)
    };
    match ty {
        Type::Alternative(members) => match AlternativeLayout::of(members) {
            Some(AlternativeLayout::Sentinel) => members.iter().all(is_object),
            Some(AlternativeLayout::Region) => true,
            _ => false,
        },
        _ => is_object(ty) && (llvm_type(ty) == Some(Ptr) || matches!(ty, Type::Pointer { .. })),
    }
}

/// Whether `=` of `left` and `right`, one of them an alternative type, is a
/// comparison of the pointers they are.
pub(crate) fn compares_identity(module: &Module, left: &Type, right: &Type) -> bool {
    is_identity(module, left) && is_identity(module, right) && llvm_type(left) == llvm_type(right)
}

/// Whether `emit_alternatives_equal` takes these operands.
pub(crate) fn has_member_equality(left: &Type, right: &Type) -> bool {
    [(left, right), (right, left)]
        .into_iter()
        .all(|(ty, other)| {
            let represented = match ty {
                Type::Alternative(members) => match AlternativeLayout::of(members) {
                    Some(
                        AlternativeLayout::General
                        | AlternativeLayout::Status
                        | AlternativeLayout::Sentinel,
                    ) => true,
                    // Dedicated aggregates compare their presence against NULL.
                    Some(
                        AlternativeLayout::StatusEndpoint
                        | AlternativeLayout::StatusPointer
                        | AlternativeLayout::Region,
                    ) => matches!(other, Type::Null),
                    _ => false,
                },
                _ => general_members(operand_members(ty, other)),
            };
            represented
                && operand_members(ty, other)
                    .iter()
                    .all(|member| member_code(member).is_some())
        })
}

/// `%{dest} = left = right`, one of the operands of an alternative type. The
/// value of a member is read only when both sides hold that member.
pub(crate) fn emit_alternatives_equal(
    text: &mut crate::ir::LlvmModule,
    module: &Module,
    dest: &str,
    (left, left_ty): (LlvmOperand, &Type),
    (right, right_ty): (LlvmOperand, &Type),
    state: &mut EmissionState,
) {
    let id = text.fresh_tag();
    let reg = |suffix: &str| format!("alteq{id}_{suffix}");
    let label = |suffix: &str| format!("alteq{id}.{suffix}");
    let left_members = compared_as(left_ty, right_ty);
    let right_members = compared_as(right_ty, left_ty);
    let left = wrap(text, &reg("left"), left, left_ty, &left_members);
    let right = wrap(text, &reg("right"), right, right_ty, &right_members);
    for (side, operand) in [("lefttag", &left), ("righttag", &right)] {
        text.assign(reg(side), LlvmInst::extract(layout(), operand.clone(), 0));
    }
    text.assign(
        reg("same"),
        LlvmInst::icmp(
            ICmpCond::Eq,
            I32,
            LlvmOperand::reg(reg("lefttag")),
            LlvmOperand::reg(reg("righttag")),
        ),
    );
    // `NULL`, `NA` and `EOF` are their tag, so only the others are compared.
    let is_unit =
        |member: &Type| matches!(member, Type::Null | Type::NotAvailable | Type::EndOfFile);
    let compared: Vec<Type> = (left_members.iter())
        .filter(|member| !is_unit(member))
        .filter_map(|member| {
            let other = right_members
                .iter()
                .find(|other| member_code(other) == member_code(member))?;
            Some(common_type(member, other))
        })
        .collect();
    let done = label("done");
    let start = label("start");
    text.emit(LlvmInst::Br {
        dest: start.clone(),
    });
    state.control_flow.label(text, start.clone());
    text.emit(LlvmInst::CondBr {
        cond: LlvmOperand::reg(reg("same")),
        true_dest: label("test0"),
        false_dest: done.clone(),
    });
    let mut incoming = vec![(LlvmOperand::bool(false), start)];
    for (index, member) in compared.iter().enumerate() {
        let holds = reg(&format!("holds{index}"));
        let equal = reg(&format!("equal{index}"));
        state
            .control_flow
            .label(text, label(&format!("test{index}")));
        text.assign(
            holds.clone(),
            LlvmInst::icmp(
                ICmpCond::Eq,
                I32,
                LlvmOperand::reg(reg("lefttag")),
                tag(member),
            ),
        );
        text.emit(LlvmInst::CondBr {
            cond: LlvmOperand::reg(holds),
            true_dest: label(&format!("value{index}")),
            false_dest: label(&format!("test{}", index + 1)),
        });
        state
            .control_flow
            .label(text, label(&format!("value{index}")));
        emit_member_equal(text, module, &equal, member, (&left, &right), state);
        incoming.push((
            LlvmOperand::reg(equal),
            state.control_flow.current_label().to_owned(),
        ));
        text.emit(LlvmInst::Br { dest: done.clone() });
    }
    let last = label(&format!("test{}", compared.len()));
    state.control_flow.label(text, last.clone());
    text.emit(LlvmInst::Br { dest: done.clone() });
    incoming.push((LlvmOperand::bool(true), last));
    state.control_flow.label(text, done);
    text.assign(dest, LlvmInst::Phi { ty: I1, incoming });
}

/// `%{dest}`: whether the two general values, both holding `member`, are equal.
fn emit_member_equal(
    text: &mut crate::ir::LlvmModule,
    module: &Module,
    dest: &str,
    member: &Type,
    (left, right): (&LlvmOperand, &LlvmOperand),
    state: &mut EmissionState,
) {
    let has_value = matches!(member, Type::String)
        || is_error_type(member)
        || crate::layout::vector_member(member)
        || is_struct_type(module, member);
    let mut sides = Vec::with_capacity(2);
    for (side, operand) in [("left", left), ("right", right)] {
        let name = format!("{dest}_{side}");
        if has_value {
            extract(text, &name, operand, member);
        } else {
            let field = if pointer_payload_member(member) || crate::layout::region_member(member) {
                1
            } else {
                2
            };
            text.assign(
                name.clone(),
                LlvmInst::extract(layout(), operand.clone(), field),
            );
        }
        sides.push(name);
    }
    let side = |index: usize| LlvmOperand::reg(sides[index].clone());
    if has_value {
        emit_value_compare(text, module, dest, member, side(0), side(1), state);
    } else if matches!(member, Type::Float(_)) {
        for name in &sides {
            text.assign(
                format!("{name}_double"),
                LlvmInst::cast(CastOp::BitCast, I64, LlvmOperand::reg(name.clone()), Double),
            );
        }
        let double = |index: usize| LlvmOperand::reg(format!("{}_double", sides[index]));
        text.assign(
            dest,
            LlvmInst::fcmp(FCmpCond::Oeq, Double, double(0), double(1)),
        );
    } else {
        // An object is its address; an integer, `BOOLEAN`, `DATE` or `TIME`
        // its bits.
        let ty = if pointer_payload_member(member) || crate::layout::region_member(member) {
            Ptr
        } else {
            I64
        };
        text.assign(dest, LlvmInst::icmp(ICmpCond::Eq, ty, side(0), side(1)));
    }
}

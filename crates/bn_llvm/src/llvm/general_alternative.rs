// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

// The general alternative layout `{ i32 tag, ptr, i64 }` (value-memory-abi.md,
// "Alternative values"): the tag is `bn_types::alternatives::member_code` of
// the member held, so member order does not matter and widening one general
// alternative into another keeps the value unchanged. A `STRING` or the
// `Error` record is the pointer; an integer, `BOOLEAN`, `DATE`, `TIME`, or
// float (as the bits of a `double`) is the `i64`, with the `Error` code there
// too. `NULL`, `NA`, and `EOF` are the tag alone.
#![allow(clippy::wildcard_imports)]
use super::*;
use crate::ir::{
    BinaryOp, CastOp, ICmpCond, InstSink, LlvmInst, LlvmOperand,
    LlvmType::{self, Double, Float, I1, I32, I64, Ptr},
};
use crate::layout::pointer_payload_member;
pub(crate) use crate::layout::{general_layout as layout, region_member, vector_member};
use bn_types::alternatives::{member_code, member_taking};
use bn_types::literals::{NumericClass, numeric_alternative};

/// The members of `ty` when it has the general layout.
pub(crate) fn general_alternative(ty: &Type) -> Option<&[Type]> {
    match ty {
        Type::Alternative(members)
            if llvm_type(ty) == Some(crate::general_alternative::layout()) =>
        {
            Some(members)
        }
        _ => None,
    }
}

pub(crate) fn tag(member: &Type) -> LlvmOperand {
    LlvmOperand::int(i64::from(
        member_code(member).expect("general alternative member has a code"),
    ))
}

fn function_signature_operand(member: &Type) -> LlvmOperand {
    match member {
        Type::Function {
            parameters,
            return_type,
        } => LlvmOperand::int(bn_types::function_signature_id(parameters, return_type)),
        _ => LlvmOperand::int(0),
    }
}

/// The member a value of type `from` is stored as: itself, or the member a
/// numeric literal takes (0.7.md, "Numeric literals in alternative types").
pub(crate) fn stored_member<'a>(from: &'a Type, members: &'a [Type]) -> &'a Type {
    NumericClass::of_literal(from).map_or(from, |class| {
        numeric_alternative(members, class).expect("validated literal member")
    })
}

/// The payload of a general alternative holding `POINTER TO VOID`: the
/// length in the low 32 bits and the allocation's element code above it.
const REGION_PAYLOAD_CODE_SHIFT: i64 = 32;

fn pack_region_payload(
    text: &mut crate::ir::LlvmModule,
    name: &str,
    length: LlvmOperand,
    code: LlvmOperand,
) -> LlvmOperand {
    let length64 = format!("{name}_length64");
    text.assign(&length64, LlvmInst::cast(CastOp::ZExt, I32, length, I64));
    let code64 = format!("{name}_code64");
    text.assign(&code64, LlvmInst::cast(CastOp::ZExt, I32, code, I64));
    let code_high = format!("{name}_codehigh");
    text.assign(
        &code_high,
        LlvmInst::binary(
            BinaryOp::Shl,
            I64,
            LlvmOperand::reg(&code64),
            LlvmOperand::int(REGION_PAYLOAD_CODE_SHIFT),
        ),
    );
    let packed = format!("{name}_packed");
    text.assign(
        &packed,
        LlvmInst::binary(
            BinaryOp::Or,
            I64,
            LlvmOperand::reg(&length64),
            LlvmOperand::reg(&code_high),
        ),
    );
    LlvmOperand::reg(&packed)
}

fn opaque_length(
    text: &mut crate::ir::LlvmModule,
    name: &str,
    payload: &LlvmOperand,
) -> LlvmOperand {
    let truncated = format!("{name}_len");
    text.assign(
        &truncated,
        LlvmInst::cast(CastOp::Trunc, I64, payload.clone(), I32),
    );
    LlvmOperand::reg(&truncated)
}

fn opaque_code(text: &mut crate::ir::LlvmModule, name: &str, payload: &LlvmOperand) -> LlvmOperand {
    let shifted = format!("{name}_shift");
    text.assign(
        &shifted,
        LlvmInst::binary(
            BinaryOp::LShr,
            I64,
            payload.clone(),
            LlvmOperand::int(REGION_PAYLOAD_CODE_SHIFT),
        ),
    );
    let code = format!("{name}_code");
    text.assign(
        &code,
        LlvmInst::cast(CastOp::Trunc, I64, LlvmOperand::reg(&shifted), I32),
    );
    LlvmOperand::reg(&code)
}

/// The member of `to` that holds `from`: the same member, the numeric member
/// a literal takes, the pointer member with the same code, or the opaque
/// pointer a typed pointer widens to.
fn target_member(from: &Type, to: &[Type]) -> Type {
    let stored = member_taking(from, to).unwrap_or_else(|| stored_member(from, to));
    if to.contains(stored) || !matches!(from, Type::Pointer { .. }) {
        return stored.clone();
    }
    to.iter()
        .find(|member| member_code(member) == member_code(from))
        .or_else(|| {
            to.iter()
                .find(|member| crate::layout::opaque_pointer_member(member))
        })
        .unwrap_or(stored)
        .clone()
}

/// The code of the element a typed pointer region holds.
fn region_element_code(pointer: &Type) -> LlvmOperand {
    let code = match pointer {
        Type::Pointer { element, .. } => member_code(element),
        _ => None,
    };
    LlvmOperand::int(i64::from(code.unwrap_or(0)))
}

/// The general value `{ tag, pointer, payload }`, in `%{name}`.
fn assemble(
    text: &mut crate::ir::LlvmModule,
    name: &str,
    tag: LlvmOperand,
    pointer: LlvmOperand,
    payload: LlvmOperand,
) -> LlvmOperand {
    let with_tag = format!("{name}_general_tag");
    let with_pointer = format!("{name}_general_ptr");
    text.assign(
        &with_tag,
        LlvmInst::insert(layout(), LlvmOperand::undef(), I32, tag, 0),
    );
    text.assign(
        &with_pointer,
        LlvmInst::insert(layout(), LlvmOperand::reg(&with_tag), Ptr, pointer, 1),
    );
    text.assign(
        name,
        LlvmInst::insert(layout(), LlvmOperand::reg(&with_pointer), I64, payload, 2),
    );
    LlvmOperand::reg(name)
}

/// One general alternative widens into another unchanged when every member
/// code is kept. A vector that `to` holds as another member, one of computed
/// dimensions, takes the tag of that member. Each typed pointer member that `to` holds only as `POINTER TO
/// VOID` takes the opaque tag, and its element code joins the length.
fn widen_general_general(
    text: &mut crate::ir::LlvmModule,
    name: &str,
    operand: LlvmOperand,
    from: &[Type],
    to: &[Type],
) -> LlvmOperand {
    let reg = |suffix: &str| format!("{name}_{suffix}");
    let operand = retag_vectors(text, &reg("vectors"), operand, from, to);
    let Some(opaque) = to
        .iter()
        .find(|member| crate::layout::opaque_pointer_member(member))
    else {
        return operand;
    };
    text.assign(reg("tag"), LlvmInst::extract(layout(), operand.clone(), 0));
    text.assign(reg("ptr"), LlvmInst::extract(layout(), operand.clone(), 1));
    text.assign(reg("payload"), LlvmInst::extract(layout(), operand, 2));
    let held = LlvmOperand::reg(reg("tag"));
    let mut new_tag = held.clone();
    let mut new_payload = LlvmOperand::reg(reg("payload"));
    for (index, source) in from
        .iter()
        .filter(|member| matches!(member, Type::Pointer { .. }))
        .filter(|member| {
            !to.iter()
                .any(|kept| member_code(kept) == member_code(member))
        })
        .enumerate()
    {
        let step = |suffix: &str| reg(&format!("{suffix}{index}"));
        text.assign(
            step("source"),
            LlvmInst::icmp(ICmpCond::Eq, I32, held.clone(), tag(source)),
        );
        let is_source = LlvmOperand::reg(step("source"));
        let payload = LlvmOperand::reg(reg("payload"));
        let length = opaque_length(text, &step("region"), &payload);
        let packed =
            pack_region_payload(text, &step("region"), length, region_element_code(source));
        text.assign(
            step("newtag"),
            LlvmInst::select(is_source.clone(), I32, tag(opaque), new_tag),
        );
        text.assign(
            step("newpayload"),
            LlvmInst::select(is_source, I64, packed, new_payload),
        );
        new_tag = LlvmOperand::reg(step("newtag"));
        new_payload = LlvmOperand::reg(step("newpayload"));
    }
    assemble(
        text,
        name,
        new_tag,
        LlvmOperand::reg(reg("ptr")),
        new_payload,
    )
}

/// Each vector of `from` that `to` holds as another member takes its tag.
fn retag_vectors(
    text: &mut crate::ir::LlvmModule,
    name: &str,
    operand: LlvmOperand,
    from: &[Type],
    to: &[Type],
) -> LlvmOperand {
    let moved: Vec<(&Type, &Type)> = from
        .iter()
        .filter_map(|source| Some((source, member_taking(source, to)?)))
        .filter(|(source, target)| member_code(source) != member_code(target))
        .collect();
    if moved.is_empty() {
        return operand;
    }
    let reg = |suffix: &str| format!("{name}_{suffix}");
    text.assign(reg("tag"), LlvmInst::extract(layout(), operand.clone(), 0));
    let held = LlvmOperand::reg(reg("tag"));
    let mut new_tag = held.clone();
    for (index, (source, target)) in moved.into_iter().enumerate() {
        let is_source = reg(&format!("is{index}"));
        let next = reg(&format!("next{index}"));
        text.assign(
            &is_source,
            LlvmInst::icmp(ICmpCond::Eq, I32, held.clone(), tag(source)),
        );
        text.assign(
            &next,
            LlvmInst::select(LlvmOperand::reg(is_source), I32, tag(target), new_tag),
        );
        new_tag = LlvmOperand::reg(next);
    }
    text.assign(name, LlvmInst::insert(layout(), operand, I32, new_tag, 0));
    LlvmOperand::reg(name)
}

/// Converts `operand`, of type `from`, into the general alternative `to`.
/// Registers are named `{name}_…`; the result is the converted operand.
pub(crate) fn wrap(
    text: &mut crate::ir::LlvmModule,
    name: &str,
    operand: LlvmOperand,
    from: &Type,
    to: &[Type],
) -> LlvmOperand {
    if let Some(from_members) = general_alternative(from) {
        // Codes are stable, so one general alternative widens into another
        // unchanged unless a pointer member becomes opaque.
        if from_members.iter().all(|from_member| {
            to.iter()
                .any(|to_member| member_code(from_member) == member_code(to_member))
        }) {
            return operand;
        }
        return widen_general_general(text, name, operand, from_members, to);
    }
    if let Type::Alternative(members) = from {
        return widen_dedicated(text, name, operand, from, members, to);
    }
    let member = target_member(from, to);
    let member = &member;
    let reg = |suffix: &str| format!("{name}_{suffix}");
    let source = llvm_type(from);
    let (pointer, payload) = match member {
        Type::String => (operand, LlvmOperand::int(0)),
        Type::Function { .. } => (operand, function_signature_operand(member)),
        _ if pointer_payload_member(member) => (operand, LlvmOperand::int(0)),
        _ if crate::layout::opaque_pointer_member(member) => {
            let (pointer, length, code) = match from {
                Type::Pointer { element, .. } if matches!(element.as_ref(), Type::Named(name) if name == "VOID") =>
                {
                    let region = crate::layout::region_ty();
                    text.assign(
                        reg("ptr"),
                        LlvmInst::extract(region.clone(), operand.clone(), 0),
                    );
                    text.assign(
                        reg("len"),
                        LlvmInst::extract(region.clone(), operand.clone(), 1),
                    );
                    text.assign(reg("code"), LlvmInst::extract(region, operand, 2));
                    (
                        LlvmOperand::reg(reg("ptr")),
                        LlvmOperand::reg(reg("len")),
                        LlvmOperand::reg(reg("code")),
                    )
                }
                Type::Pointer { element, .. } => {
                    let vector = LlvmType::struct_of([Ptr, I32]);
                    text.assign(
                        reg("ptr"),
                        LlvmInst::extract(vector.clone(), operand.clone(), 0),
                    );
                    text.assign(reg("len"), LlvmInst::extract(vector, operand, 1));
                    let code = member_code(element).unwrap_or(0);
                    (
                        LlvmOperand::reg(reg("ptr")),
                        LlvmOperand::reg(reg("len")),
                        LlvmOperand::int(i64::from(code)),
                    )
                }
                _ => (operand, LlvmOperand::int(0), LlvmOperand::int(0)),
            };
            let packed = pack_region_payload(text, &reg("region"), length, code);
            (pointer, packed)
        }
        _ if vector_member(member) || region_member(member) => {
            let vec_layout = LlvmType::struct_of([Ptr, I32]);
            text.assign(
                reg("vecptr"),
                LlvmInst::extract(vec_layout.clone(), operand.clone(), 0),
            );
            text.assign(reg("veclen"), LlvmInst::extract(vec_layout, operand, 1));
            text.assign(
                reg("veclen64"),
                LlvmInst::cast(CastOp::ZExt, I32, LlvmOperand::reg(reg("veclen")), I64),
            );
            (
                LlvmOperand::reg(reg("vecptr")),
                LlvmOperand::reg(reg("veclen64")),
            )
        }
        _ if is_error_type(member) => {
            let record = source.expect("validated Error layout");
            text.assign(
                reg("record"),
                LlvmInst::extract(record.clone(), operand.clone(), 1),
            );
            text.assign(reg("code"), LlvmInst::extract(record, operand, 2));
            (
                LlvmOperand::reg(reg("record")),
                LlvmOperand::reg(reg("code")),
            )
        }
        Type::Float(kind) => {
            let mut value = operand;
            let mut width = source.expect("validated float layout");
            if *kind == FloatType::Float32 && width == Double {
                // A FLOAT32 member holds a FLOAT32 value: round first.
                text.assign(
                    reg("single"),
                    LlvmInst::cast(CastOp::FPTrunc, Double, value, Float),
                );
                value = LlvmOperand::reg(reg("single"));
                width = Float;
            }
            if width == Float {
                text.assign(
                    reg("double"),
                    LlvmInst::cast(CastOp::FPExt, Float, value, Double),
                );
                value = LlvmOperand::reg(reg("double"));
            }
            text.assign(
                reg("bits"),
                LlvmInst::cast(CastOp::BitCast, Double, value, I64),
            );
            (LlvmOperand::null(), LlvmOperand::reg(reg("bits")))
        }
        Type::Integer(_) | Type::Boolean | Type::Named(_) => {
            let mut value = operand;
            let mut width = source.expect("validated scalar layout");
            let member_width = llvm_type(member).expect("validated member layout");
            if width != member_width {
                // An integer literal (i64) takes the member's width first.
                text.assign(
                    reg("narrow"),
                    LlvmInst::cast(CastOp::Trunc, width, value, member_width.clone()),
                );
                value = LlvmOperand::reg(reg("narrow"));
                width = member_width;
            }
            let payload = if width == I64 {
                value
            } else {
                let extend = if is_unsigned(member) || width == I1 {
                    CastOp::ZExt
                } else {
                    CastOp::SExt
                };
                text.assign(reg("wide"), LlvmInst::cast(extend, width, value, I64));
                LlvmOperand::reg(reg("wide"))
            };
            (LlvmOperand::null(), payload)
        }
        // NULL, NA, EOF: the tag is the value.
        _ => (LlvmOperand::null(), LlvmOperand::int(0)),
    };
    let mut tag_value = tag(member);
    if *member == Type::String && to.contains(&Type::EndOfFile) {
        // A string read by `INPUT` is the `@.bn_eof` sentinel at end of
        // input; no other string has that address (a private constant
        // without `unnamed_addr` is never merged).
        text.assign(
            reg("eof"),
            LlvmInst::icmp(
                ICmpCond::Eq,
                Ptr,
                pointer.clone(),
                crate::layout::string_payload(".bn_eof"),
            ),
        );
        text.assign(
            reg("eoftag"),
            LlvmInst::select(
                LlvmOperand::reg(reg("eof")),
                I32,
                tag(&Type::EndOfFile),
                tag_value,
            ),
        );
        tag_value = LlvmOperand::reg(reg("eoftag"));
    }
    assemble(text, name, tag_value, pointer, payload)
}

/// `%v{destination}` = the default of a general alternative: the default of
/// its first member, as `bni` gives it (zero, `FALSE`, `""`).
pub(crate) fn emit_default(
    text: &mut crate::ir::LlvmModule,
    destination: ValueId,
    members: &[Type],
) {
    let first = members.first().expect("alternative has members");
    let name = format!("v{}", destination.0);
    let reg = |suffix: &str| format!("{name}_{suffix}");
    let pointer = if *first == Type::String {
        crate::layout::string_payload(".bn_empty")
    } else {
        LlvmOperand::null()
    };
    text.assign(
        reg("tag"),
        LlvmInst::insert(layout(), LlvmOperand::undef(), I32, tag(first), 0),
    );
    text.assign(
        reg("ptr"),
        LlvmInst::insert(layout(), LlvmOperand::reg(reg("tag")), Ptr, pointer, 1),
    );
    // Zero is also the bits of `0.0` and `FALSE`.
    text.assign(
        name.clone(),
        LlvmInst::insert(
            layout(),
            LlvmOperand::reg(reg("ptr")),
            I64,
            LlvmOperand::int(0),
            2,
        ),
    );
}

/// Widening (0.7.md, "Alternative types: identity and assignment", rule 3)
/// from an alternative with a dedicated layout a general alternative can
/// contain. Each keeps a payload where the general layout keeps it, so only
/// the tag is computed:
/// - `Class OR NULL` (`ptr`): the null pointer means `NULL`, else the object.
/// - `T OR Error` (`{ i1 error, ptr, i64 }`, the form `bn_rt` returns): the
///   flag means `Error`, the `NA` / `EOF` sentinel pointer means that
///   member, and otherwise the value member is held (the unit member when
///   there is none, as in `NULL OR Error`).
fn widen_dedicated(
    text: &mut crate::ir::LlvmModule,
    name: &str,
    operand: LlvmOperand,
    from: &Type,
    members: &[Type],
    to: &[Type],
) -> LlvmOperand {
    let reg = |suffix: &str| format!("{name}_{suffix}");
    let source = llvm_type(from).expect("validated dedicated layout");
    if source == Ptr {
        let is_text = members.contains(&Type::EndOfFile);
        let (unit, sentinel) = if is_text {
            (Type::EndOfFile, crate::layout::string_payload(".bn_eof"))
        } else {
            (Type::Null, LlvmOperand::null())
        };
        let held = members
            .iter()
            .find(|member| **member != unit)
            .expect("a sentinel layout has a member besides the sentinel");
        text.assign(
            reg("null"),
            LlvmInst::icmp(ICmpCond::Eq, Ptr, operand.clone(), sentinel),
        );
        text.assign(
            reg("tag"),
            LlvmInst::select(LlvmOperand::reg(reg("null")), I32, tag(&unit), tag(held)),
        );
        text.assign(
            reg("withtag"),
            LlvmInst::insert(
                layout(),
                LlvmOperand::undef(),
                I32,
                LlvmOperand::reg(reg("tag")),
                0,
            ),
        );
        text.assign(
            reg("withptr"),
            LlvmInst::insert(layout(), LlvmOperand::reg(reg("withtag")), Ptr, operand, 1),
        );
        text.assign(
            name,
            LlvmInst::insert(
                layout(),
                LlvmOperand::reg(reg("withptr")),
                I64,
                function_signature_operand(held),
                2,
            ),
        );
        return LlvmOperand::reg(name);
    }
    if source == crate::layout::vector_ty() {
        return widen_nullable_region(text, name, operand, members, to);
    }
    if source == crate::layout::status_pointer_ty() || source == crate::layout::status_endpoint_ty()
    {
        let special = members
            .iter()
            .find(|member| {
                is_error_type(member)
                    || matches!(member, Type::Null | Type::NotAvailable | Type::EndOfFile)
            })
            .expect("a status alternative has its absent or error member");
        let value_member = members
            .iter()
            .find(|member| *member != special)
            .expect("a status alternative has its value member");
        text.assign(
            reg("flag"),
            LlvmInst::extract(source.clone(), operand.clone(), 0),
        );
        text.assign(
            reg("pointer"),
            LlvmInst::extract(source.clone(), operand.clone(), 1),
        );
        let payload = if source == crate::layout::status_endpoint_ty() {
            text.assign(reg("port"), LlvmInst::extract(source, operand, 2));
            text.assign(
                reg("port64"),
                LlvmInst::cast(CastOp::ZExt, I32, LlvmOperand::reg(reg("port")), I64),
            );
            text.assign(
                reg("payload"),
                LlvmInst::select(
                    LlvmOperand::reg(reg("flag")),
                    I64,
                    LlvmOperand::int(0),
                    LlvmOperand::reg(reg("port64")),
                ),
            );
            LlvmOperand::reg(reg("payload"))
        } else {
            LlvmOperand::int(0)
        };
        text.assign(
            reg("tag"),
            LlvmInst::select(
                LlvmOperand::reg(reg("flag")),
                I32,
                tag(special),
                tag(value_member),
            ),
        );
        text.assign(
            reg("withtag"),
            LlvmInst::insert(
                layout(),
                LlvmOperand::undef(),
                I32,
                LlvmOperand::reg(reg("tag")),
                0,
            ),
        );
        text.assign(
            reg("withptr"),
            LlvmInst::insert(
                layout(),
                LlvmOperand::reg(reg("withtag")),
                Ptr,
                LlvmOperand::reg(reg("pointer")),
                1,
            ),
        );
        text.assign(
            name,
            LlvmInst::insert(layout(), LlvmOperand::reg(reg("withptr")), I64, payload, 2),
        );
        return LlvmOperand::reg(name);
    }
    assert_eq!(
        source,
        LlvmType::struct_of([I1, Ptr, I64]),
        "a general alternative contains only `Class OR NULL` or `T OR Error`"
    );
    let is_unit =
        |member: &&Type| matches!(member, Type::Null | Type::NotAvailable | Type::EndOfFile);
    let unit_member = members.iter().find(is_unit);
    let value_member = members
        .iter()
        .find(|member| !is_error_type(member) && !is_unit(member))
        .or(unit_member)
        .expect("dedicated layout has a member besides Error");
    let error = members
        .iter()
        .find(|member| is_error_type(member))
        .or(unit_member)
        .expect("Error or unit member");
    text.assign(
        reg("error"),
        LlvmInst::extract(source.clone(), operand.clone(), 0),
    );
    text.assign(
        reg("pointer"),
        LlvmInst::extract(source.clone(), operand.clone(), 1),
    );
    text.assign(reg("payload"), LlvmInst::extract(source, operand, 2));
    let mut value_tag = tag(value_member);
    if let Some(sentinel) = Sentinel::of(members) {
        text.assign(
            reg("sentinel"),
            LlvmInst::icmp(
                ICmpCond::Eq,
                Ptr,
                LlvmOperand::reg(reg("pointer")),
                sentinel.pointer(),
            ),
        );
        text.assign(
            reg("valuetag"),
            LlvmInst::select(
                LlvmOperand::reg(reg("sentinel")),
                I32,
                tag(unit_member.expect("sentinel member")),
                value_tag,
            ),
        );
        value_tag = LlvmOperand::reg(reg("valuetag"));
    }
    text.assign(
        reg("tag"),
        LlvmInst::select(LlvmOperand::reg(reg("error")), I32, tag(error), value_tag),
    );
    assemble(
        text,
        name,
        LlvmOperand::reg(reg("tag")),
        LlvmOperand::reg(reg("pointer")),
        LlvmOperand::reg(reg("payload")),
    )
}

/// Widens `POINTER TO T[] OR NULL` (`{ ptr, i32 }`): a null pointer means `NULL`; otherwise the
/// pointer member of `to` holds the pointer and its length, with the element
/// code when that member is opaque.
fn widen_nullable_region(
    text: &mut crate::ir::LlvmModule,
    name: &str,
    operand: LlvmOperand,
    members: &[Type],
    to: &[Type],
) -> LlvmOperand {
    let source = crate::layout::vector_ty();
    let reg = |suffix: &str| format!("{name}_{suffix}");
    let pointer = members
        .iter()
        .find(|member| matches!(member, Type::Pointer { .. }))
        .expect("a general alternative widened from a region has its pointer member");
    let target = target_member(pointer, to);
    text.assign(
        reg("pointer"),
        LlvmInst::extract(source.clone(), operand.clone(), 0),
    );
    text.assign(reg("length"), LlvmInst::extract(source, operand, 1));
    text.assign(
        reg("null"),
        LlvmInst::icmp(
            ICmpCond::Eq,
            Ptr,
            LlvmOperand::reg(reg("pointer")),
            LlvmOperand::null(),
        ),
    );
    let is_null = LlvmOperand::reg(reg("null"));
    let length = LlvmOperand::reg(reg("length"));
    let held = if crate::layout::opaque_pointer_member(&target) {
        pack_region_payload(text, &reg("region"), length, region_element_code(pointer))
    } else {
        text.assign(
            reg("length64"),
            LlvmInst::cast(CastOp::ZExt, I32, length, I64),
        );
        LlvmOperand::reg(reg("length64"))
    };
    text.assign(
        reg("tag"),
        LlvmInst::select(is_null.clone(), I32, tag(&Type::Null), tag(&target)),
    );
    text.assign(
        reg("payload"),
        LlvmInst::select(is_null, I64, LlvmOperand::int(0), held),
    );
    assemble(
        text,
        name,
        LlvmOperand::reg(reg("tag")),
        LlvmOperand::reg(reg("pointer")),
        LlvmOperand::reg(reg("payload")),
    )
}

/// Widening from a general alternative into one with the dedicated
/// `{ i1 error, ptr, i64 }` layout (the only dedicated layout with general
/// subsets): the flag is the `Error` tag, the pointer is the `NA` / `EOF`
/// sentinel when the tag is that member, and the payloads carry over.
pub(crate) fn narrow_layout(
    text: &mut crate::ir::LlvmModule,
    name: &str,
    operand: LlvmOperand,
    to: &[Type],
) -> LlvmOperand {
    let reg = |suffix: &str| format!("{name}_{suffix}");
    let target = LlvmType::struct_of([I1, Ptr, I64]);
    text.assign(reg("tag"), LlvmInst::extract(layout(), operand.clone(), 0));
    text.assign(
        reg("pointer"),
        LlvmInst::extract(layout(), operand.clone(), 1),
    );
    text.assign(reg("payload"), LlvmInst::extract(layout(), operand, 2));
    let error = to
        .iter()
        .find(|member| is_error_type(member))
        .expect("Error member");
    text.assign(
        reg("error"),
        LlvmInst::icmp(ICmpCond::Eq, I32, LlvmOperand::reg(reg("tag")), tag(error)),
    );
    let mut pointer = LlvmOperand::reg(reg("pointer"));
    if let Some(sentinel) = Sentinel::of(to) {
        let unit = to
            .iter()
            .find(|member| matches!(member, Type::NotAvailable | Type::EndOfFile))
            .expect("sentinel member");
        text.assign(
            reg("isunit"),
            LlvmInst::icmp(ICmpCond::Eq, I32, LlvmOperand::reg(reg("tag")), tag(unit)),
        );
        text.assign(
            reg("withsentinel"),
            LlvmInst::select(
                LlvmOperand::reg(reg("isunit")),
                Ptr,
                sentinel.pointer(),
                pointer,
            ),
        );
        pointer = LlvmOperand::reg(reg("withsentinel"));
    }
    text.assign(
        reg("withflag"),
        LlvmInst::insert(
            target.clone(),
            LlvmOperand::undef(),
            I1,
            LlvmOperand::reg(reg("error")),
            0,
        ),
    );
    text.assign(
        reg("withptr"),
        LlvmInst::insert(
            target.clone(),
            LlvmOperand::reg(reg("withflag")),
            Ptr,
            pointer,
            1,
        ),
    );
    text.assign(
        name,
        LlvmInst::insert(
            target,
            LlvmOperand::reg(reg("withptr")),
            I64,
            LlvmOperand::reg(reg("payload")),
            2,
        ),
    );
    LlvmOperand::reg(name)
}

#[path = "general_alternative/emission.rs"]
mod emission;
pub(crate) use emission::{emit_is, extract, extract_region};

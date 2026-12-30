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
    BinaryOp, CastOp, FCmpCond, ICmpCond, InstSink, LlvmInst, LlvmOperand,
    LlvmType::{self, Double, Float, I1, I32, I64, Ptr},
};
use crate::layout::pointer_payload_member;
pub(crate) use crate::layout::{general_layout as layout, region_member, vector_member};
use bn_types::alternatives::member_code;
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
/// a literal takes, or the opaque pointer a typed pointer widens to.
fn target_member(from: &Type, to: &[Type]) -> Type {
    let stored = stored_member(from, to);
    if to.contains(stored) {
        return stored.clone();
    }
    if matches!(from, Type::Pointer { .. })
        && let Some(opaque) = to
            .iter()
            .find(|member| crate::layout::opaque_pointer_member(member))
    {
        return opaque.clone();
    }
    stored.clone()
}

/// One general alternative widens into another unchanged when every member
/// code is kept. A typed pointer region that becomes `POINTER TO VOID` instead
/// rewrites its tag and packs the element code with the length.
fn widen_general_general(
    text: &mut crate::ir::LlvmModule,
    name: &str,
    operand: LlvmOperand,
    from: &[Type],
    to: &[Type],
) -> LlvmOperand {
    let reg = |suffix: &str| format!("{name}_{suffix}");
    let (Some(source_pointer), Some(opaque_target)) = (
        from.iter()
            .find(|member| matches!(member, Type::Pointer { .. })),
        to.iter()
            .find(|member| crate::layout::opaque_pointer_member(member)),
    ) else {
        return operand;
    };
    if crate::layout::opaque_pointer_member(source_pointer) {
        return operand;
    }
    let source_code = match source_pointer {
        Type::Pointer { element, .. } => member_code(element).unwrap_or(0),
        _ => 0,
    };
    text.assign(reg("tag"), LlvmInst::extract(layout(), operand.clone(), 0));
    text.assign(reg("ptr"), LlvmInst::extract(layout(), operand.clone(), 1));
    text.assign(reg("payload"), LlvmInst::extract(layout(), operand, 2));
    text.assign(
        reg("source"),
        LlvmInst::icmp(
            ICmpCond::Eq,
            I32,
            LlvmOperand::reg(reg("tag")),
            tag(source_pointer),
        ),
    );
    let source_payload = LlvmOperand::reg(reg("payload"));
    let source_length = opaque_length(text, &reg("region"), &source_payload);
    let packed = pack_region_payload(
        text,
        &reg("region"),
        source_length,
        LlvmOperand::int(i64::from(source_code)),
    );
    text.assign(
        reg("newtag"),
        LlvmInst::select(
            LlvmOperand::reg(reg("source")),
            I32,
            tag(opaque_target),
            LlvmOperand::reg(reg("tag")),
        ),
    );
    text.assign(
        reg("newpayload"),
        LlvmInst::select(LlvmOperand::reg(reg("source")), I64, packed, source_payload),
    );
    text.assign(
        reg("withtag"),
        LlvmInst::insert(
            layout(),
            LlvmOperand::undef(),
            I32,
            LlvmOperand::reg(reg("newtag")),
            0,
        ),
    );
    text.assign(
        reg("withptr"),
        LlvmInst::insert(
            layout(),
            LlvmOperand::reg(reg("withtag")),
            Ptr,
            LlvmOperand::reg(reg("ptr")),
            1,
        ),
    );
    text.assign(
        name,
        LlvmInst::insert(
            layout(),
            LlvmOperand::reg(reg("withptr")),
            I64,
            LlvmOperand::reg(reg("newpayload")),
            2,
        ),
    );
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
        return widen_dedicated(text, name, operand, from, members);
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
    text.assign(
        reg("tag"),
        LlvmInst::insert(layout(), LlvmOperand::undef(), I32, tag_value, 0),
    );
    text.assign(
        reg("ptr"),
        LlvmInst::insert(layout(), LlvmOperand::reg(reg("tag")), Ptr, pointer, 1),
    );
    text.assign(
        name,
        LlvmInst::insert(layout(), LlvmOperand::reg(reg("ptr")), I64, payload, 2),
    );
    LlvmOperand::reg(name)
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
        // `POINTER TO T[] OR NULL` (`{ ptr, i32 }`): a null pointer means
        // `NULL`; otherwise the region member holds the pointer and its length.
        let pointer_member = members
            .iter()
            .find(|member| region_member(member))
            .expect("a general alternative widened from a region has its pointer member");
        let unit = members
            .iter()
            .find(|member| **member == Type::Null)
            .expect("a nullable region widens to an alternative with NULL");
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
        text.assign(
            reg("tag"),
            LlvmInst::select(
                LlvmOperand::reg(reg("null")),
                I32,
                tag(unit),
                tag(pointer_member),
            ),
        );
        text.assign(
            reg("length64"),
            LlvmInst::cast(CastOp::ZExt, I32, LlvmOperand::reg(reg("length")), I64),
        );
        text.assign(
            reg("payload"),
            LlvmInst::select(
                LlvmOperand::reg(reg("null")),
                I64,
                LlvmOperand::int(0),
                LlvmOperand::reg(reg("length64")),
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
            LlvmInst::insert(
                layout(),
                LlvmOperand::reg(reg("withptr")),
                I64,
                LlvmOperand::reg(reg("payload")),
                2,
            ),
        );
        return LlvmOperand::reg(name);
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
        LlvmInst::insert(
            layout(),
            LlvmOperand::reg(reg("withptr")),
            I64,
            LlvmOperand::reg(reg("payload")),
            2,
        ),
    );
    LlvmOperand::reg(name)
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

/// Writes `%{dest}` = the `member` a general alternative holds; the IR has
/// already proven which member that is (an `IS` test or the last store).
pub(crate) fn extract(
    text: &mut crate::ir::LlvmModule,
    dest: &str,
    operand: &LlvmOperand,
    member: &Type,
) {
    let reg = |suffix: &str| format!("{dest}_{suffix}");
    let payload = || LlvmInst::extract(layout(), operand.clone(), 2);
    match member {
        Type::String => text.assign(dest, LlvmInst::extract(layout(), operand.clone(), 1)),
        _ if pointer_payload_member(member) => {
            text.assign(dest, LlvmInst::extract(layout(), operand.clone(), 1));
        }
        _ if crate::layout::opaque_pointer_member(member) => {
            let region = crate::layout::region_ty();
            text.assign(
                reg("opaqueptr"),
                LlvmInst::extract(layout(), operand.clone(), 1),
            );
            text.assign(reg("opaquepayload"), payload());
            let packed = LlvmOperand::reg(reg("opaquepayload"));
            let length = opaque_length(text, &reg("opaque"), &packed);
            let code = opaque_code(text, &reg("opaque"), &packed);
            text.assign(
                reg("opaque0"),
                LlvmInst::insert(
                    region.clone(),
                    LlvmOperand::undef(),
                    Ptr,
                    LlvmOperand::reg(reg("opaqueptr")),
                    0,
                ),
            );
            text.assign(
                reg("opaque1"),
                LlvmInst::insert(
                    region.clone(),
                    LlvmOperand::reg(reg("opaque0")),
                    I32,
                    length,
                    1,
                ),
            );
            text.assign(
                dest,
                LlvmInst::insert(region, LlvmOperand::reg(reg("opaque1")), I32, code, 2),
            );
        }
        _ if vector_member(member) || region_member(member) => {
            let vec_layout = LlvmType::struct_of([Ptr, I32]);
            text.assign(
                reg("vecptr"),
                LlvmInst::extract(layout(), operand.clone(), 1),
            );
            text.assign(reg("veclen64"), payload());
            text.assign(
                reg("veclen"),
                LlvmInst::cast(CastOp::Trunc, I64, LlvmOperand::reg(reg("veclen64")), I32),
            );
            text.assign(
                reg("withptr"),
                LlvmInst::insert(
                    vec_layout.clone(),
                    LlvmOperand::undef(),
                    Ptr,
                    LlvmOperand::reg(reg("vecptr")),
                    0,
                ),
            );
            text.assign(
                dest,
                LlvmInst::insert(
                    vec_layout,
                    LlvmOperand::reg(reg("withptr")),
                    I32,
                    LlvmOperand::reg(reg("veclen")),
                    1,
                ),
            );
        }
        _ if is_error_type(member) => {
            let error = LlvmType::struct_of([I1, Ptr, I64]);
            text.assign(
                reg("record"),
                LlvmInst::extract(layout(), operand.clone(), 1),
            );
            text.assign(reg("code"), payload());
            text.assign(
                reg("flag"),
                LlvmInst::insert(
                    error.clone(),
                    LlvmOperand::undef(),
                    I1,
                    LlvmOperand::bool(true),
                    0,
                ),
            );
            text.assign(
                reg("with_record"),
                LlvmInst::insert(
                    error.clone(),
                    LlvmOperand::reg(reg("flag")),
                    Ptr,
                    LlvmOperand::reg(reg("record")),
                    1,
                ),
            );
            text.assign(
                dest,
                LlvmInst::insert(
                    error,
                    LlvmOperand::reg(reg("with_record")),
                    I64,
                    LlvmOperand::reg(reg("code")),
                    2,
                ),
            );
        }
        Type::Float(kind) => {
            text.assign(reg("bits"), payload());
            let double = if *kind == FloatType::Float32 {
                reg("double")
            } else {
                dest.to_owned()
            };
            text.assign(
                double.clone(),
                LlvmInst::cast(CastOp::BitCast, I64, LlvmOperand::reg(reg("bits")), Double),
            );
            if *kind == FloatType::Float32 {
                text.assign(
                    dest,
                    LlvmInst::cast(CastOp::FPTrunc, Double, LlvmOperand::reg(double), Float),
                );
            }
        }
        Type::Boolean => {
            text.assign(reg("bits"), payload());
            text.assign(
                dest,
                LlvmInst::icmp(
                    ICmpCond::Ne,
                    I64,
                    LlvmOperand::reg(reg("bits")),
                    LlvmOperand::int(0),
                ),
            );
        }
        Type::Integer(_) | Type::Named(_) => {
            let width = llvm_type(member).expect("validated member");
            if width == I64 {
                text.assign(dest, payload());
            } else {
                text.assign(reg("bits"), payload());
                text.assign(
                    dest,
                    LlvmInst::cast(CastOp::Trunc, I64, LlvmOperand::reg(reg("bits")), width),
                );
            }
        }
        Type::NotAvailable => text.assign(
            dest,
            LlvmInst::insert(
                LlvmType::struct_of([I1, Double]),
                LlvmOperand::undef(),
                I1,
                LlvmOperand::bool(true),
                0,
            ),
        ),
        Type::EndOfFile => {
            text.assign(dest, crate::layout::string_payload_address(".bn_eof"));
        }
        // NULL: the null pointer.
        _ => text.assign(
            dest,
            LlvmInst::cast(CastOp::IntToPtr, I64, LlvmOperand::int(0), Ptr),
        ),
    }
}

/// The member `IS test` names, if the alternative has it.
fn tested_member<'a>(members: &'a [Type], test: &str, test_ty: &Type) -> Option<&'a Type> {
    members.iter().find(|member| {
        *member == test_ty
            || alternative_is(member, test)
            || (is_error_type(member) && test == "Error")
    })
}

/// `%v{destination} = left IS test` on a general alternative.
pub(crate) fn emit_is(
    text: &mut crate::ir::LlvmModule,
    destination: ValueId,
    left: ValueId,
    members: &[Type],
    test_name: &str,
    test_ty: &Type,
) {
    let id = destination.0;
    let reg = |suffix: &str| format!("genis{id}_{suffix}");
    text.assign(reg("tag"), LlvmInst::extract(layout(), value_reg(left), 0));
    if let Some(condition) = match test_name {
        "NAN" => Some((FCmpCond::Uno, 0.0)),
        "INF" => Some((FCmpCond::Oeq, f64::INFINITY)),
        "-INF" => Some((FCmpCond::Oeq, f64::NEG_INFINITY)),
        _ => None,
    } {
        // `IS NAN` / `IS INF`: a float member holding that value.
        text.assign(reg("bits"), LlvmInst::extract(layout(), value_reg(left), 2));
        text.assign(
            reg("double"),
            LlvmInst::cast(CastOp::BitCast, I64, LlvmOperand::reg(reg("bits")), Double),
        );
        text.assign(
            reg("value"),
            LlvmInst::fcmp(
                condition.0,
                Double,
                LlvmOperand::reg(reg("double")),
                LlvmOperand::float(condition.1),
            ),
        );
        let mut held = LlvmOperand::bool(false);
        for (index, member) in members
            .iter()
            .filter(|member| matches!(member, Type::Float(_)))
            .enumerate()
        {
            text.assign(
                reg(&format!("float{index}")),
                LlvmInst::icmp(ICmpCond::Eq, I32, LlvmOperand::reg(reg("tag")), tag(member)),
            );
            text.assign(
                reg(&format!("any{index}")),
                LlvmInst::binary(
                    crate::ir::BinaryOp::Or,
                    I1,
                    held,
                    LlvmOperand::reg(reg(&format!("float{index}"))),
                ),
            );
            held = LlvmOperand::reg(reg(&format!("any{index}")));
        }
        text.assign(
            format!("v{id}"),
            LlvmInst::binary(
                crate::ir::BinaryOp::And,
                I1,
                held,
                LlvmOperand::reg(reg("value")),
            ),
        );
        return;
    }
    if let Some(spec) = bn_types::pointers::parse_pointer_is(test_name) {
        if spec.void {
            let mut held = LlvmOperand::bool(false);
            for (index, member) in members
                .iter()
                .filter(|member| matches!(member, Type::Pointer { .. }))
                .enumerate()
            {
                text.assign(
                    reg(&format!("ptr{index}")),
                    LlvmInst::icmp(ICmpCond::Eq, I32, LlvmOperand::reg(reg("tag")), tag(member)),
                );
                text.assign(
                    reg(&format!("anyptr{index}")),
                    LlvmInst::binary(
                        crate::ir::BinaryOp::Or,
                        I1,
                        held,
                        LlvmOperand::reg(reg(&format!("ptr{index}"))),
                    ),
                );
                held = LlvmOperand::reg(reg(&format!("anyptr{index}")));
            }
            text.assign(
                format!("v{id}"),
                LlvmInst::binary(crate::ir::BinaryOp::Or, I1, LlvmOperand::bool(false), held),
            );
            return;
        }
        let expected_length = match spec.length {
            bn_types::PointerLength::Fixed(length) => Some(length),
            bn_types::PointerLength::One => Some(1),
            bn_types::PointerLength::Dynamic => None,
        };
        if let Some(member) = members.iter().find(|member| {
            matches!(member, Type::Pointer { .. })
                && bn_types::pointers::pointer_element_matches(member, test_name)
        }) {
            if let Some(length) = expected_length {
                text.assign(
                    reg("tagmatch"),
                    LlvmInst::icmp(ICmpCond::Eq, I32, LlvmOperand::reg(reg("tag")), tag(member)),
                );
                text.assign(reg("len"), LlvmInst::extract(layout(), value_reg(left), 2));
                let wide = i64::try_from(length).unwrap_or(i64::MAX);
                text.assign(
                    reg("lenmatch"),
                    LlvmInst::icmp(
                        ICmpCond::Eq,
                        I64,
                        LlvmOperand::reg(reg("len")),
                        LlvmOperand::int(wide),
                    ),
                );
                text.assign(
                    format!("v{id}"),
                    LlvmInst::binary(
                        crate::ir::BinaryOp::And,
                        I1,
                        LlvmOperand::reg(reg("tagmatch")),
                        LlvmOperand::reg(reg("lenmatch")),
                    ),
                );
                return;
            }
            text.assign(
                format!("v{id}"),
                LlvmInst::icmp(ICmpCond::Eq, I32, LlvmOperand::reg(reg("tag")), tag(member)),
            );
            return;
        }
        if let Some(member) = members
            .iter()
            .find(|member| crate::layout::opaque_pointer_member(member))
        {
            text.assign(
                reg("payload"),
                LlvmInst::extract(layout(), value_reg(left), 2),
            );
            let packed = LlvmOperand::reg(reg("payload"));
            let length = opaque_length(text, &reg("oplen"), &packed);
            let code = opaque_code(text, &reg("opcode"), &packed);
            let expected_code =
                bn_types::alternatives::member_code(&spec.element).unwrap_or(u32::MAX);
            text.assign(
                reg("optag"),
                LlvmInst::icmp(ICmpCond::Eq, I32, LlvmOperand::reg(reg("tag")), tag(member)),
            );
            text.assign(
                reg("opptr"),
                LlvmInst::extract(layout(), value_reg(left), 1),
            );
            text.assign(
                reg("opnonnull"),
                LlvmInst::icmp(
                    ICmpCond::Ne,
                    Ptr,
                    LlvmOperand::reg(reg("opptr")),
                    LlvmOperand::null(),
                ),
            );
            text.assign(
                reg("opcodeok"),
                LlvmInst::icmp(
                    ICmpCond::Eq,
                    I32,
                    code,
                    LlvmOperand::int(i64::from(expected_code)),
                ),
            );
            text.assign(
                reg("opbase"),
                LlvmInst::binary(
                    crate::ir::BinaryOp::And,
                    I1,
                    LlvmOperand::reg(reg("optag")),
                    LlvmOperand::reg(reg("opnonnull")),
                ),
            );
            text.assign(
                reg("opheld"),
                LlvmInst::binary(
                    crate::ir::BinaryOp::And,
                    I1,
                    LlvmOperand::reg(reg("opbase")),
                    LlvmOperand::reg(reg("opcodeok")),
                ),
            );
            if let Some(expected_len) = expected_length {
                let wide = i64::try_from(expected_len).unwrap_or(i64::MAX);
                text.assign(
                    reg("oplenok"),
                    LlvmInst::icmp(ICmpCond::Eq, I32, length, LlvmOperand::int(wide)),
                );
                text.assign(
                    format!("v{id}"),
                    LlvmInst::binary(
                        crate::ir::BinaryOp::And,
                        I1,
                        LlvmOperand::reg(reg("opheld")),
                        LlvmOperand::reg(reg("oplenok")),
                    ),
                );
            } else {
                text.assign(
                    format!("v{id}"),
                    LlvmInst::binary(
                        crate::ir::BinaryOp::Or,
                        I1,
                        LlvmOperand::reg(reg("opheld")),
                        LlvmOperand::bool(false),
                    ),
                );
            }
            return;
        }
        text.assign(
            format!("v{id}"),
            LlvmInst::icmp(
                ICmpCond::Eq,
                I32,
                LlvmOperand::reg(reg("tag")),
                LlvmOperand::int(-1),
            ),
        );
        return;
    }
    let Some(member) = tested_member(members, test_name, test_ty) else {
        text.assign(
            format!("v{id}"),
            LlvmInst::icmp(
                ICmpCond::Eq,
                I32,
                LlvmOperand::reg(reg("tag")),
                LlvmOperand::int(-1),
            ),
        );
        return;
    };
    if matches!(member, Type::Function { .. }) {
        text.assign(
            reg("tagmatch"),
            LlvmInst::icmp(ICmpCond::Eq, I32, LlvmOperand::reg(reg("tag")), tag(member)),
        );
        text.assign(reg("sig"), LlvmInst::extract(layout(), value_reg(left), 2));
        text.assign(
            reg("sigmatch"),
            LlvmInst::icmp(
                ICmpCond::Eq,
                I64,
                LlvmOperand::reg(reg("sig")),
                function_signature_operand(member),
            ),
        );
        text.assign(
            format!("v{id}"),
            LlvmInst::binary(
                crate::ir::BinaryOp::And,
                I1,
                LlvmOperand::reg(reg("tagmatch")),
                LlvmOperand::reg(reg("sigmatch")),
            ),
        );
        return;
    }
    text.assign(
        format!("v{id}"),
        LlvmInst::icmp(ICmpCond::Eq, I32, LlvmOperand::reg(reg("tag")), tag(member)),
    );
}

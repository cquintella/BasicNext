// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

// Extraction and `IS` of the general alternative layout `{ i32 tag, ptr, i64 }`.
#![allow(clippy::wildcard_imports)]
use super::*;
use crate::ir::{
    CastOp, FCmpCond, ICmpCond, InstSink, LlvmInst, LlvmOperand,
    LlvmType::{self, Double, Float, I1, I32, I64, Ptr},
};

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

/// As [`extract`] for the region `member`, with a null pointer when the value
/// holds another member, so that the region check of an indexed store stops
/// the program instead of writing through the other member's payload.
pub(crate) fn extract_region(
    text: &mut crate::ir::LlvmModule,
    dest: &str,
    operand: &LlvmOperand,
    member: &Type,
) {
    let reg = |suffix: &str| format!("{dest}_{suffix}");
    extract(text, &reg("held"), operand, member);
    text.assign(reg("tag"), LlvmInst::extract(layout(), operand.clone(), 0));
    text.assign(
        reg("isregion"),
        LlvmInst::icmp(ICmpCond::Eq, I32, LlvmOperand::reg(reg("tag")), tag(member)),
    );
    text.assign(
        reg("pointer"),
        LlvmInst::select(
            LlvmOperand::reg(reg("isregion")),
            Ptr,
            LlvmOperand::reg(reg("held_vecptr")),
            LlvmOperand::null(),
        ),
    );
    text.assign(
        dest,
        LlvmInst::insert(
            crate::layout::vector_ty(),
            LlvmOperand::reg(reg("held")),
            Ptr,
            LlvmOperand::reg(reg("pointer")),
            0,
        ),
    );
}

/// The member `IS test` names, if the alternative has it.
fn tested_member<'a>(members: &'a [Type], test: &str, test_ty: &Type) -> Option<&'a Type> {
    members.iter().find(|member| {
        *member == test_ty
            || alternative_is(member, test)
            || (is_error_type(member) && test == "Error")
    })
}

/// Whether the typed pointer `member` is held, with `length` elements when
/// the test names a length.
fn typed_region_held(
    text: &mut crate::ir::LlvmModule,
    id: u32,
    left: ValueId,
    member: &Type,
    length: Option<u64>,
) -> LlvmOperand {
    let reg = |suffix: &str| format!("genis{id}_{suffix}");
    text.assign(
        reg("tagmatch"),
        LlvmInst::icmp(ICmpCond::Eq, I32, LlvmOperand::reg(reg("tag")), tag(member)),
    );
    let held = LlvmOperand::reg(reg("tagmatch"));
    let Some(length) = length else {
        return held;
    };
    text.assign(reg("len"), LlvmInst::extract(layout(), value_reg(left), 2));
    text.assign(
        reg("lenmatch"),
        LlvmInst::icmp(
            ICmpCond::Eq,
            I64,
            LlvmOperand::reg(reg("len")),
            LlvmOperand::int(i64::try_from(length).unwrap_or(i64::MAX)),
        ),
    );
    both(text, reg("typed"), held, LlvmOperand::reg(reg("lenmatch")))
}

/// Whether the opaque pointer `member` holds an allocation of `element`, with
/// `length` elements when the test names a length.
fn opaque_region_held(
    text: &mut crate::ir::LlvmModule,
    id: u32,
    left: ValueId,
    member: &Type,
    element: &Type,
    length: Option<u64>,
) -> LlvmOperand {
    let reg = |suffix: &str| format!("genis{id}_{suffix}");
    text.assign(
        reg("payload"),
        LlvmInst::extract(layout(), value_reg(left), 2),
    );
    let packed = LlvmOperand::reg(reg("payload"));
    let held_length = opaque_length(text, &reg("oplen"), &packed);
    let code = opaque_code(text, &reg("opcode"), &packed);
    let expected_code = bn_types::alternatives::member_code(element).unwrap_or(u32::MAX);
    text.assign(
        reg("optag"),
        LlvmInst::icmp(ICmpCond::Eq, I32, LlvmOperand::reg(reg("tag")), tag(member)),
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
    let held = both(
        text,
        reg("opheld"),
        LlvmOperand::reg(reg("optag")),
        LlvmOperand::reg(reg("opcodeok")),
    );
    let Some(length) = length else {
        return held;
    };
    text.assign(
        reg("oplenok"),
        LlvmInst::icmp(
            ICmpCond::Eq,
            I32,
            held_length,
            LlvmOperand::int(i64::try_from(length).unwrap_or(i64::MAX)),
        ),
    );
    both(text, reg("opaque"), held, LlvmOperand::reg(reg("oplenok")))
}

/// `%{name} = left and right`.
fn both(
    text: &mut crate::ir::LlvmModule,
    name: String,
    left: LlvmOperand,
    right: LlvmOperand,
) -> LlvmOperand {
    text.assign(
        &name,
        LlvmInst::binary(crate::ir::BinaryOp::And, I1, left, right),
    );
    LlvmOperand::reg(name)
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
        // The value may be held as the typed member or, widened, as the opaque
        // one: the test holds when either does.
        let typed = members
            .iter()
            .find(|member| {
                matches!(member, Type::Pointer { .. })
                    && bn_types::pointers::pointer_element_matches(member, test_name)
            })
            .map(|member| typed_region_held(text, id, left, member, expected_length));
        let opaque = members
            .iter()
            .find(|member| crate::layout::opaque_pointer_member(member))
            .map(|member| {
                opaque_region_held(text, id, left, member, &spec.element, expected_length)
            });
        let never = || LlvmOperand::bool(false);
        text.assign(
            format!("v{id}"),
            LlvmInst::binary(
                crate::ir::BinaryOp::Or,
                I1,
                typed.unwrap_or_else(never),
                opaque.unwrap_or_else(never),
            ),
        );
        return;
    }
    if test_name.ends_with(']') {
        // `T[]` names each vector of `T` of one dimension.
        let mut held = LlvmOperand::bool(false);
        for (index, member) in members
            .iter()
            .filter(|member| matches!(member, Type::Vector { .. }))
            .filter(|member| alternative_is(member, test_name))
            .enumerate()
        {
            let (is_member, any) = (reg(&format!("vector{index}")), reg(&format!("any{index}")));
            text.assign(
                &is_member,
                LlvmInst::icmp(ICmpCond::Eq, I32, LlvmOperand::reg(reg("tag")), tag(member)),
            );
            text.assign(
                &any,
                LlvmInst::binary(
                    crate::ir::BinaryOp::Or,
                    I1,
                    held,
                    LlvmOperand::reg(is_member),
                ),
            );
            held = LlvmOperand::reg(any);
        }
        text.assign(
            format!("v{id}"),
            LlvmInst::binary(crate::ir::BinaryOp::Or, I1, held, LlvmOperand::bool(false)),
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

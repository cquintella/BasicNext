// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Conversions of a value to the representation that its use asks for.

#![allow(clippy::wildcard_imports)]
use super::*;
use crate::ir::InstSink as _;
use crate::ir::LlvmType;

pub(crate) fn coerce_integer(
    text: &mut crate::ir::LlvmModule,
    value: ValueId,
    from_ty: &crate::ir::LlvmType,
    to_ty: &crate::ir::LlvmType,
    unsigned: bool,
) -> crate::ir::LlvmOperand {
    if from_ty == to_ty {
        return crate::ir::LlvmOperand::reg(format!("v{}", value.0));
    }
    let temp = format!("coer{}_{}_{from_ty}_{to_ty}", value.0, text.fresh_tag());
    let from_w = from_ty.integer_bits().unwrap_or(64);
    let to_w = to_ty.integer_bits().unwrap_or(64);
    let own = crate::ir::LlvmOperand::reg(format!("v{}", value.0));
    let (from, to) = (from_ty.clone(), to_ty.clone());
    if from_w < to_w {
        let op = if unsigned {
            crate::ir::CastOp::ZExt
        } else {
            crate::ir::CastOp::SExt
        };
        text.assign(temp.clone(), crate::ir::LlvmInst::cast(op, from, own, to));
    } else {
        text.assign(
            temp.clone(),
            crate::ir::LlvmInst::cast(crate::ir::CastOp::Trunc, from, own, to),
        );
    }
    crate::ir::LlvmOperand::reg(&temp)
}

pub(crate) fn coerce_to_type(
    text: &mut crate::ir::LlvmModule,
    module: &Module,
    value: ValueId,
    from: &Type,
    to: &Type,
) -> crate::ir::LlvmOperand {
    let from_llvm = llvm_type(from).expect("validated coerce source");
    let to_llvm = llvm_type(to).expect("validated coerce target");
    if from_llvm == to_llvm {
        if matches!(from, Type::Alternative(_))
            && matches!(to, Type::Alternative(_))
            && let Some(converted) = crate::alternatives::construct(text, module, value, from, to)
        {
            return converted;
        }
        return crate::ir::LlvmOperand::reg(format!("v{}", value.0));
    }
    if from_llvm == crate::layout::handle_result_ty() && to_llvm == LlvmType::Ptr {
        let union_ty = LlvmType::struct_of([LlvmType::I1, LlvmType::Ptr, LlvmType::I64]);
        if is_integer_handle_type(module, from) || is_integer_handle_type(module, to) {
            let tag = format!("unhdlpayload{}_{}", value.0, text.fresh_tag());
            text.assign(
                tag.clone(),
                crate::ir::LlvmInst::extract(
                    union_ty,
                    crate::ir::LlvmOperand::reg(format!("v{}", value.0)),
                    2,
                ),
            );
            let ptag = format!("unhdlptr{}_{}", value.0, text.fresh_tag());
            let boxed_class =
                crate::type_names::boxed_library_handle_class(module, to).or_else(|| match from {
                    Type::Alternative(members) => members.iter().find_map(|member| {
                        crate::type_names::boxed_library_handle_class(module, member)
                    }),
                    _ => crate::type_names::boxed_library_handle_class(module, from),
                });
            if let Some(class_name) = boxed_class {
                crate::arc_ops::library_ownership::emit_box_library_handle(
                    text,
                    &class_name,
                    crate::ir::LlvmOperand::reg(tag),
                    ptag.clone(),
                );
            } else {
                text.assign(
                    ptag.clone(),
                    crate::ir::LlvmInst::cast(
                        crate::ir::CastOp::IntToPtr,
                        LlvmType::I64,
                        crate::ir::LlvmOperand::reg(tag),
                        LlvmType::Ptr,
                    ),
                );
            }
            return crate::ir::LlvmOperand::reg(&ptag);
        }
        let tag = format!("unptrpayload{}_{}", value.0, text.fresh_tag());
        text.assign(
            tag.clone(),
            crate::ir::LlvmInst::extract(
                union_ty,
                crate::ir::LlvmOperand::reg(format!("v{}", value.0)),
                1,
            ),
        );
        return crate::ir::LlvmOperand::reg(&tag);
    }
    if from_llvm == crate::layout::handle_result_ty()
        && matches!(
            to_llvm,
            LlvmType::I8
                | LlvmType::I16
                | LlvmType::I32
                | LlvmType::I64
                | LlvmType::Float
                | LlvmType::Double
        )
    {
        let tag = format!("unionpayload{}_{}", value.0, text.fresh_tag());
        let union_ty = LlvmType::struct_of([LlvmType::I1, LlvmType::Ptr, LlvmType::I64]);
        text.assign(
            tag.clone(),
            crate::ir::LlvmInst::extract(
                union_ty,
                crate::ir::LlvmOperand::reg(format!("v{}", value.0)),
                2,
            ),
        );
        if matches!(to_llvm, LlvmType::Float | LlvmType::Double) {
            let ftag = format!("{tag}f");
            text.assign(
                ftag.clone(),
                crate::ir::LlvmInst::cast(
                    crate::ir::CastOp::BitCast,
                    LlvmType::I64,
                    crate::ir::LlvmOperand::reg(&tag),
                    LlvmType::Double,
                ),
            );
            if to_llvm == LlvmType::Float {
                let f32tag = format!("{tag}f32");
                text.assign(
                    f32tag.clone(),
                    crate::ir::LlvmInst::cast(
                        crate::ir::CastOp::FPTrunc,
                        LlvmType::Double,
                        crate::ir::LlvmOperand::reg(ftag),
                        LlvmType::Float,
                    ),
                );
                return crate::ir::LlvmOperand::reg(&f32tag);
            }
            return crate::ir::LlvmOperand::reg(&ftag);
        }
        if to_llvm == LlvmType::I64 {
            return crate::ir::LlvmOperand::reg(&tag);
        }
        let ctag = format!("{tag}c");
        let opcode = if to_llvm.integer_bits().unwrap_or(64) < 64 {
            crate::ir::CastOp::Trunc
        } else if is_unsigned(to) {
            crate::ir::CastOp::ZExt
        } else {
            crate::ir::CastOp::SExt
        };
        text.assign(
            ctag.clone(),
            crate::ir::LlvmInst::cast(
                opcode,
                LlvmType::I64,
                crate::ir::LlvmOperand::reg(tag),
                to_llvm,
            ),
        );
        return crate::ir::LlvmOperand::reg(&ctag);
    }
    if let Some(constructed) = alternatives::construct(text, module, value, from, to) {
        return constructed;
    }
    // Each member is a vector, and they share the place of the pair.
    if let (Some(_), Type::Vector { .. }) =
        (crate::general_alternative::general_alternative(from), to)
    {
        let name = format!("vectorof{}_{}", value.0, text.fresh_tag());
        let held = crate::ir::LlvmOperand::reg(format!("v{}", value.0));
        crate::general_alternative::extract(text, &name, &held, to);
        return crate::ir::LlvmOperand::reg(name);
    }
    if from_llvm == crate::layout::status_endpoint_ty() && to_llvm == crate::layout::vector_ty() {
        let tag = format!("endpointcoerce{}_{}", value.0, text.fresh_tag());
        let ep_in = LlvmType::struct_of([LlvmType::I1, LlvmType::Ptr, LlvmType::I32]);
        let ep_out = LlvmType::struct_of([LlvmType::Ptr, LlvmType::I32]);
        let r = |suffix: &str| crate::ir::LlvmOperand::reg(format!("{tag}_{suffix}"));
        text.assign(
            format!("{tag}_ptr"),
            crate::ir::LlvmInst::extract(
                ep_in.clone(),
                crate::ir::LlvmOperand::reg(format!("v{}", value.0)),
                1,
            ),
        );
        text.assign(
            format!("{tag}_port"),
            crate::ir::LlvmInst::extract(
                ep_in,
                crate::ir::LlvmOperand::reg(format!("v{}", value.0)),
                2,
            ),
        );
        text.assign(
            format!("{tag}_0"),
            crate::ir::LlvmInst::insert(
                ep_out.clone(),
                crate::ir::LlvmOperand::undef(),
                LlvmType::Ptr,
                r("ptr"),
                0,
            ),
        );
        text.assign(
            tag.clone(),
            crate::ir::LlvmInst::insert(ep_out, r("0"), LlvmType::I32, r("port"), 1),
        );
        return crate::ir::LlvmOperand::reg(&tag);
    }
    if from_llvm == crate::layout::vector_ty() && to_llvm == crate::layout::region_ty() {
        let elem_code = match from {
            Type::Pointer { element, .. } => {
                bn_types::alternatives::member_code(element).unwrap_or(0)
            }
            _ => 0,
        };
        let tag = format!("voidcoer{}_{}", value.0, text.fresh_tag());
        let fat_void = crate::layout::region_ty();
        let val = crate::ir::LlvmOperand::reg(format!("v{}", value.0));
        let ptr_val = format!("{tag}_ptr");
        let len_val = format!("{tag}_len");
        text.assign(
            ptr_val.clone(),
            crate::ir::LlvmInst::extract(crate::layout::vector_ty(), val.clone(), 0),
        );
        text.assign(
            len_val.clone(),
            crate::ir::LlvmInst::extract(crate::layout::vector_ty(), val, 1),
        );
        let ins0 = format!("{tag}_0");
        text.assign(
            ins0.clone(),
            crate::ir::LlvmInst::insert(
                fat_void.clone(),
                crate::ir::LlvmOperand::undef(),
                LlvmType::Ptr,
                crate::ir::LlvmOperand::reg(ptr_val),
                0,
            ),
        );
        let ins1 = format!("{tag}_1");
        text.assign(
            ins1.clone(),
            crate::ir::LlvmInst::insert(
                fat_void.clone(),
                crate::ir::LlvmOperand::reg(ins0),
                LlvmType::I32,
                crate::ir::LlvmOperand::reg(len_val),
                1,
            ),
        );
        text.assign(
            tag.clone(),
            crate::ir::LlvmInst::insert(
                fat_void,
                crate::ir::LlvmOperand::reg(ins1),
                LlvmType::I32,
                crate::ir::LlvmOperand::int(i64::from(elem_code)),
                2,
            ),
        );
        return crate::ir::LlvmOperand::reg(&tag);
    }
    if from_llvm.is_integer() && to_llvm.is_integer() {
        return coerce_integer(
            text,
            value,
            &from_llvm,
            &to_llvm,
            is_unsigned(to) || is_unsigned(from),
        );
    }
    if matches!(
        (from_llvm.clone(), to_llvm.clone()),
        (LlvmType::Float, LlvmType::Double) | (LlvmType::Double, LlvmType::Float)
    ) {
        let temp = format!(
            "fcoer{}_{}_{from_llvm}_{to_llvm}",
            value.0,
            text.fresh_tag()
        );
        let (opcode, from, to) = if from_llvm == LlvmType::Float {
            (crate::ir::CastOp::FPExt, LlvmType::Float, LlvmType::Double)
        } else {
            (
                crate::ir::CastOp::FPTrunc,
                LlvmType::Double,
                LlvmType::Float,
            )
        };
        text.assign(
            temp.clone(),
            crate::ir::LlvmInst::cast(
                opcode,
                from,
                crate::ir::LlvmOperand::reg(format!("v{}", value.0)),
                to,
            ),
        );
        return crate::ir::LlvmOperand::reg(&temp);
    }
    crate::ir::LlvmOperand::reg(format!("v{}", value.0))
}

pub(crate) fn extend_to_i64(
    text: &mut crate::ir::LlvmModule,
    value: ValueId,
    ty: &Type,
) -> crate::ir::LlvmOperand {
    match llvm_type(ty).expect("validated extension type") {
        LlvmType::I64 => crate::ir::LlvmOperand::reg(format!("v{}", value.0)),
        llvm_ty => {
            let temp = format!("seedext{}_{}", value.0, text.fresh_tag());
            let opcode = if is_unsigned(ty) {
                crate::ir::CastOp::ZExt
            } else {
                crate::ir::CastOp::SExt
            };
            text.assign(
                temp.clone(),
                crate::ir::LlvmInst::cast(
                    opcode,
                    llvm_ty,
                    crate::ir::LlvmOperand::reg(format!("v{}", value.0)),
                    LlvmType::I64,
                ),
            );
            crate::ir::LlvmOperand::reg(&temp)
        }
    }
}

pub(crate) fn coerce_return_operand(
    text: &mut crate::ir::LlvmModule,
    value: ValueId,
    ty: &Type,
) -> crate::ir::LlvmOperand {
    match llvm_type(ty).expect("validated return LLVM type") {
        LlvmType::I32 => crate::ir::LlvmOperand::reg(format!("v{}", value.0)),
        LlvmType::I8 | LlvmType::I16 => {
            let opcode = if is_unsigned(ty) {
                crate::ir::CastOp::ZExt
            } else {
                crate::ir::CastOp::SExt
            };
            let temp = format!("ret{}_{}", value.0, text.fresh_tag());
            let llvm_ty = llvm_type(ty).expect("validated integer return type");
            text.assign(
                temp.clone(),
                crate::ir::LlvmInst::cast(
                    opcode,
                    llvm_ty,
                    crate::ir::LlvmOperand::reg(format!("v{}", value.0)),
                    LlvmType::I32,
                ),
            );
            crate::ir::LlvmOperand::reg(&temp)
        }
        LlvmType::I64 => {
            let temp = format!("ret{}_{}", value.0, text.fresh_tag());
            text.assign(
                temp.clone(),
                crate::ir::LlvmInst::cast(
                    crate::ir::CastOp::Trunc,
                    LlvmType::I64,
                    crate::ir::LlvmOperand::reg(format!("v{}", value.0)),
                    LlvmType::I32,
                ),
            );
            crate::ir::LlvmOperand::reg(&temp)
        }
        layout if layout == crate::layout::handle_result_ty() => {
            let temp = format!("ret{}_{}", value.0, text.fresh_tag());
            let union_ty = LlvmType::struct_of([LlvmType::I1, LlvmType::Ptr, LlvmType::I64]);
            text.assign(
                format!("{temp}flag"),
                crate::ir::LlvmInst::extract(
                    union_ty,
                    crate::ir::LlvmOperand::reg(format!("v{}", value.0)),
                    0,
                ),
            );
            text.assign(
                temp.clone(),
                crate::ir::LlvmInst::cast(
                    crate::ir::CastOp::ZExt,
                    LlvmType::I1,
                    crate::ir::LlvmOperand::reg(format!("{temp}flag")),
                    LlvmType::I32,
                ),
            );
            crate::ir::LlvmOperand::reg(&temp)
        }
        _ => unreachable!("validated return type"),
    }
}

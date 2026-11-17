// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Argument and result marshaling for a native call.

use super::{IntegerType, LoweringAnalysis, Type, ValueId};
use crate::helpers::extend_to_i64;
use crate::ir::{CastOp, InstSink as _, LlvmInst as I, LlvmOperand as O, LlvmType as T};
use crate::layout::{handle_result_ty, llvm_type};

pub(crate) fn assign_integer_result(
    text: &mut crate::ir::LlvmModule,
    dest: u32,
    call: I,
    destination: ValueId,
    analysis: &LoweringAnalysis<'_>,
) {
    if analysis.values.get(&destination).and_then(llvm_type) == Some(T::I32) {
        let wide = format!("nbwide{dest}");
        text.assign(&wide, call);
        text.assign(
            format!("v{dest}"),
            I::cast(CastOp::Trunc, T::I64, O::reg(wide), T::I32),
        );
    } else {
        text.assign(format!("v{dest}"), call);
    }
}

pub(crate) fn extract_handle(
    text: &mut crate::ir::LlvmModule,
    dest: u32,
    tag: &str,
    val_id: ValueId,
    analysis: &LoweringAnalysis<'_>,
) -> O {
    let reg_name = format!("nbh{dest}_{tag}");
    let own = O::reg(format!("v{}", val_id.0));
    let inst = if matches!(analysis.values.get(&val_id), Some(Type::Alternative(_)))
        || analysis.values.get(&val_id).and_then(llvm_type) == Some(handle_result_ty())
    {
        I::extract(handle_result_ty(), own, 2)
    } else if analysis.values.get(&val_id).and_then(llvm_type) == Some(T::I64) {
        return own;
    } else {
        I::cast(CastOp::PtrToInt, T::Ptr, own, T::I64)
    };
    text.assign(&reg_name, inst);
    O::reg(reg_name)
}

pub(crate) fn extract_int32(
    text: &mut crate::ir::LlvmModule,
    dest: u32,
    idx: usize,
    val_id: ValueId,
    analysis: &LoweringAnalysis<'_>,
) -> O {
    let own = O::reg(format!("v{}", val_id.0));
    let ty = analysis.values.get(&val_id);
    if ty.and_then(llvm_type) == Some(T::I32) {
        own
    } else {
        let reg = format!("nbi32_{dest}_{idx}");
        text.assign(&reg, I::cast(CastOp::Trunc, T::I64, own, T::I32));
        O::reg(reg)
    }
}

pub(crate) fn extract_int64(
    text: &mut crate::ir::LlvmModule,
    val_id: ValueId,
    analysis: &LoweringAnalysis<'_>,
) -> O {
    let ty = analysis
        .values
        .get(&val_id)
        .unwrap_or(&Type::Integer(IntegerType::Int64));
    extend_to_i64(text, val_id, ty)
}

pub(crate) fn extract_address_ptr(
    text: &mut crate::ir::LlvmModule,
    dest: u32,
    idx: usize,
    val_id: ValueId,
    analysis: &LoweringAnalysis<'_>,
) -> O {
    let ty = analysis.values.get(&val_id).and_then(llvm_type);
    if ty == Some(handle_result_ty())
        || matches!(
            analysis.values.get(&val_id),
            Some(Type::Alternative(_) | Type::Named(_) | Type::ImportedNamed { .. })
        )
    {
        let reg = format!("nbaddrpay{dest}_{idx}");
        text.assign(
            &reg,
            I::extract(handle_result_ty(), O::reg(format!("v{}", val_id.0)), 1),
        );
        O::reg(reg)
    } else {
        O::reg(format!("v{}", val_id.0))
    }
}

pub(crate) fn extract_endpoint_parts(
    text: &mut crate::ir::LlvmModule,
    dest: u32,
    idx: usize,
    val_id: ValueId,
    analysis: &LoweringAnalysis<'_>,
) -> (O, O) {
    let ty = analysis
        .values
        .get(&val_id)
        .and_then(llvm_type)
        .unwrap_or_else(crate::layout::vector_ty);
    let first = usize::from(ty != crate::layout::vector_ty());
    let address = format!("nbepaddr{dest}_{idx}");
    let port = format!("nbepport{dest}_{idx}");
    text.assign(
        address.clone(),
        I::extract(ty.clone(), O::reg(format!("v{}", val_id.0)), first),
    );
    text.assign(
        port.clone(),
        I::extract(ty, O::reg(format!("v{}", val_id.0)), first + 1),
    );
    (O::reg(address), O::reg(port))
}

pub(crate) fn extract_cidr_parts(
    text: &mut crate::ir::LlvmModule,
    dest: u32,
    idx: usize,
    val_id: ValueId,
) -> (O, O) {
    let temp_ptr = format!("nbcidrp{dest}_{idx}");
    text.assign(
        temp_ptr.clone(),
        I::extract(handle_result_ty(), O::reg(format!("v{}", val_id.0)), 1),
    );
    let temp_pfx64 = format!("nbcidrpfx64{dest}_{idx}");
    text.assign(
        temp_pfx64.clone(),
        I::extract(handle_result_ty(), O::reg(format!("v{}", val_id.0)), 2),
    );
    let temp_pfx32 = format!("nbcidrpfx32{dest}_{idx}");
    text.assign(
        temp_pfx32.clone(),
        I::cast(CastOp::Trunc, T::I64, O::reg(temp_pfx64), T::I32),
    );
    (O::reg(temp_ptr), O::reg(temp_pfx32))
}

pub(crate) fn extract_bytes_parts(
    text: &mut crate::ir::LlvmModule,
    dest: u32,
    idx: usize,
    val_id: ValueId,
    analysis: &LoweringAnalysis<'_>,
) -> (O, O) {
    let ty = analysis
        .values
        .get(&val_id)
        .and_then(llvm_type)
        .unwrap_or_else(crate::layout::vector_ty);
    let ptr_reg = format!("nbbytesptr{dest}_{idx}");
    let len_reg = format!("nbbyteslen{dest}_{idx}");
    text.assign(
        ptr_reg.clone(),
        I::extract(ty.clone(), O::reg(format!("v{}", val_id.0)), 0),
    );
    text.assign(
        len_reg.clone(),
        I::extract(ty, O::reg(format!("v{}", val_id.0)), 1),
    );
    (O::reg(ptr_reg), O::reg(len_reg))
}

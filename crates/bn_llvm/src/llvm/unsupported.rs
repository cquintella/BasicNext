// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! What the backend does not support, as the diagnostics name it.

#![allow(clippy::wildcard_imports)]
use super::*;

pub(crate) fn unsupported_call_detail(module: &Module, name: &str) -> String {
    if let Some(provider) = provider_name(module, name) {
        if let Some((_, member)) = name.strip_prefix('#').and_then(|r| r.split_once('.')) {
            return bn_catalog::fill(
                "llvm",
                "call.provider_member.unsupported",
                &[("provider", &provider), ("member", &member)],
            );
        }
        return format!("{provider} calls");
    }
    if name.starts_with(HOST_PREFIX) {
        return format!("unsupported HOST call {name}");
    }
    bn_catalog::fill("llvm", "call.user_function.unsupported", &[("name", &name)])
}

pub(crate) fn provider_name<'a>(module: &'a Module, name: &str) -> Option<&'a str> {
    let module_id = name
        .strip_prefix('#')
        .and_then(|rest| rest.split('.').next())
        .and_then(|digits| digits.parse::<u32>().ok())?;
    module
        .standard_library_of(bn_ir::ModuleId(module_id))
        .or(Some("library"))
}

pub(crate) fn unsupported_instruction(
    module: &Module,
    function: &Function,
    instruction: &Instruction,
    detail: &str,
) -> LoweringError {
    let span = instruction.span();
    let source_name = module.source_name.as_deref().unwrap_or("<unknown source>");
    let id = if detail.starts_with("unsupported HOST") {
        bn_diag::DiagId::TARGET_UNSUPPORTED_HOST
    } else if matches!(
        instruction,
        Instruction::Vector { .. }
            | Instruction::Default { .. }
            | Instruction::Allocate { .. }
            | Instruction::Index { .. }
            | Instruction::SetIndex { .. }
    ) {
        bn_diag::DiagId::TARGET_UNSUPPORTED_TYPE
    } else {
        bn_diag::DiagId::TARGET_UNSUPPORTED_OP
    };
    let detail = bn_catalog::fill(
        "llvm",
        "instruction.unsupported",
        &[
            ("source", &source_name),
            ("line", &span.start().line),
            ("column", &span.start().column),
            ("detail", &detail),
            ("function", &function.name),
        ],
    );
    LoweringError::at(id, detail, span)
}

pub(crate) fn instruction_name(instruction: &Instruction) -> &'static str {
    match instruction {
        Instruction::Constant { .. } => "constants",
        Instruction::Default { .. } => "defaults",
        Instruction::Phi { .. } => "Phi merges",
        Instruction::Load { .. } => "loads",
        Instruction::Retain { .. }
        | Instruction::Take { .. }
        | Instruction::TakeMember { .. }
        | Instruction::EndBinding { .. }
        | Instruction::RunAs { .. } => "explicit ownership operations",
        Instruction::Store { .. } => "stores",
        Instruction::Copy { .. } => "copies",
        Instruction::Unary { .. } => "unary operations",
        Instruction::Binary { .. } => "binary operations",
        Instruction::Cast { .. } => "casts",
        Instruction::Call { .. } => "calls",
        Instruction::DispatchSubmit { .. } | Instruction::DispatchAwait { .. } => {
            "asynchronous dispatch"
        }
        Instruction::Input { .. } => "INPUT",
        Instruction::Vector { .. } => "vectors",
        Instruction::Index { .. } => "indexing",
        Instruction::Member { .. } => "member access",
        Instruction::SetIndex { .. } => "indexed stores",
        Instruction::SetMemberIndex { .. } => "indexed member stores",
        Instruction::SetFieldIndex { .. } => "indexed field stores",
        Instruction::SetStaticIndex { .. } => "indexed static stores",
        Instruction::Length { .. } => "LEN",
        Instruction::SizeOf { .. } => "SIZEOF",
        Instruction::Print { .. } => "PRINT",
        Instruction::ClearScreen { .. } | Instruction::Beep { .. } => "console operations",
        Instruction::Allocate { .. } => "allocation",
        Instruction::Release { .. } => "release",
        Instruction::SetMember { .. } => "member stores",
        Instruction::SetField { .. } => "field stores",
        Instruction::CheckDimensions { .. } | Instruction::HoldMember { .. } => {
            bn_catalog::text("llvm", "instruction.check_dimensions")
        }
        Instruction::EnsureClass { .. } => "class initialization",
        Instruction::LoadStatic { .. } => "static loads",
        Instruction::StoreStatic { .. } => "static stores",
    }
}

pub(crate) fn unsupported_instruction_detail(instruction: &Instruction) -> String {
    match instruction {
        Instruction::Phi { ty, .. } => format!(
            "LLVM lowering for Phi with type '{}' is unavailable",
            crate::display_type(ty)
        ),
        Instruction::Vector { ty, .. } => format!(
            "LLVM lowering for vector type '{}' is unavailable",
            crate::display_type(ty)
        ),
        Instruction::Allocate { type_name, ty, .. } => format!(
            "LLVM lowering for allocation of '{type_name}' as '{}' is unavailable",
            crate::display_type(ty)
        ),
        Instruction::Index { ty, .. }
        | Instruction::SetIndex { ty, .. }
        | Instruction::SetMemberIndex { ty, .. } => format!(
            "LLVM lowering for indexed access producing '{}' is unavailable",
            crate::display_type(ty)
        ),
        Instruction::SetFieldIndex { ty, .. } => format!(
            "LLVM lowering for indexed field assignment of '{}' is unavailable",
            crate::display_type(ty)
        ),
        Instruction::SetStaticIndex { ty, .. } => format!(
            "LLVM lowering for indexed static assignment of '{}' is unavailable",
            crate::display_type(ty)
        ),
        Instruction::Default {
            ty,
            dimensions,
            dynamic_dimensions,
            ..
        } if !dimensions.is_empty() || !dynamic_dimensions.is_empty() => format!(
            "LLVM lowering for default value of '{}' with dimensions is unavailable",
            crate::display_type(ty)
        ),
        Instruction::Release { .. } => "LLVM lowering for pointer release is unavailable".into(),
        _ => instruction_name(instruction).into(),
    }
}

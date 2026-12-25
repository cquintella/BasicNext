// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Native copy and destruction witnesses for managed aggregates.

use super::super::{
    arc_ops::{Ownership, emit_ownership, holds_references},
    counted_loop, layout, sanitize_symbol, vectors,
};
use super::reg;
use crate::ir::{
    BinaryOp, ICmpCond, InstSink, LlvmFunction, LlvmInst, LlvmModule, LlvmOperand, LlvmType,
};
use bn_ir::{FieldSlot, Module};

#[path = "matrix_witness.rs"]
mod matrix_witness;

pub(crate) use crate::names::{struct_copy_witness_name, struct_destroy_witness_name};

fn element_storage_bytes(module: &Module, ty: &bn_types::Type) -> u64 {
    let (bytes, _) =
        layout::llvm_storage_layout(module, ty).expect("validated vector element layout");
    u64::from(bytes)
}

fn vector_elements_witness_name(owner: &str, slot: FieldSlot, op: Ownership) -> String {
    let action = match op {
        Ownership::Retain => "retain",
        Ownership::Release => "release",
    };
    format!(
        "__bn_{action}_vector_elements_{}_{}",
        sanitize_symbol(owner),
        slot.value()
    )
}

fn emit_vector_elements_witness(
    text: &mut LlvmModule,
    module: &Module,
    name: String,
    element: &bn_types::Type,
    count: usize,
    op: Ownership,
) {
    let mut function =
        LlvmFunction::new_definition(name, LlvmType::Void, vec![(LlvmType::Ptr, "buffer".into())]);
    function.set_linkage("private");
    text.begin_function(function);
    let mut state = crate::EmissionState::empty();
    let layout = layout::llvm_type(element).expect("validated vector element type");
    counted_loop::emit_counted_loop(text, &mut state, "elements", count, |text, state, at| {
        let index = if op == Ownership::Release {
            let last = i64::try_from(count.saturating_sub(1)).expect("vector length fits i64");
            text.assign(
                "reverse_index",
                LlvmInst::binary(
                    BinaryOp::Sub,
                    LlvmType::I64,
                    LlvmOperand::int(last),
                    at.clone(),
                ),
            );
            reg("reverse_index")
        } else {
            at.clone()
        };
        text.assign(
            "element_address",
            LlvmInst::GetElementPtr {
                inbounds: true,
                elem_ty: layout.clone(),
                ptr: reg("buffer"),
                indices: vec![(LlvmType::I64, index)],
            },
        );
        text.assign(
            "element",
            LlvmInst::load(layout.clone(), reg("element_address")),
        );
        // Use the same representation-specific ARC operation as a regular value.
        emit_ownership(text, module, op, element, &reg("element"), state);
    });
    text.emit(LlvmInst::Ret { val: None });
    text.end_function();
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum WitnessOwnership {
    Elements,
    Storage,
}

pub(crate) fn struct_copy_storage_witness_name(owner: &str) -> String {
    format!("__bn_copy_storage_{}", sanitize_symbol(owner))
}

pub(crate) fn struct_destroy_storage_witness_name(owner: &str) -> String {
    format!("__bn_destroy_storage_{}", sanitize_symbol(owner))
}

impl WitnessOwnership {
    fn copy_name(self, owner: &str) -> String {
        match self {
            Self::Elements => struct_copy_witness_name(owner),
            Self::Storage => struct_copy_storage_witness_name(owner),
        }
    }

    fn destroy_name(self, owner: &str) -> String {
        match self {
            Self::Elements => struct_destroy_witness_name(owner),
            Self::Storage => struct_destroy_storage_witness_name(owner),
        }
    }
}

fn copy_witness(module: &Module, owner: &str, ownership: WitnessOwnership) -> LlvmFunction {
    let mut function = LlvmFunction::new_definition(
        ownership.copy_name(owner),
        LlvmType::Void,
        vec![(LlvmType::Ptr, "dst".into()), (LlvmType::Ptr, "src".into())],
    );
    function.set_linkage("private");
    let mut curr_blk = function.add_block("entry");
    let bytes = layout::class_instance_bytes(module, owner);
    curr_blk.push(LlvmInst::call(
        LlvmType::Void,
        crate::runtime_abi::memmove().name,
        vec![
            (LlvmType::Ptr, reg("dst")),
            (LlvmType::Ptr, reg("src")),
            (LlvmType::I64, LlvmOperand::uint(bytes)),
            (LlvmType::I1, LlvmOperand::bool(false)),
        ],
    ));

    for field in layout::struct_managed_fields(module, owner) {
        let offset = layout::field_byte_offset(module, &field.reference).unwrap_or(0);
        let slot_val = field.reference.slot.value();
        let dst_field = format!("dst_fld_{slot_val}");
        let src_field = format!("src_fld_{slot_val}");
        curr_blk.push_assign(
            &dst_field,
            LlvmInst::GetElementPtr {
                inbounds: false,
                elem_ty: LlvmType::I8,
                ptr: reg("dst"),
                indices: vec![(LlvmType::I32, LlvmOperand::int(i64::from(offset)))],
            },
        );
        curr_blk.push_assign(
            &src_field,
            LlvmInst::GetElementPtr {
                inbounds: false,
                elem_ty: LlvmType::I8,
                ptr: reg("src"),
                indices: vec![(LlvmType::I32, LlvmOperand::int(i64::from(offset)))],
            },
        );

        match &field.ty {
            matrix if vectors::nest(matrix).is_some() => {
                let name = matrix_witness::witness_name(
                    owner,
                    field.reference.slot,
                    true,
                    ownership == WitnessOwnership::Elements,
                );
                curr_blk.push(LlvmInst::call(
                    LlvmType::Void,
                    &name,
                    vec![
                        (LlvmType::Ptr, reg(&dst_field)),
                        (LlvmType::Ptr, reg(&src_field)),
                    ],
                ));
            }
            bn_types::Type::Vector {
                element,
                dimensions,
            } => {
                let src_fat = format!("src_fat_{slot_val}");
                curr_blk.push_assign(
                    &src_fat,
                    LlvmInst::load(crate::layout::vector_ty(), reg(&src_field)),
                );
                let src_buf = format!("src_buf_{slot_val}");
                curr_blk.push_assign(
                    &src_buf,
                    LlvmInst::extract(
                        crate::layout::vector_ty(),
                        reg(&src_fat),
                        crate::layout::VECTOR_BUFFER_FIELD_INDEX,
                    ),
                );
                let src_len = format!("src_len_{slot_val}");
                curr_blk.push_assign(
                    &src_len,
                    LlvmInst::extract(
                        crate::layout::vector_ty(),
                        reg(&src_fat),
                        crate::layout::VECTOR_LENGTH_FIELD_INDEX,
                    ),
                );
                let is_null = format!("src_null_{slot_val}");
                curr_blk.push_assign(
                    &is_null,
                    LlvmInst::icmp(
                        ICmpCond::Eq,
                        LlvmType::Ptr,
                        reg(&src_buf),
                        LlvmOperand::null(),
                    ),
                );

                let copy_blk_name = format!("vec_copy_{slot_val}");
                let done_blk_name = format!("vec_done_{slot_val}");
                curr_blk.terminate(LlvmInst::CondBr {
                    cond: reg(&is_null),
                    true_dest: done_blk_name.clone(),
                    false_dest: copy_blk_name.clone(),
                });

                let copy_blk = function.add_block(&copy_blk_name);
                let count = dimensions.iter().copied().try_fold(1_u64, u64::checked_mul);
                let elem_bytes = element_storage_bytes(module, element);
                let total_bytes = count
                    .and_then(|n| n.checked_mul(elem_bytes))
                    .unwrap_or(u64::MAX);
                let loop_count = count.unwrap_or(0);
                let dst_buf = format!("dst_buf_{slot_val}");
                copy_blk.push_assign(
                    &dst_buf,
                    LlvmInst::call(
                        LlvmType::Ptr,
                        crate::runtime_abi::ALLOC_CHECKED.name,
                        vec![(LlvmType::I64, LlvmOperand::uint(total_bytes))],
                    ),
                );

                let mut finish_blk = copy_blk;
                if let Some(elem_owner) = layout::struct_owner(module, element) {
                    let loop_hdr_name = format!("vec_copy_hdr_{slot_val}");
                    let loop_body_name = format!("vec_copy_body_{slot_val}");
                    let loop_end_name = format!("vec_copy_end_{slot_val}");
                    finish_blk.terminate(LlvmInst::Br {
                        dest: loop_hdr_name.clone(),
                    });

                    let idx_reg = format!("copy_idx_{slot_val}");
                    let next_idx_reg = format!("copy_next_{slot_val}");
                    let cond_reg = format!("copy_cond_{slot_val}");
                    let hdr_blk = function.add_block(&loop_hdr_name);
                    hdr_blk.push_assign(
                        &idx_reg,
                        LlvmInst::Phi {
                            ty: LlvmType::I64,
                            incoming: vec![
                                (LlvmOperand::int(0), copy_blk_name),
                                (reg(&next_idx_reg), loop_body_name.clone()),
                            ],
                        },
                    );
                    hdr_blk.push_assign(
                        &cond_reg,
                        LlvmInst::icmp(
                            ICmpCond::Ult,
                            LlvmType::I64,
                            reg(&idx_reg),
                            LlvmOperand::uint(loop_count),
                        ),
                    );
                    hdr_blk.terminate(LlvmInst::CondBr {
                        cond: reg(&cond_reg),
                        true_dest: loop_body_name.clone(),
                        false_dest: loop_end_name.clone(),
                    });

                    let body_blk = function.add_block(&loop_body_name);
                    let off_reg = format!("copy_off_{slot_val}");
                    let dst_elem = format!("dst_elem_{slot_val}");
                    let src_elem = format!("src_elem_{slot_val}");
                    body_blk.push_assign(
                        &off_reg,
                        LlvmInst::binary(
                            BinaryOp::Mul,
                            LlvmType::I64,
                            reg(&idx_reg),
                            LlvmOperand::uint(elem_bytes),
                        ),
                    );
                    body_blk.push_assign(
                        &dst_elem,
                        LlvmInst::GetElementPtr {
                            inbounds: false,
                            elem_ty: LlvmType::I8,
                            ptr: reg(&dst_buf),
                            indices: vec![(LlvmType::I64, reg(&off_reg))],
                        },
                    );
                    body_blk.push_assign(
                        &src_elem,
                        LlvmInst::GetElementPtr {
                            inbounds: false,
                            elem_ty: LlvmType::I8,
                            ptr: reg(&src_buf),
                            indices: vec![(LlvmType::I64, reg(&off_reg))],
                        },
                    );
                    body_blk.push(LlvmInst::call(
                        LlvmType::Void,
                        &ownership.copy_name(&elem_owner),
                        vec![
                            (LlvmType::Ptr, reg(&dst_elem)),
                            (LlvmType::Ptr, reg(&src_elem)),
                        ],
                    ));
                    body_blk.push_assign(
                        &next_idx_reg,
                        LlvmInst::binary(
                            BinaryOp::Add,
                            LlvmType::I64,
                            reg(&idx_reg),
                            LlvmOperand::int(1),
                        ),
                    );
                    body_blk.terminate(LlvmInst::Br {
                        dest: loop_hdr_name,
                    });

                    finish_blk = function.add_block(loop_end_name);
                } else {
                    finish_blk.push(LlvmInst::call(
                        LlvmType::Void,
                        crate::runtime_abi::memmove().name,
                        vec![
                            (LlvmType::Ptr, reg(&dst_buf)),
                            (LlvmType::Ptr, reg(&src_buf)),
                            (LlvmType::I64, LlvmOperand::uint(total_bytes)),
                            (LlvmType::I1, LlvmOperand::bool(false)),
                        ],
                    ));
                    if ownership == WitnessOwnership::Elements && holds_references(module, element)
                    {
                        finish_blk.push(LlvmInst::call(
                            LlvmType::Void,
                            &vector_elements_witness_name(
                                owner,
                                field.reference.slot,
                                Ownership::Retain,
                            ),
                            vec![(LlvmType::Ptr, reg(&dst_buf))],
                        ));
                    }
                }
                let copy_blk = finish_blk;

                let new_fat0 = format!("new_fat0_{slot_val}");
                copy_blk.push_assign(
                    &new_fat0,
                    LlvmInst::insert(
                        crate::layout::vector_ty(),
                        LlvmOperand::undef(),
                        LlvmType::Ptr,
                        reg(&dst_buf),
                        crate::layout::VECTOR_BUFFER_FIELD_INDEX,
                    ),
                );
                let new_fat = format!("new_fat_{slot_val}");
                copy_blk.push_assign(
                    &new_fat,
                    LlvmInst::insert(
                        crate::layout::vector_ty(),
                        reg(&new_fat0),
                        LlvmType::I32,
                        reg(&src_len),
                        crate::layout::VECTOR_LENGTH_FIELD_INDEX,
                    ),
                );
                copy_blk.push(LlvmInst::store(
                    crate::layout::vector_ty(),
                    reg(&new_fat),
                    reg(&dst_field),
                ));
                copy_blk.terminate(LlvmInst::Br {
                    dest: done_blk_name.clone(),
                });

                curr_blk = function.add_block(done_blk_name);
            }
            nested if layout::struct_owner(module, nested).is_some() => {
                let nested_owner = layout::struct_owner(module, nested).expect("owner");
                curr_blk.push(LlvmInst::call(
                    LlvmType::Void,
                    &ownership.copy_name(&nested_owner),
                    vec![
                        (LlvmType::Ptr, reg(&dst_field)),
                        (LlvmType::Ptr, reg(&src_field)),
                    ],
                ));
            }
            _ => {}
        }
    }

    curr_blk.terminate(LlvmInst::Ret { val: None });
    function
}

fn destroy_witness(module: &Module, owner: &str, ownership: WitnessOwnership) -> LlvmFunction {
    let mut function = LlvmFunction::new_definition(
        ownership.destroy_name(owner),
        LlvmType::Void,
        vec![(LlvmType::Ptr, "ptr".into())],
    );
    function.set_linkage("private");
    let entry = function.add_block("entry");
    entry.push_assign(
        "is_null",
        LlvmInst::icmp(ICmpCond::Eq, LlvmType::Ptr, reg("ptr"), LlvmOperand::null()),
    );
    entry.terminate(LlvmInst::CondBr {
        cond: reg("is_null"),
        true_dest: "ret".into(),
        false_dest: "live".into(),
    });

    let mut curr_blk = function.add_block("live");
    let mut managed_fields = layout::struct_managed_fields(module, owner);
    managed_fields.reverse();

    for field in managed_fields {
        let offset = layout::field_byte_offset(module, &field.reference).unwrap_or(0);
        let slot_val = field.reference.slot.value();
        let field_ptr = format!("fld_ptr_{slot_val}");
        curr_blk.push_assign(
            &field_ptr,
            LlvmInst::GetElementPtr {
                inbounds: false,
                elem_ty: LlvmType::I8,
                ptr: reg("ptr"),
                indices: vec![(LlvmType::I32, LlvmOperand::int(i64::from(offset)))],
            },
        );

        match &field.ty {
            matrix if vectors::nest(matrix).is_some() => {
                let name = matrix_witness::witness_name(
                    owner,
                    field.reference.slot,
                    false,
                    ownership == WitnessOwnership::Elements,
                );
                curr_blk.push(LlvmInst::call(
                    LlvmType::Void,
                    &name,
                    vec![(LlvmType::Ptr, reg(&field_ptr))],
                ));
            }
            bn_types::Type::Vector {
                element,
                dimensions,
            } => {
                let fat = format!("vec_fat_{slot_val}");
                curr_blk.push_assign(
                    &fat,
                    LlvmInst::load(crate::layout::vector_ty(), reg(&field_ptr)),
                );
                let buf = format!("vec_buf_{slot_val}");
                curr_blk.push_assign(
                    &buf,
                    LlvmInst::extract(
                        crate::layout::vector_ty(),
                        reg(&fat),
                        crate::layout::VECTOR_BUFFER_FIELD_INDEX,
                    ),
                );
                let buf_null = format!("buf_null_{slot_val}");
                curr_blk.push_assign(
                    &buf_null,
                    LlvmInst::icmp(ICmpCond::Eq, LlvmType::Ptr, reg(&buf), LlvmOperand::null()),
                );

                let free_blk_name = format!("free_{slot_val}");
                let done_blk_name = format!("done_{slot_val}");
                curr_blk.terminate(LlvmInst::CondBr {
                    cond: reg(&buf_null),
                    true_dest: done_blk_name.clone(),
                    false_dest: free_blk_name.clone(),
                });

                let free_blk = function.add_block(&free_blk_name);
                let loop_count = dimensions
                    .iter()
                    .copied()
                    .try_fold(1_u64, u64::checked_mul)
                    .unwrap_or(0);
                let elem_bytes = element_storage_bytes(module, element);

                let mut finish_blk = free_blk;
                if let Some(elem_owner) = layout::struct_owner(module, element) {
                    let loop_hdr_name = format!("vec_destroy_hdr_{slot_val}");
                    let loop_body_name = format!("vec_destroy_body_{slot_val}");
                    let loop_end_name = format!("vec_destroy_end_{slot_val}");
                    finish_blk.terminate(LlvmInst::Br {
                        dest: loop_hdr_name.clone(),
                    });

                    let rem_reg = format!("destroy_rem_{slot_val}");
                    let prev_reg = format!("destroy_prev_{slot_val}");
                    let cond_reg = format!("destroy_cond_{slot_val}");
                    let hdr_blk = function.add_block(&loop_hdr_name);
                    hdr_blk.push_assign(
                        &rem_reg,
                        LlvmInst::Phi {
                            ty: LlvmType::I64,
                            incoming: vec![
                                (LlvmOperand::uint(loop_count), free_blk_name),
                                (reg(&prev_reg), loop_body_name.clone()),
                            ],
                        },
                    );
                    hdr_blk.push_assign(
                        &cond_reg,
                        LlvmInst::icmp(
                            ICmpCond::Ugt,
                            LlvmType::I64,
                            reg(&rem_reg),
                            LlvmOperand::int(0),
                        ),
                    );
                    hdr_blk.terminate(LlvmInst::CondBr {
                        cond: reg(&cond_reg),
                        true_dest: loop_body_name.clone(),
                        false_dest: loop_end_name.clone(),
                    });

                    let body_blk = function.add_block(&loop_body_name);
                    let off_reg = format!("destroy_off_{slot_val}");
                    let elem_ptr = format!("elem_ptr_{slot_val}");
                    body_blk.push_assign(
                        &prev_reg,
                        LlvmInst::binary(
                            BinaryOp::Sub,
                            LlvmType::I64,
                            reg(&rem_reg),
                            LlvmOperand::int(1),
                        ),
                    );
                    body_blk.push_assign(
                        &off_reg,
                        LlvmInst::binary(
                            BinaryOp::Mul,
                            LlvmType::I64,
                            reg(&prev_reg),
                            LlvmOperand::uint(elem_bytes),
                        ),
                    );
                    body_blk.push_assign(
                        &elem_ptr,
                        LlvmInst::GetElementPtr {
                            inbounds: false,
                            elem_ty: LlvmType::I8,
                            ptr: reg(&buf),
                            indices: vec![(LlvmType::I64, reg(&off_reg))],
                        },
                    );
                    body_blk.push(LlvmInst::call(
                        LlvmType::Void,
                        &ownership.destroy_name(&elem_owner),
                        vec![(LlvmType::Ptr, reg(&elem_ptr))],
                    ));
                    body_blk.terminate(LlvmInst::Br {
                        dest: loop_hdr_name,
                    });

                    finish_blk = function.add_block(loop_end_name);
                } else if ownership == WitnessOwnership::Elements
                    && holds_references(module, element)
                {
                    finish_blk.push(LlvmInst::call(
                        LlvmType::Void,
                        &vector_elements_witness_name(
                            owner,
                            field.reference.slot,
                            Ownership::Release,
                        ),
                        vec![(LlvmType::Ptr, reg(&buf))],
                    ));
                }
                let free_blk = finish_blk;

                free_blk.push(LlvmInst::call(
                    LlvmType::Void,
                    "free",
                    vec![(LlvmType::Ptr, reg(&buf))],
                ));
                free_blk.push(LlvmInst::store(
                    crate::layout::vector_ty(),
                    LlvmOperand::zero_initializer(),
                    reg(&field_ptr),
                ));
                free_blk.terminate(LlvmInst::Br {
                    dest: done_blk_name.clone(),
                });

                curr_blk = function.add_block(done_blk_name);
            }
            nested if layout::struct_owner(module, nested).is_some() => {
                let nested_owner = layout::struct_owner(module, nested).expect("owner");
                curr_blk.push(LlvmInst::call(
                    LlvmType::Void,
                    &ownership.destroy_name(&nested_owner),
                    vec![(LlvmType::Ptr, reg(&field_ptr))],
                ));
            }
            _ => {}
        }
    }

    curr_blk.terminate(LlvmInst::Br { dest: "ret".into() });
    function
        .add_block("ret")
        .terminate(LlvmInst::Ret { val: None });
    function
}

pub(crate) fn emit_witness_glue(text: &mut crate::ir::LlvmModule, module: &Module) {
    if !layout::all_struct_owners(module).is_empty() {
        crate::ir::write_declarations(
            text,
            &[
                &crate::runtime_abi::ALLOC_CHECKED,
                &crate::runtime_abi::FREE,
                &crate::runtime_abi::MALLOC,
            ],
        );
    }
    for owner in layout::all_struct_owners(module) {
        for ownership in [WitnessOwnership::Elements, WitnessOwnership::Storage] {
            text.blank();
            text.function(copy_witness(module, &owner, ownership));
            text.blank();
            text.function(destroy_witness(module, &owner, ownership));
        }
        for field in layout::struct_managed_fields(module, &owner) {
            emit_matrix_witnesses(text, module, &owner, &field);
            if let bn_types::Type::Vector {
                element,
                dimensions,
            } = &field.ty
                && layout::struct_owner(module, element).is_none()
                && holds_references(module, element)
            {
                let count = dimensions
                    .iter()
                    .copied()
                    .try_fold(1_u64, u64::checked_mul)
                    .filter(|&n| i64::try_from(n).is_ok())
                    .and_then(|n| usize::try_from(n).ok())
                    .unwrap_or(0);
                for op in [Ownership::Retain, Ownership::Release] {
                    text.blank();
                    let name = vector_elements_witness_name(&owner, field.reference.slot, op);
                    emit_vector_elements_witness(text, module, name, element, count, op);
                }
            }
        }
    }
}

/// Whether the functions of some `STRUCT` count references with the ARC core,
/// which they do even when the program never makes the `STRUCT`. A `STRING` has
/// functions of its own.
pub(crate) fn witnesses_use_arc(module: &Module) -> bool {
    layout::all_struct_owners(module).iter().any(|owner| {
        layout::struct_managed_fields(module, owner)
            .iter()
            .any(|field| match &field.ty {
                bn_types::Type::Vector { element, .. } => {
                    **element != bn_types::Type::String
                        && layout::struct_owner(module, element).is_none()
                        && holds_references(module, element)
                }
                _ => false,
            })
    })
}

/// The four functions of a field of two or more dimensions: its copy and its
/// end, with the references of the elements and without.
fn emit_matrix_witnesses(
    text: &mut LlvmModule,
    module: &Module,
    owner: &str,
    field: &layout::LayoutField,
) {
    let (slot, bn_types::Type::Vector { element, .. }) = (field.reference.slot, &field.ty) else {
        return;
    };
    if vectors::nest(&field.ty).is_none() {
        return;
    }
    for (copy, op) in [(true, Ownership::Retain), (false, Ownership::Release)] {
        for elements in [true, false] {
            let references = (elements && holds_references(module, element))
                .then(|| vector_elements_witness_name(owner, slot, op));
            text.blank();
            let name = matrix_witness::witness_name(owner, slot, copy, elements);
            matrix_witness::emit(text, name, &field.ty, copy, references);
        }
    }
}

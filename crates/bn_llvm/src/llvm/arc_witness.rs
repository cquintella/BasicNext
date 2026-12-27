// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Native copy and destruction witnesses for managed aggregates.

use super::super::{layout, sanitize_symbol, struct_elements, vectors};
use super::reg;
use crate::ir::{ICmpCond, LlvmFunction, LlvmInst, LlvmOperand, LlvmType};
use bn_ir::Module;

#[path = "matrix_witness.rs"]
mod matrix_witness;

fn element_storage_bytes(module: &Module, ty: &bn_types::Type) -> u64 {
    let (bytes, _) =
        layout::llvm_storage_layout(module, ty).expect("validated vector element layout");
    u64::from(bytes)
}

pub(crate) fn struct_copy_storage_witness_name(owner: &str) -> String {
    format!("__bn_copy_storage_{}", sanitize_symbol(owner))
}

pub(crate) fn struct_destroy_storage_witness_name(owner: &str) -> String {
    format!("__bn_destroy_storage_{}", sanitize_symbol(owner))
}

/// Whether the storage of a vector field of type `ty` is one linked block,
/// which functions of its own copy and end (`matrix_witness`).
fn is_linked(module: &Module, ty: &bn_types::Type) -> bool {
    vectors::nest(ty).is_some() || struct_elements::elements(module, ty).is_some()
}

/// Copies the vectors inside a `STRUCT` with its bytes; no reference is counted.
fn copy_witness(module: &Module, owner: &str) -> LlvmFunction {
    let mut function = LlvmFunction::new_definition(
        struct_copy_storage_witness_name(owner),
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
            alt if crate::alternative_vectors::has_field_storage(module, alt) => {
                let value_type = crate::llvm_type(alt).expect("validated alternative field");
                let held = format!("alt_held_{slot_val}");
                curr_blk.push_assign(&held, LlvmInst::load(value_type.clone(), reg(&src_field)));
                let copied = crate::alternative_vectors::clone_field(
                    module,
                    alt,
                    reg(&held),
                    &slot_val.to_string(),
                    |name, instruction| curr_blk.push_assign(name, instruction),
                );
                curr_blk.push(LlvmInst::store(value_type, copied, reg(&dst_field)));
            }
            linked if is_linked(module, linked) => {
                let name = matrix_witness::witness_name(owner, field.reference.slot, true);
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
                let dst_buf = format!("dst_buf_{slot_val}");
                copy_blk.push_assign(
                    &dst_buf,
                    LlvmInst::call(
                        LlvmType::Ptr,
                        crate::runtime_abi::ALLOC_CHECKED.name,
                        vec![(LlvmType::I64, LlvmOperand::uint(total_bytes))],
                    ),
                );

                copy_blk.push(LlvmInst::call(
                    LlvmType::Void,
                    crate::runtime_abi::memmove().name,
                    vec![
                        (LlvmType::Ptr, reg(&dst_buf)),
                        (LlvmType::Ptr, reg(&src_buf)),
                        (LlvmType::I64, LlvmOperand::uint(total_bytes)),
                        (LlvmType::I1, LlvmOperand::bool(false)),
                    ],
                ));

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
                    &struct_copy_storage_witness_name(&nested_owner),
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

/// Frees the vectors inside a `STRUCT`; no reference is counted.
fn destroy_witness(module: &Module, owner: &str) -> LlvmFunction {
    let mut function = LlvmFunction::new_definition(
        struct_destroy_storage_witness_name(owner),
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
            alt if crate::alternative_vectors::has_field_storage(module, alt) => {
                let value_type = crate::llvm_type(alt).expect("validated alternative field");
                let held = format!("alt_held_{slot_val}");
                curr_blk.push_assign(&held, LlvmInst::load(value_type.clone(), reg(&field_ptr)));
                for free in crate::alternative_vectors::field_frees(module, alt, &reg(&held)) {
                    curr_blk.push(free);
                }
                curr_blk.push(LlvmInst::store(
                    value_type,
                    LlvmOperand::zero_initializer(),
                    reg(&field_ptr),
                ));
            }
            linked if is_linked(module, linked) => {
                let name = matrix_witness::witness_name(owner, field.reference.slot, false);
                curr_blk.push(LlvmInst::call(
                    LlvmType::Void,
                    &name,
                    vec![(LlvmType::Ptr, reg(&field_ptr))],
                ));
            }
            bn_types::Type::Vector { .. } => {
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
                    &struct_destroy_storage_witness_name(&nested_owner),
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
    crate::alternative_vectors::emit_witnesses(text, module);
    crate::alternative_structs::emit_field_witnesses(text, module);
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
        text.blank();
        text.function(copy_witness(module, &owner));
        text.blank();
        text.function(destroy_witness(module, &owner));
        crate::alternative_structs::emit_witness(text, module, &owner);
        struct_elements::emit_functions(text, module, &owner);
        for field in layout::struct_managed_fields(module, &owner) {
            if is_linked(module, &field.ty) {
                for copy in [true, false] {
                    text.blank();
                    let name = matrix_witness::witness_name(&owner, field.reference.slot, copy);
                    matrix_witness::emit(text, module, name, &field.ty, copy);
                }
            }
        }
    }
}

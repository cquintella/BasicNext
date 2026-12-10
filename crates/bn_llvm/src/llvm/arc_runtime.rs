// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! The native glue to the shared ARC core (proposal `arc-shared-core-0.6.5`):
//! small LLVM functions that read an object's core id from its header and
//! call `bn_rt`. Counting and liveness live only in `bn_rt::arc`; the rules
//! (when to retain and release) only in the validated IR; the destruction
//! sequence of each class only in its lowered `DESTRUCTOR` and `$release`.
//!
//! Header of an object or a region: `+0` the class-name constant
//! (`@.bn_cls_*`, null for a region), `+8` the core id.

use std::collections::BTreeSet;

use bn_ir::{FieldSlot, FunctionKind, Module};

use super::arc_ops::{Ownership, emit_ownership, holds_references};
use super::{llvm_function_symbol, sanitize_symbol};
use crate::ir::{
    BasicBlock, BinaryOp, ICmpCond, InstSink, LlvmFunction, LlvmInst, LlvmModule, LlvmOperand,
    LlvmType,
};
use crate::runtime_abi::{
    ARC_ADDRESS, ARC_DECLARATIONS, ARC_FINISH_DESTROY, ARC_RELEASE, ARC_RETAIN, TRAP_REPORT_FAILURE,
};

/// Byte offset of the core id in an object or region header.
pub(crate) const ID_OFFSET: i64 = crate::layout::POINTER_BYTES as i64;

/// A `STOP` outside `Start` (0.7.md, "`STOP`"): the function stores its
/// code, raises the flag, and returns; each caller's `$stopping` check reads
/// and clears the flag, releases its locals, and stops in turn.
pub(crate) const STOPPING_GLOBAL: &str = ".bn_stopping";
pub(crate) const STOP_CODE_GLOBAL: &str = ".bn_stop_code";

/// The definitions of the two `STOP` globals.
pub(crate) fn emit_stop_globals(text: &mut crate::ir::LlvmModule) {
    use crate::ir::{Linkage, LlvmGlobal};
    let private = |name: &str, ty, init| {
        LlvmGlobal::variable(name, ty, init)
            .with_linkage(Linkage::Private)
            .thread_local()
    };
    text.global(private(
        STOPPING_GLOBAL,
        LlvmType::I1,
        LlvmOperand::bool(false),
    ));
    text.global(private(
        STOP_CODE_GLOBAL,
        LlvmType::I32,
        LlvmOperand::int(0),
    ));
}

/// In a dispatch trampoline, after the task returns: a task that ran `STOP`
/// ends that task only (0.7.md, "`STOP`"). Its chain already released its
/// locals; the flag is cleared for the worker's next task and the trampoline
/// returns the `STOPPED` outcome `bn_rt_task_stopped` writes to `error`.
pub(crate) fn stop_task_check(text: &mut crate::ir::LlvmModule) {
    use crate::ir::InstSink;
    text.assign(
        "dispatch_stopping",
        LlvmInst::load(LlvmType::I1, LlvmOperand::global(STOPPING_GLOBAL)),
    );
    text.emit(LlvmInst::CondBr {
        cond: reg("dispatch_stopping"),
        true_dest: "dispatch_stopped".into(),
        false_dest: "dispatch_went_on".into(),
    });
    text.label("dispatch_stopped");
    text.assign(
        "dispatch_stop_code",
        LlvmInst::load(LlvmType::I32, LlvmOperand::global(STOP_CODE_GLOBAL)),
    );
    text.emit(LlvmInst::store(
        LlvmType::I1,
        LlvmOperand::bool(false),
        LlvmOperand::global(STOPPING_GLOBAL),
    ));
    text.assign(
        "dispatch_stop_status",
        LlvmInst::call(
            LlvmType::I32,
            crate::runtime_abi::TASK_STOPPED.name,
            vec![
                (LlvmType::Ptr, reg("error")),
                (LlvmType::I32, reg("dispatch_stop_code")),
            ],
        ),
    );
    text.emit(LlvmInst::Ret {
        val: Some((LlvmType::I32, reg("dispatch_stop_status"))),
    });
    text.label("dispatch_went_on");
}

/// Glue entry points the emitted code calls (each takes the header base).
pub(crate) const RETAIN: &str = "bn_arc_retain";
pub(crate) const RELEASE: &str = "bn_arc_release";
pub(crate) const WEAK_ID: &str = "bn_arc_weak_id";
pub(crate) use crate::weak_ref::WEAK_READ;
const DESTROY: &str = "bn_arc_destroy";

fn reg(name: &str) -> LlvmOperand {
    LlvmOperand::reg(name)
}

/// `%id = load i64` from the header of `%object`.
fn load_id(block: &mut BasicBlock) {
    block.push_assign(
        "idptr",
        LlvmInst::GetElementPtr {
            inbounds: false,
            elem_ty: LlvmType::I8,
            ptr: reg("object"),
            indices: vec![(LlvmType::I64, LlvmOperand::int(ID_OFFSET))],
        },
    );
    block.push_assign("id", LlvmInst::load(LlvmType::I64, reg("idptr")));
}

/// A function of `%object` that returns at once for null and otherwise runs
/// `body` with `%id` loaded.
fn on_object(name: &str, body: impl FnOnce(&mut LlvmFunction)) -> LlvmFunction {
    // `line` and `column`: the source position, for `BN_ARC_TRACE`.
    let mut function = LlvmFunction::new_definition(
        name,
        LlvmType::Void,
        vec![
            (LlvmType::Ptr, "object".into()),
            (LlvmType::I32, "line".into()),
            (LlvmType::I32, "column".into()),
        ],
    );
    function.set_linkage("private");
    let entry = function.add_block("entry");
    entry.push_assign(
        "null",
        LlvmInst::icmp(
            ICmpCond::Eq,
            LlvmType::Ptr,
            reg("object"),
            LlvmOperand::null(),
        ),
    );
    entry.terminate(LlvmInst::CondBr {
        cond: reg("null"),
        true_dest: "done".into(),
        false_dest: "live".into(),
    });
    load_id(function.add_block("live"));
    body(&mut function);
    function
        .add_block("done")
        .terminate(LlvmInst::Ret { val: None });
    function
}

/// Ends the program after a broken ARC invariant the core recorded (the
/// validated IR never causes one).
fn invariant_block(function: &mut LlvmFunction) {
    let failed = function.add_block("failed");
    failed.push(TRAP_REPORT_FAILURE.call([LlvmOperand::null()]));
    failed.push(LlvmInst::call(
        LlvmType::Void,
        "exit",
        vec![(LlvmType::I32, LlvmOperand::int(1))],
    ));
    failed.terminate(LlvmInst::Unreachable);
}

/// Branches to `failed` when the core call in `%status` returned `-1`.
fn check_status(block: &mut BasicBlock, next: &str) {
    block.push_assign(
        "broken",
        LlvmInst::icmp(
            ICmpCond::Slt,
            LlvmType::I32,
            reg("status"),
            LlvmOperand::int(0),
        ),
    );
    block.terminate(LlvmInst::CondBr {
        cond: reg("broken"),
        true_dest: "failed".into(),
        false_dest: next.into(),
    });
}

fn retain() -> LlvmFunction {
    let mut function = on_object(RETAIN, |function| {
        let live = function.current_block_mut().expect("live block");
        live.push_assign(
            "status",
            ARC_RETAIN.call([reg("id"), reg("line"), reg("column")]),
        );
        check_status(live, "done");
    });
    invariant_block(&mut function);
    function
}

fn release() -> LlvmFunction {
    let mut function = on_object(RELEASE, |function| {
        let live = function.current_block_mut().expect("live block");
        live.push_assign(
            "status",
            ARC_RELEASE.call([reg("id"), reg("line"), reg("column")]),
        );
        check_status(live, "counted");
        let counted = function.add_block("counted");
        counted.push_assign(
            "last",
            LlvmInst::icmp(
                ICmpCond::Eq,
                LlvmType::I32,
                reg("status"),
                LlvmOperand::int(1),
            ),
        );
        counted.terminate(LlvmInst::CondBr {
            cond: reg("last"),
            true_dest: "destroy".into(),
            false_dest: "done".into(),
        });
        let destroy = function.add_block("destroy");
        destroy.push(LlvmInst::call(
            LlvmType::Void,
            DESTROY,
            vec![(LlvmType::Ptr, reg("object"))],
        ));
        destroy.terminate(LlvmInst::Br {
            dest: "done".into(),
        });
    });
    invariant_block(&mut function);
    function
}

/// The classes whose objects have a destruction of their own: those `NEW`
/// creates that have a field release.
pub(crate) fn destroyed_classes<'a>(
    module: &'a Module,
    allocated: &BTreeSet<String>,
) -> BTreeSet<&'a str> {
    module
        .functions
        .iter()
        .filter(|function| function.kind == FunctionKind::ReleaseFields)
        .filter_map(|function| function.owner.as_deref())
        .filter(|owner| allocated.contains(*owner))
        .collect()
}

/// The destruction of one class, slot 0 of its table (`vtables`).
pub(crate) fn drop_symbol(class: &str) -> String {
    format!("bn_arc_drop_{}", sanitize_symbol(class))
}

/// The destruction of an object of `class`: its `DESTRUCTOR`, then its
/// `$release`, then heap vector buffers in the class and its inline fields.
fn drop_function(module: &Module, class: &str) -> LlvmFunction {
    let mut function = LlvmFunction::new_definition(
        drop_symbol(class),
        LlvmType::Void,
        vec![(LlvmType::Ptr, "object".into())],
    );
    function.set_linkage("private");
    let run = function.add_block("entry");
    for kind in [FunctionKind::Destructor, FunctionKind::ReleaseFields] {
        if let Some(callee) = module.function_of_kind(kind, class) {
            run.push(LlvmInst::call(
                LlvmType::Void,
                &llvm_function_symbol(&callee.name),
                vec![(LlvmType::Ptr, reg("object"))],
            ));
        }
    }
    for (v_idx, offset) in super::layout::vector_field_offsets(module, class)
        .into_iter()
        .enumerate()
    {
        let fptr = format!("vfield_ptr_{v_idx}");
        let fval = format!("vfield_val_{v_idx}");
        let fbuf = format!("vfield_buf_{v_idx}");
        run.push_assign(
            &fptr,
            LlvmInst::GetElementPtr {
                inbounds: false,
                elem_ty: LlvmType::I8,
                ptr: reg("object"),
                indices: vec![(LlvmType::I64, LlvmOperand::uint(offset))],
            },
        );
        run.push_assign(
            &fval,
            LlvmInst::load(crate::layout::vector_ty(), reg(&fptr)),
        );
        run.push_assign(
            &fbuf,
            LlvmInst::extract(
                crate::layout::vector_ty(),
                reg(&fval),
                crate::layout::VECTOR_BUFFER_FIELD_INDEX,
            ),
        );
        run.push(LlvmInst::call(
            LlvmType::Void,
            "free",
            vec![(LlvmType::Ptr, reg(&fbuf))],
        ));
    }
    run.terminate(LlvmInst::Ret { val: None });
    function
}

/// The destruction of an object whose last strong reference is gone,
/// selected by the class in its header (the dynamic class, so a derived
/// object held as its base runs the derived chain): slot 0 of the class
/// table, one indexed load (`vtables`); then the core frees the id and the
/// memory is freed. A region (null class) and a class without a
/// destruction of its own (a null slot) have none.
fn destroy() -> LlvmFunction {
    let mut function = LlvmFunction::new_definition(
        DESTROY,
        LlvmType::Void,
        vec![(LlvmType::Ptr, "object".into())],
    );
    function.set_linkage("private");
    let entry = function.add_block("entry");
    entry.push_assign("class", LlvmInst::load(LlvmType::Ptr, reg("object")));
    entry.push_assign(
        "region",
        LlvmInst::icmp(
            ICmpCond::Eq,
            LlvmType::Ptr,
            reg("class"),
            LlvmOperand::null(),
        ),
    );
    entry.terminate(LlvmInst::CondBr {
        cond: reg("region"),
        true_dest: "free".into(),
        false_dest: "lookup".into(),
    });
    let lookup = function.add_block("lookup");
    lookup.push_assign(
        "slot",
        LlvmInst::GetElementPtr {
            inbounds: false,
            elem_ty: LlvmType::I8,
            ptr: reg("class"),
            indices: vec![(
                LlvmType::I64,
                LlvmOperand::int(super::vtables::slot_offset(super::vtables::DESTROY_SLOT)),
            )],
        },
    );
    lookup.push_assign("drop", LlvmInst::load(LlvmType::Ptr, reg("slot")));
    lookup.push_assign(
        "nodrop",
        LlvmInst::icmp(
            ICmpCond::Eq,
            LlvmType::Ptr,
            reg("drop"),
            LlvmOperand::null(),
        ),
    );
    lookup.terminate(LlvmInst::CondBr {
        cond: reg("nodrop"),
        true_dest: "free".into(),
        false_dest: "run".into(),
    });
    let run = function.add_block("run");
    run.push(LlvmInst::call_operand(
        LlvmType::Void,
        reg("drop"),
        vec![(LlvmType::Ptr, reg("object"))],
    ));
    run.terminate(LlvmInst::Br {
        dest: "free".into(),
    });
    let free = function.add_block("free");
    load_id(free);
    free.push_assign("status", ARC_FINISH_DESTROY.call([reg("id")]));
    check_status(free, "freed");
    let freed = function.add_block("freed");
    freed.push(LlvmInst::call(
        LlvmType::Void,
        "free",
        vec![(LlvmType::Ptr, reg("object"))],
    ));
    freed.terminate(LlvmInst::Ret { val: None });
    invariant_block(&mut function);
    function
}

/// What a weak binding stores for the object at `%object`: its core id, or
/// zero for null.
fn weak_id() -> LlvmFunction {
    let mut function = LlvmFunction::new_definition(
        WEAK_ID,
        LlvmType::I64,
        vec![(LlvmType::Ptr, "object".into())],
    );
    function.set_linkage("private");
    let entry = function.add_block("entry");
    entry.push_assign(
        "null",
        LlvmInst::icmp(
            ICmpCond::Eq,
            LlvmType::Ptr,
            reg("object"),
            LlvmOperand::null(),
        ),
    );
    entry.terminate(LlvmInst::CondBr {
        cond: reg("null"),
        true_dest: "none".into(),
        false_dest: "live".into(),
    });
    let live = function.add_block("live");
    load_id(live);
    live.terminate(LlvmInst::Ret {
        val: Some((LlvmType::I64, reg("id"))),
    });
    function.add_block("none").terminate(LlvmInst::Ret {
        val: Some((LlvmType::I64, LlvmOperand::int(0))),
    });
    function
}

/// What a weak binding holding `%id` reads: the object while it is alive,
/// else null.
fn weak_read() -> LlvmFunction {
    let mut function =
        LlvmFunction::new_definition(WEAK_READ, LlvmType::Ptr, vec![(LlvmType::I64, "id".into())]);
    function.set_linkage("private");
    let entry = function.add_block("entry");
    entry.push_assign("object", ARC_ADDRESS.call([reg("id")]));
    entry.terminate(LlvmInst::Ret {
        val: Some((LlvmType::Ptr, reg("object"))),
    });
    function
}

pub(crate) use crate::names::{struct_copy_witness_name, struct_destroy_witness_name};

fn element_storage_bytes(module: &Module, ty: &bn_types::Type) -> u64 {
    let (bytes, _) =
        super::layout::llvm_storage_layout(module, ty).expect("validated vector element layout");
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
    let layout = super::layout::llvm_type(element).expect("validated vector element type");
    super::counted_loop::emit_counted_loop(
        text,
        &mut state,
        "elements",
        count,
        |text, state, at| {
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
        },
    );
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
    let bytes = super::layout::class_instance_bytes(module, owner);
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

    for field in super::layout::struct_managed_fields(module, owner) {
        let offset = super::layout::field_byte_offset(module, &field.reference).unwrap_or(0);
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
                if let Some(elem_owner) = super::layout::struct_owner(module, element) {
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
            nested if super::layout::struct_owner(module, nested).is_some() => {
                let nested_owner = super::layout::struct_owner(module, nested).expect("owner");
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
    let mut managed_fields = super::layout::struct_managed_fields(module, owner);
    managed_fields.reverse();

    for field in managed_fields {
        let offset = super::layout::field_byte_offset(module, &field.reference).unwrap_or(0);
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
                if let Some(elem_owner) = super::layout::struct_owner(module, element) {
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
            nested if super::layout::struct_owner(module, nested).is_some() => {
                let nested_owner = super::layout::struct_owner(module, nested).expect("owner");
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

/// The ARC glue of a module whose objects and regions use the core;
/// `allocated` names the classes `NEW` creates (their class constants are
/// defined by the preamble).
pub(crate) fn emit_glue(
    text: &mut crate::ir::LlvmModule,
    module: &Module,
    allocated: &BTreeSet<String>,
) {
    crate::ir::write_declarations(text, ARC_DECLARATIONS);
    for function in [retain(), release(), destroy(), weak_id(), weak_read()] {
        text.blank();
        text.function(function);
    }
    for class in destroyed_classes(module, allocated) {
        text.blank();
        text.function(drop_function(module, class));
    }
    emit_witness_glue(text, module);
}

pub(crate) fn emit_witness_glue(text: &mut crate::ir::LlvmModule, module: &Module) {
    if !super::layout::all_struct_owners(module).is_empty() {
        crate::ir::write_declarations(
            text,
            &[
                &crate::runtime_abi::ALLOC_CHECKED,
                &crate::runtime_abi::FREE,
                &crate::runtime_abi::MALLOC,
            ],
        );
    }
    for owner in super::layout::all_struct_owners(module) {
        for ownership in [WitnessOwnership::Elements, WitnessOwnership::Storage] {
            text.blank();
            text.function(copy_witness(module, &owner, ownership));
            text.blank();
            text.function(destroy_witness(module, &owner, ownership));
        }
        for field in super::layout::struct_managed_fields(module, &owner) {
            if let bn_types::Type::Vector {
                element,
                dimensions,
            } = &field.ty
                && super::layout::struct_owner(module, element).is_none()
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

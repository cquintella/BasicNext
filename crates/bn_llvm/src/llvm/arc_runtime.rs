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
//! (`@.bn_cls_*`; null for a region of numbers), `+8` the core id.

use std::collections::BTreeSet;

use bn_ir::{FunctionKind, Module};

use super::{llvm_function_symbol, sanitize_symbol};
use crate::ir::{BasicBlock, ICmpCond, LlvmFunction, LlvmInst, LlvmOperand, LlvmType};
use crate::runtime_abi::{
    ARC_ADDRESS, ARC_DECLARATIONS, ARC_FINISH_DESTROY, ARC_RELEASE, ARC_RETAIN, RELEASE_CLOSE,
    RELEASE_DRAIN, RELEASE_OPEN, TRAP_REPORT_FAILURE,
};

/// Byte offset of the core id in an object or region header.
pub(crate) const ID_OFFSET: i64 = crate::layout::POINTER_BYTES as i64;

/// A `STOP` outside `Start` (0.7.md, "`STOP`"): the function stores its
/// code, raises the flag, and returns; each caller's `$stopping` check reads
/// and clears the flag, releases its locals, and stops in turn.
pub(crate) const STOPPING_GLOBAL: &str = ".bn_stopping";
pub(crate) const STOP_CODE_GLOBAL: &str = ".bn_stop_code";
/// A run-time diagnostic that ends one task or callback only (0.7.md,
/// "Isolation and conformance") takes the way of a `STOP` out of the run. This
/// flag tells the two apart: while it is up, no `DESTRUCTOR` runs. The
/// trampoline of the run clears it.
pub(crate) const FAILING_GLOBAL: &str = ".bn_failing";

/// How a module's functions leave early.
#[derive(Clone, Copy, Debug)]
pub(crate) struct EarlyExits {
    /// Some function may `STOP` outside `Start`, or leave as one does.
    pub(crate) stops: bool,
    /// The module has a run a diagnostic ends alone: a task or a callback.
    pub(crate) contains: bool,
}

/// The definitions of the globals `exits` needs.
pub(crate) fn emit_stop_globals(text: &mut crate::ir::LlvmModule, exits: EarlyExits) {
    use crate::ir::{Linkage, LlvmGlobal};
    let private = |name: &str, ty, init| {
        LlvmGlobal::variable(name, ty, init)
            .with_linkage(Linkage::Private)
            .thread_local()
    };
    if exits.contains {
        text.global(private(
            FAILING_GLOBAL,
            LlvmType::I1,
            LlvmOperand::bool(false),
        ));
    }
    if !exits.stops {
        return;
    }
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
pub(crate) fn stop_task_check(
    text: &mut crate::ir::LlvmModule,
    leave: &dyn Fn(&mut crate::ir::LlvmModule),
) {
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
    leave(text);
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
/// What a destruction returns when none of its releases waits.
pub(crate) const NONE_WAITS: i64 = -1;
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

/// The name `release` gives the position its queued releases start at.
const WAITS_FROM: &str = "from";
/// The parameter with the location of the release.
const SITE: &str = "site";

/// `void bn_arc_release(ptr object, i32 line, i32 column, ptr site)`. `sited`: the
/// program has a `DESTRUCTOR`, whose guarded entry reads `site`; those that run
/// from the queue read it too, for this release started them.
fn release(sited: bool) -> LlvmFunction {
    use super::frame_guard::{RELEASE_SITE, set_entry_site, set_site};
    let mut function = on_object(RELEASE, |function| {
        function.params.push((LlvmType::Ptr, SITE.into()));
        count_release(function);
        let destroy = function.add_block("destroy");
        if sited {
            destroy.push(set_entry_site(reg(SITE)));
        }
        destroy.push_assign(WAITS_FROM, call_destroy());
        if !sited {
            drain_waiting(function, "done");
            return;
        }
        destroy.push(set_entry_site(LlvmOperand::null()));
        drain_around(
            function,
            "done",
            |drain| {
                let outer = LlvmInst::load(LlvmType::Ptr, LlvmOperand::global(RELEASE_SITE));
                drain.push_assign("outer", outer);
                drain.push(set_site(RELEASE_SITE, reg(SITE)));
            },
            |drain| drain.push(set_site(RELEASE_SITE, reg("outer"))),
        );
    });
    invariant_block(&mut function);
    function
}

/// `void symbol(ptr payload, i32 line, i32 column)`: one reference to an
/// object or a region fewer, from the release queue. What the object held
/// waits in the same queue, whose loop called this step. `sited`: as in
/// `release`.
pub(crate) fn object_step(symbol: &str, sited: bool) -> LlvmFunction {
    use super::frame_guard::{RELEASE_SITE, set_entry_site};
    let mut function = on_object(symbol, |function| {
        count_release(function);
        let destroy = function.add_block("destroy");
        if sited {
            let site = LlvmInst::load(LlvmType::Ptr, LlvmOperand::global(RELEASE_SITE));
            destroy.push_assign(SITE, site);
            destroy.push(set_entry_site(reg(SITE)));
        }
        destroy.push_assign(WAITS_FROM, call_destroy());
        if sited {
            destroy.push(set_entry_site(LlvmOperand::null()));
        }
        destroy.terminate(LlvmInst::Br {
            dest: "done".into(),
        });
    });
    invariant_block(&mut function);
    function
}

/// destroys it, and nothing it held waits.
pub(crate) fn library_step(symbol: &str) -> LlvmFunction {
    let mut function = crate::deferred_release::step_header(symbol);
    let entry = function.add_block("entry");
    entry.push_assign("id", crate::deferred_release::payload_handle());
    entry.push_assign(
        "status",
        ARC_RELEASE.call([reg("id"), reg("line"), reg("column")]),
    );
    check_status(entry, "done");
    function
        .add_block("done")
        .terminate(LlvmInst::Ret { val: None });
    invariant_block(&mut function);
    function
}

/// One reference fewer to the object `%id`: to `destroy` when it was the last.
fn count_release(function: &mut LlvmFunction) {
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
}

fn call_destroy() -> LlvmInst {
    LlvmInst::call(LlvmType::I64, DESTROY, vec![(LlvmType::Ptr, reg("object"))])
}

/// Ends the current block of `function`: releases what waits from `%from` on,
/// unless it is negative (nothing waits), and goes to `next`.
pub(crate) fn drain_waiting(function: &mut LlvmFunction, next: &str) {
    drain_around(function, next, |_| {}, |_| {});
}

/// As [`drain_waiting`], with `before` and `after` around the drain.
fn drain_around(
    function: &mut LlvmFunction,
    next: &str,
    before: impl FnOnce(&mut BasicBlock),
    after: impl FnOnce(&mut BasicBlock),
) {
    let block = function.current_block_mut().expect("open block");
    block.push_assign(
        "waits",
        LlvmInst::icmp(
            ICmpCond::Sge,
            LlvmType::I64,
            reg(WAITS_FROM),
            LlvmOperand::int(0),
        ),
    );
    block.terminate(LlvmInst::CondBr {
        cond: reg("waits"),
        true_dest: "drain".into(),
        false_dest: next.into(),
    });
    let drain = function.add_block("drain");
    before(drain);
    drain.push(RELEASE_DRAIN.call([reg(WAITS_FROM)]));
    after(drain);
    drain.terminate(LlvmInst::Br { dest: next.into() });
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

/// Runs `destructor` on `%object`, then goes to `fields`. A run a diagnostic
/// ended runs no `DESTRUCTOR`. A `STOP` already on its way is put aside for
/// the call, or the checks inside the `DESTRUCTOR` would take it as theirs.
fn call_destructor(
    function: &mut LlvmFunction,
    destructor: &str,
    library_member: Option<&LlvmOperand>,
    exits: EarlyExits,
) {
    let entry = function.add_block("entry");
    if exits.contains {
        entry.push_assign(
            "failing",
            LlvmInst::load(LlvmType::I1, LlvmOperand::global(FAILING_GLOBAL)),
        );
        entry.terminate(LlvmInst::CondBr {
            cond: reg("failing"),
            true_dest: "fields".into(),
            false_dest: "destructor".into(),
        });
    } else {
        entry.terminate(LlvmInst::Br {
            dest: "destructor".into(),
        });
    }
    let block = function.add_block("destructor");
    let flag = || LlvmOperand::global(STOPPING_GLOBAL);
    if exits.stops {
        block.push_assign("before", LlvmInst::load(LlvmType::I1, flag()));
        block.push(LlvmInst::store(
            LlvmType::I1,
            LlvmOperand::bool(false),
            flag(),
        ));
    }
    let library_destructor = crate::runtime_abi::LIBRARY_DESTRUCTOR;
    if let Some(member) = library_member.cloned() {
        block.push_assign("previous_destructor", library_destructor.call([member]));
    }
    block.push(LlvmInst::call(
        LlvmType::Void,
        destructor,
        vec![(LlvmType::Ptr, reg("object"))],
    ));
    if library_member.is_some() {
        block.push_assign(
            "restored_destructor",
            library_destructor.call([reg("previous_destructor")]),
        );
    }
    if exits.stops {
        block.push_assign("after", LlvmInst::load(LlvmType::I1, flag()));
        block.push_assign(
            "stopping",
            LlvmInst::binary(
                crate::ir::BinaryOp::Or,
                LlvmType::I1,
                reg("before"),
                reg("after"),
            ),
        );
        block.push(LlvmInst::store(LlvmType::I1, reg("stopping"), flag()));
    }
    block.terminate(LlvmInst::Br {
        dest: "fields".into(),
    });
}

/// The destruction of an object of `class`: its `DESTRUCTOR`, then its
/// `$release`, then heap vector buffers in the class and its inline fields.
/// Returns where the releases of its fields start in the release queue, or
/// `NONE_WAITS`.
fn drop_function(
    text: &mut crate::ir::LlvmModule,
    module: &Module,
    class: &str,
    exits: EarlyExits,
) -> LlvmFunction {
    let mut function = LlvmFunction::new_definition(
        drop_symbol(class),
        LlvmType::I64,
        vec![(LlvmType::Ptr, "object".into())],
    );
    function.set_linkage("private");
    if let Some(destructor) = module.function_of_kind(FunctionKind::Destructor, class) {
        let library_member = module.library_body_name(destructor).map(|member| {
            crate::ir::write_declarations(text, &[&crate::runtime_abi::LIBRARY_DESTRUCTOR]);
            let symbol = format!(".bn_destructor_{}", bn_types::text::hex(&member));
            text.global(crate::ir::LlvmGlobal::c_string(
                format!("@{symbol}"),
                member.bytes().chain(std::iter::once(0)).collect(),
                true,
            ));
            LlvmOperand::global(symbol)
        });
        call_destructor(
            &mut function,
            &super::frame_guard::symbol(&destructor.name),
            library_member.as_ref(),
            exits,
        );
    }
    let run = function.add_block("fields");
    let defers = crate::deferred_release::defers(module, class);
    if defers {
        run.push_assign("opened", RELEASE_OPEN.call([]));
    }
    if let Some(callee) = module.function_of_kind(FunctionKind::ReleaseFields, class) {
        run.push(LlvmInst::call(
            LlvmType::Void,
            &llvm_function_symbol(&callee.name),
            vec![(LlvmType::Ptr, reg("object"))],
        ));
    }
    let mut waits = LlvmOperand::int(NONE_WAITS);
    if defers {
        run.push_assign(WAITS_FROM, RELEASE_CLOSE.call([reg("opened")]));
        waits = reg(WAITS_FROM);
    }
    for (v_idx, (offset, ty)) in super::layout::vector_fields(module, class)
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
        if crate::alternative_vectors::has_field_storage(module, &ty) {
            let value_type = crate::llvm_type(&ty).expect("validated alternative field");
            run.push_assign(&fval, LlvmInst::load(value_type, reg(&fptr)));
            for free in crate::alternative_vectors::field_frees(module, &ty, &reg(&fval)) {
                run.push(free);
            }
            continue;
        }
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
        let tag = format!("vfield_{v_idx}");
        let (registers, free) = super::vectors::free_steps(module, &ty, &tag, reg(&fbuf));
        for (register, value) in registers {
            run.push_assign(&register, value);
        }
        run.push(free);
    }
    run.terminate(LlvmInst::Ret {
        val: Some((LlvmType::I64, waits)),
    });
    function
}

/// The destruction of an object whose last strong reference is gone,
/// selected by the class in its header (the dynamic class, so a derived
/// object held as its base runs the derived chain): slot 0 of the class
/// table, one indexed load (`vtables`); then the core frees the id and the
/// memory is freed. A region of numbers (null class) and a class without a
/// destruction of its own (a null slot) have none.
/// Returns what the class's destruction does, for the caller to drain.
fn destroy(string_regions: bool) -> LlvmFunction {
    let mut function = LlvmFunction::new_definition(
        DESTROY,
        LlvmType::I64,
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
    run.push_assign(
        "waiting",
        LlvmInst::call_operand(
            LlvmType::I64,
            reg("drop"),
            vec![(LlvmType::Ptr, reg("object"))],
        ),
    );
    run.terminate(LlvmInst::Br {
        dest: "free".into(),
    });
    let free = function.add_block("free");
    let none = || LlvmOperand::int(NONE_WAITS);
    free.push_assign(
        WAITS_FROM,
        LlvmInst::Phi {
            ty: LlvmType::I64,
            incoming: vec![
                (none(), "entry".into()),
                (none(), "lookup".into()),
                (reg("waiting"), "run".into()),
            ],
        },
    );
    load_id(free);
    free.push_assign("status", ARC_FINISH_DESTROY.call([reg("id")]));
    check_status(free, "freed");
    let freed = function.add_block("freed");
    let mut allocation = reg("object");
    if string_regions {
        // The allocation of a region of `STRING` starts before its header.
        let descriptor = super::region_runtime::descriptor();
        freed.push_assign(
            "texts",
            LlvmInst::icmp(ICmpCond::Eq, LlvmType::Ptr, reg("class"), descriptor),
        );
        freed.push_assign(
            "counted",
            super::region_runtime::before_header(reg("object")),
        );
        freed.push_assign(
            "allocation",
            LlvmInst::select(reg("texts"), LlvmType::Ptr, reg("counted"), reg("object")),
        );
        allocation = reg("allocation");
    }
    freed.push(LlvmInst::call(
        LlvmType::Void,
        "free",
        vec![(LlvmType::Ptr, allocation)],
    ));
    freed.terminate(LlvmInst::Ret {
        val: Some((LlvmType::I64, reg(WAITS_FROM))),
    });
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

#[path = "arc_witness.rs"]
mod arc_witness;
pub(crate) use arc_witness::{
    emit_witness_glue, struct_copy_storage_witness_name, struct_destroy_storage_witness_name,
};

/// The ARC glue of a module whose objects and regions use the core;
/// `allocated` names the classes `NEW` creates (their class constants are
/// defined by the preamble); `string_regions`, whether it makes a region of `STRING`.
pub(crate) fn emit_glue(
    text: &mut crate::ir::LlvmModule,
    module: &Module,
    allocated: &BTreeSet<String>,
    string_regions: bool,
    exits: EarlyExits,
) {
    crate::ir::write_declarations(text, ARC_DECLARATIONS);
    for function in [
        retain(),
        release(super::frame_guard::has_destructors(module)),
        destroy(string_regions),
        weak_id(),
        weak_read(),
    ] {
        text.blank();
        text.function(function);
    }
    for class in destroyed_classes(module, allocated) {
        text.blank();
        let drop = drop_function(text, module, class, exits);
        text.function(drop);
    }
    emit_witness_glue(text, module);
}

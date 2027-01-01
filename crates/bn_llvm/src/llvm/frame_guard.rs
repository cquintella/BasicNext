// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! The stack check of the functions no BN call enters (0.7.md, "Program
//! stack"): `Start`, a task, a callback, a `DESTRUCTOR`, the initialiser of a
//! class, the default of a `STRUCT` and what a `FUNCTION` value names. A BN call checks the frame of its callee
//! itself (`traps::emit_stack_check`); these are entered through a small
//! function that makes the same check before the large frame exists.

use super::arc_runtime::{FAILING_GLOBAL, STOPPING_GLOBAL};
use super::run_exits::RunEntries;
use super::{EmissionState, Function, FunctionKind, LoweringAnalysis, Module, runtime_abi};
use crate::ir::{
    ICmpCond, InstSink as _, Linkage, LlvmFunction, LlvmGlobal, LlvmInst as I, LlvmOperand as O,
    LlvmType as T,
};

/// Where the running thread enters a guarded function from: the location of the
/// call through a `FUNCTION` value, or of the statement that releases the last
/// reference to an object. Null when the function is entered from no call of
/// the program. The entry takes it, so no other entry reads it.
const ENTRY_SITE: &str = ".bn_entry_site";
/// The location of the release whose queue the running thread empties.
pub(crate) const RELEASE_SITE: &str = ".bn_release_site";

pub(crate) fn has_destructors(module: &Module) -> bool {
    (module.functions.iter()).any(|function| {
        function.kind == FunctionKind::Destructor && !module.is_library_body(function)
    })
}

pub(crate) fn set_site(slot: &str, site: O) -> I {
    I::store(T::Ptr, site, O::global(slot))
}

pub(crate) fn set_entry_site(site: O) -> I {
    set_site(ENTRY_SITE, site)
}

/// The location a release gives the `DESTRUCTOR` it runs.
pub(crate) fn release_site(state: &EmissionState) -> O {
    if state.has_destructors
        && state.library_body.is_none()
        && state.span != bn_source::Span::unknown()
    {
        crate::traps::call_site(state, "")
    } else {
        O::null()
    }
}

/// Before the call of a `FUNCTION` value: its location, or none when a library
/// makes the call.
pub(crate) fn enter_value_call(text: &mut crate::ir::LlvmModule, state: &EmissionState) {
    let site = if state.library_body.is_none() {
        crate::traps::call_site(state, "")
    } else {
        O::null()
    };
    text.emit(set_entry_site(site));
}

/// Defines the slots the emitted functions use.
pub(crate) fn define_sites(text: &mut crate::ir::LlvmModule) {
    let globals = text.referenced_globals();
    for slot in [ENTRY_SITE, RELEASE_SITE] {
        if globals.contains(slot) {
            text.global(
                LlvmGlobal::variable(slot, T::Ptr, O::null())
                    .with_linkage(Linkage::Private)
                    .thread_local(),
            );
        }
    }
}

/// Whether a call may leave its place in [`ENTRY_SITE`] for `function`, which
/// then clears it: a member of a library too, or a callback that it runs would
/// take the place for its own.
fn entered_from_a_site(function: &Function, runs: &RunEntries) -> bool {
    function.kind == FunctionKind::Destructor || runs.values.contains(&function.name)
}

/// The function to call instead of `name` where no BN call checks the stack.
pub(crate) fn symbol(name: &str) -> String {
    format!("{}.guarded", crate::names::llvm_function_symbol(name))
}

pub(crate) fn is_guarded(function: &Function, runs: &RunEntries) -> bool {
    matches!(
        function.kind,
        FunctionKind::Entry | FunctionKind::Destructor | FunctionKind::Init | FunctionKind::Default
    ) || runs.tasks.contains(&function.name)
        || runs.callbacks.contains(&function.name)
        || runs.values.contains(&function.name)
}

/// The functions a BN call of `target` may run.
pub(crate) fn entered_by(module: &Module, target: &str, dispatched: bool) -> Vec<String> {
    let overrides = (target.rsplit_once('.').filter(|_| dispatched))
        .map(|(owner, method)| bn_ir::dispatch::dispatch_targets(module, owner, method))
        .unwrap_or_default();
    std::iter::once(target)
        .chain(overrides.into_iter().map(|(_, function)| function))
        .map(crate::names::llvm_function_symbol)
        .collect()
}

/// Emits the guarded entry of `function`. `runs`: a program with a
/// task or a callback, which `STACK_OVERFLOW` ends alone.
pub(crate) fn emit(
    text: &mut crate::ir::LlvmModule,
    module: &Module,
    function: &Function,
    analysis: &LoweringAnalysis<'_>,
    policy: &crate::CompiledPolicy,
    runs: &RunEntries,
) {
    let contains_runs = !runs.is_empty();
    let entered = entered_from_a_site(function, runs);
    let sited = entered && !module.is_library_body(function);
    let is_start = function.kind == FunctionKind::Entry;
    let guard = symbol(&function.name);
    let header = if is_start {
        LlvmFunction::new_definition(guard, T::I32, crate::functions::main_parameters())
    } else {
        crate::calls::user_signature(guard, function, analysis)
    };
    let (ret, parameters) = (header.ret_ty.clone(), header.params.clone());
    text.blank();
    text.begin_function(header);
    text.label("entry");
    if is_start {
        crate::functions::emit_program_setup(text, module, policy);
    }
    if sited {
        text.assign("site", I::load(T::Ptr, O::global(ENTRY_SITE)));
    }
    if entered {
        text.emit(set_entry_site(O::null()));
    }
    let body = crate::names::llvm_function_symbol(&function.name);
    let pointer = runtime_abi::stack_pointer().name;
    text.assign("frame", I::call(T::Ptr, pointer, Vec::new()));
    text.stack_check("over", O::reg("frame"), vec![body.clone()]);
    let exhausted = I::icmp(ICmpCond::Ne, T::I32, O::reg("over"), O::int(0));
    text.assign("exhausted", exhausted);
    text.emit(I::cond_br(O::reg("exhausted"), "refused", "fits"));

    text.label("fits");
    let arguments = (parameters.into_iter())
        .filter(|_| !is_start)
        .map(|(ty, name)| (ty, O::reg(name)))
        .collect();
    let call = I::call(ret.clone(), &body, arguments);
    let result = if ret == T::Void {
        text.emit(call);
        None
    } else {
        text.assign("result", call);
        Some((ret.clone(), O::reg("result")))
    };
    text.emit(I::Ret { val: result });

    text.label("refused");
    let mut state = EmissionState::empty();
    state.span = function.span;
    state.library_body = module.library_body_name(function);
    let trap = |state: &EmissionState| {
        let facts = vec![("name", crate::traps::Fact::Text(function.name.clone()))];
        let id = bn_diag::DiagId::STACK_OVERFLOW;
        O::global(crate::traps::trap_symbol(state, id, facts).0)
    };
    let mut report = trap(&state);
    if sited {
        // The text that takes its location from the call, as in a library.
        state.library_body = Some(function.name.clone());
        let called = trap(&state);
        let has_site = I::icmp(ICmpCond::Ne, T::Ptr, O::reg("site"), O::null());
        text.assign("called", has_site);
        let chosen = I::select(O::reg("called"), T::Ptr, called, report);
        text.assign("report", chosen);
        report = O::reg("report");
        crate::ir::write_declarations(text, &[&runtime_abi::LIBRARY_CALL_SITE]);
        let enter = runtime_abi::LIBRARY_CALL_SITE.call([O::reg("site")]);
        text.assign("outer", enter);
    }
    let none = std::iter::repeat_n((T::I64, O::int(0)), 4);
    let arguments = std::iter::once((T::Ptr, report)).chain(none);
    text.emit(I::call(T::Void, "bn_rt_trap_report", arguments.collect()));
    if sited {
        let leave = runtime_abi::LIBRARY_CALL_SITE.call([O::reg("outer")]);
        text.assign("restored", leave);
    }
    if contains_runs && !is_start {
        text.assign("ended", runtime_abi::RUN_ENDED.call([]));
        let contained = I::icmp(ICmpCond::Ne, T::I32, O::reg("ended"), O::int(0));
        text.assign("contained", contained);
        text.emit(I::cond_br(O::reg("contained"), "leave", "stop"));
        text.label("leave");
        for flag in [FAILING_GLOBAL, STOPPING_GLOBAL] {
            text.emit(I::store(T::I1, O::bool(true), O::global(flag)));
        }
        text.emit(I::Ret {
            val: (ret != T::Void).then(|| (ret, O::zero_initializer())),
        });
        text.label("stop");
    }
    crate::ir::write_declarations(text, &[&runtime_abi::EXIT]);
    text.emit(runtime_abi::EXIT.call([O::int(1)]));
    text.emit(I::Unreachable);
    text.end_function();
}

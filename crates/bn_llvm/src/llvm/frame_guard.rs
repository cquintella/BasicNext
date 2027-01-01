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
    ICmpCond, InstSink as _, LlvmFunction, LlvmInst as I, LlvmOperand as O, LlvmType as T,
};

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

/// Emits the guarded entry of `function`. `contains_runs`: the program has a
/// task or a callback, which `STACK_OVERFLOW` ends alone.
pub(crate) fn emit(
    text: &mut crate::ir::LlvmModule,
    module: &Module,
    function: &Function,
    analysis: &LoweringAnalysis<'_>,
    policy: &crate::CompiledPolicy,
    contains_runs: bool,
) {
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
    let name = crate::traps::Fact::Text(function.name.clone());
    let facts = vec![("name", name)];
    let (report, _) = crate::traps::trap_symbol(&state, bn_diag::DiagId::STACK_OVERFLOW, facts);
    let none = std::iter::repeat_n((T::I64, O::int(0)), 4);
    let arguments = std::iter::once((T::Ptr, O::global(report))).chain(none);
    text.emit(I::call(T::Void, "bn_rt_trap_report", arguments.collect()));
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

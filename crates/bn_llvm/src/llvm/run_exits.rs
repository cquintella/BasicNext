// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! How a function leaves when a run-time diagnostic ends only the task or the
//! callback it runs in (0.7.md, "Isolation and conformance"). The trap site
//! prints the diagnostic as ever; then the runtime says whether the run or the
//! program ends. When it is the run, the function releases what it owns, raises
//! `.bn_failing` beside the `STOP` flag, and returns: its callers leave as they
//! do for a `STOP`, and the trampoline of the run gives the failure.
//!
//! What a function owns at a trap is not known from the site, for every site
//! joins one exit. Each owned value of the IR has therefore a slot, filled where
//! the value begins and emptied where it is consumed; so has each local the IR
//! releases. A module without a task or a callback has none of this.

use super::arc_ops::{self, Ownership, zero};
use super::arc_runtime::{FAILING_GLOBAL, STOPPING_GLOBAL};
use super::{
    BlockId, EmissionState, Function, HashMap, Instruction, LoweringAnalysis, Module, SymbolId,
    Type, ValueId, cleanup_owned_memory, llvm_type, runtime_abi, take_continuation,
};
use crate::ir::{ICmpCond, InstSink as _, LlvmInst as I, LlvmOperand as O, LlvmType as T};
use std::collections::BTreeSet;

/// The functions a library or a worker thread runs through a trampoline.
#[derive(Default)]
pub(crate) struct RunEntries {
    /// Started with `ASYNC`, each on a copy of the module.
    pub(crate) tasks: BTreeSet<String>,
    /// Passed to a library as a callback.
    pub(crate) callbacks: BTreeSet<String>,
    /// Called through a `FUNCTION` value.
    pub(crate) values: BTreeSet<String>,
}

impl RunEntries {
    pub(crate) fn of(module: &Module, functions: &[(&Function, LoweringAnalysis<'_>)]) -> Self {
        let mut entries = Self::default();
        for (function, analysis) in functions {
            let named =
                (analysis.function_values.iter()).filter_map(|value| analysis.functions.get(value));
            entries.values.extend(named.map(|name| (*name).to_string()));
            for instruction in function.blocks.iter().flat_map(|block| &block.instructions) {
                entries.add(module, analysis, instruction);
            }
        }
        entries
    }

    fn add(&mut self, module: &Module, analysis: &LoweringAnalysis<'_>, instruction: &Instruction) {
        let program_function = |value: &ValueId| {
            analysis
                .functions
                .get(value)
                .filter(|name| !name.starts_with(bn_ir::names::SUPER_PREFIX))
                .map(|name| (*name).to_string())
        };
        match instruction {
            Instruction::DispatchSubmit { task, .. } => self.tasks.extend(program_function(task)),
            Instruction::Call {
                callee, arguments, ..
            } => {
                let Some(binding) = analysis
                    .functions
                    .get(callee)
                    .and_then(|name| crate::native_call::native_binding(module, name))
                else {
                    return;
                };
                let receiver = binding.receiver == bn_ir::binding::Receiver::Instance;
                let passed = arguments.iter().skip(usize::from(receiver));
                self.callbacks.extend(
                    binding
                        .parameters
                        .iter()
                        .zip(passed)
                        .filter(|(kind, _)| **kind == bn_ir::binding::AbiType::Callback)
                        .filter_map(|(_, value)| program_function(value)),
                );
            }
            _ => {}
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.tasks.is_empty() && self.callbacks.is_empty()
    }
}

/// What the function being emitted owns, for its early exit.
pub(crate) struct FrameOwnership<'a> {
    rules: &'a bn_ir::OwnedValues<'a>,
    value_types: HashMap<ValueId, Type>,
    /// The locals the IR releases, in the order of their slots.
    locals: Vec<SymbolId>,
    /// The owned values, in the order they are defined.
    values: Vec<ValueId>,
}

fn slot_of(value: ValueId) -> String {
    format!("owned{}", value.0)
}

impl<'a> FrameOwnership<'a> {
    pub(crate) fn of(
        rules: &'a bn_ir::OwnedValues<'a>,
        module: &Module,
        function: &Function,
        analysis: &LoweringAnalysis<'_>,
    ) -> Self {
        let value_types = bn_ir::defined_value_types(function);
        let counted = |ty: Option<&Type>| {
            ty.is_some_and(|ty| arc_ops::holds_references(module, ty) && llvm_type(ty).is_some())
        };
        let mut locals = BTreeSet::new();
        let mut values = BTreeSet::new();
        for instruction in function.blocks.iter().flat_map(|block| &block.instructions) {
            if let Instruction::Take { symbol, .. } = instruction
                && !function.weak_symbols.contains(symbol)
                && counted(analysis.symbols.get(symbol))
            {
                locals.insert(symbol.0);
            }
            if let Some(value) = rules.produced(instruction, &value_types)
                && counted(analysis.values.get(&value))
            {
                values.insert(value.0);
            }
        }
        Self {
            rules,
            value_types,
            locals: locals.into_iter().map(SymbolId).collect(),
            values: values.into_iter().map(ValueId).collect(),
        }
    }

    /// Whether the slot of the local `symbol` must hold a value from the entry
    /// of the function on.
    pub(crate) fn releases(&self, symbol: SymbolId) -> bool {
        self.locals.contains(&symbol)
    }

    /// The empty slots, at the entry of the function.
    pub(crate) fn emit_slots(
        &self,
        text: &mut crate::ir::LlvmModule,
        analysis: &LoweringAnalysis<'_>,
    ) {
        for value in &self.values {
            let ty = &analysis.values[value];
            let slot = slot_of(*value);
            text.assign(&slot, I::alloca(llvm(ty)));
            text.emit(I::store(llvm(ty), zero(ty), O::reg(slot)));
        }
    }

    /// Before a release: the value is consumed even when its `DESTRUCTOR`
    /// fails.
    pub(crate) fn before(
        &self,
        text: &mut crate::ir::LlvmModule,
        function: &Function,
        analysis: &LoweringAnalysis<'_>,
        instruction: &Instruction,
    ) {
        if matches!(instruction, Instruction::Release { .. }) {
            self.empty_consumed(text, function, analysis, instruction);
        }
    }

    /// After any other instruction: what it consumed has a new owner, and what
    /// it defined is owned here. A site inside it that traps still finds the
    /// first here.
    pub(crate) fn after(
        &self,
        text: &mut crate::ir::LlvmModule,
        function: &Function,
        analysis: &LoweringAnalysis<'_>,
        instruction: &Instruction,
    ) {
        if matches!(instruction, Instruction::Release { .. }) {
            return;
        }
        self.empty_consumed(text, function, analysis, instruction);
        if let Some(value) = self.rules.produced(instruction, &self.value_types)
            && self
                .values
                .binary_search_by_key(&value.0, |value| value.0)
                .is_ok()
        {
            let ty = llvm(&analysis.values[&value]);
            let content = O::reg(format!("v{}", value.0));
            text.emit(I::store(ty, content, O::reg(slot_of(value))));
        }
    }

    fn empty_consumed(
        &self,
        text: &mut crate::ir::LlvmModule,
        function: &Function,
        analysis: &LoweringAnalysis<'_>,
        instruction: &Instruction,
    ) {
        for value in self
            .rules
            .consumed(function, instruction, &self.value_types)
        {
            if self
                .values
                .binary_search_by_key(&value.0, |value| value.0)
                .is_ok()
            {
                let ty = &analysis.values[&value];
                text.emit(I::store(llvm(ty), zero(ty), O::reg(slot_of(value))));
            }
        }
    }

    /// The exit [`LEAVE`]: releases what is owned, innermost first, and
    /// returns with both flags up.
    pub(crate) fn emit_leave(
        &self,
        text: &mut crate::ir::LlvmModule,
        module: &Module,
        analysis: &LoweringAnalysis<'_>,
        symbols: &HashMap<SymbolId, usize>,
        state: &mut EmissionState,
    ) {
        state.control_flow.label(text, LEAVE.to_owned());
        for flag in [FAILING_GLOBAL, STOPPING_GLOBAL] {
            text.emit(I::store(T::I1, O::bool(true), O::global(flag)));
        }
        let values = self
            .values
            .iter()
            .rev()
            .map(|value| (&analysis.values[value], slot_of(*value)));
        let locals = self
            .locals
            .iter()
            .rev()
            .map(|symbol| (&analysis.symbols[symbol], format!("s{}", symbols[symbol])));
        for (index, (ty, slot)) in values.chain(locals).enumerate() {
            let held = format!("held{index}");
            text.assign(&held, I::load(llvm(ty), O::reg(slot)));
            let held = O::reg(held);
            arc_ops::emit_ownership(text, module, Ownership::Release, ty, &held, state);
        }
        cleanup_owned_memory(text, module, analysis, symbols, state);
        text.emit(I::Ret {
            val: (state.return_llvm != T::Void)
                .then(|| (state.return_llvm.clone(), O::zero_initializer())),
        });
    }
}

fn llvm(ty: &Type) -> T {
    llvm_type(ty).expect("a counted value has a native type")
}

/// The block that leaves a function whose run a diagnostic ended.
const LEAVE: &str = "leave_run";

/// After a trap site printed its diagnostic: goes to [`LEAVE`] when it ended
/// this run only; the code that follows ends the program.
pub(crate) fn emit_choice(
    text: &mut crate::ir::LlvmModule,
    label: &str,
    state: &mut EmissionState,
) {
    let ended = format!("{label}_ended");
    let contained = format!("{label}_contained");
    let program = format!("{label}_program");
    text.assign(&ended, runtime_abi::RUN_ENDED.call([]));
    text.assign(
        &contained,
        I::icmp(ICmpCond::Ne, T::I32, O::reg(&ended), O::int(0)),
    );
    text.emit(I::cond_br(O::reg(contained), LEAVE, &program));
    text.label(&program);
    state.leaves_run = true;
}

/// After a call the frontend does not check for a `STOP` (a class or a `STRUCT`
/// initialised where it is first used): leaves when the callee did.
pub(crate) fn emit_check(
    text: &mut crate::ir::LlvmModule,
    block_id: BlockId,
    state: &mut EmissionState,
) {
    if !state.contains_runs || state.is_start {
        return;
    }
    let next = take_continuation(block_id, state);
    let failing = format!("{next}_failing");
    text.assign(&failing, I::load(T::I1, O::global(FAILING_GLOBAL)));
    text.emit(I::cond_br(O::reg(failing), LEAVE, &next));
    state.control_flow.label(text, next);
    state.leaves_run = true;
}

/// In a trampoline, after the call of its function: returns the failure of a
/// run a diagnostic ended. `leave_copy` ends the module copy of a task.
pub(crate) fn emit_trampoline_check(
    text: &mut crate::ir::LlvmModule,
    leave: &dyn Fn(&mut crate::ir::LlvmModule),
) {
    let reg = |name: &str| O::reg(name);
    text.assign("run_failing", I::load(T::I1, O::global(FAILING_GLOBAL)));
    text.emit(I::cond_br(reg("run_failing"), "run_failed", "run_went_on"));
    text.label("run_failed");
    for flag in [FAILING_GLOBAL, STOPPING_GLOBAL] {
        text.emit(I::store(T::I1, O::bool(false), O::global(flag)));
    }
    text.assign("run_status", runtime_abi::TASK_FAILED.call([reg("error")]));
    leave(text);
    text.emit(I::Ret {
        val: Some((T::I32, reg("run_status"))),
    });
    text.label("run_went_on");
}

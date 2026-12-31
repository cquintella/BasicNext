// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Explicit ownership (proposal `arc-shared-core-0.6.5`, "Lowering
//! discipline"): the one place that decides retains and releases. Slots own
//! references, values borrow them. `NEW` and a call returning an ARC value
//! yield an owned value (so do a vector literal, which takes its elements,
//! and a default `STRUCT` or vector); storing consumes one (a borrowed value is retained
//! first) and releases the previous content; an owned value nothing stores
//! is released at the end of its statement; every block releases its ARC
//! locals in reverse declaration order, on every exit.

#![allow(clippy::wildcard_imports)]
use super::*;

impl Builder<'_> {
    /// Whether values of `ty` carry strong references, so ownership
    /// operations apply: a class instance (it has a `$fields` function), an
    /// `INTERFACE` (it holds an object), a `STRUCT` (`$default`), a pointer
    /// region, a STRING buffer (the count is the value copy, not a class),
    /// a vector of those, or an alternative with one of those members; never
    /// a native library handle. Every `STRUCT` counts: one without strong
    /// fields makes `Retain` and `Release` do nothing, which is simpler than
    /// tracking which ones hold objects. `RELEASE` of a STRING does not
    /// expose the buffer count.
    pub(crate) fn is_arc(&self, ty: &Type) -> bool {
        struct BuilderOwnership<'a> {
            builder: &'a Builder<'a>,
        }
        impl bn_ir::ownership::OwnershipContext for BuilderOwnership<'_> {
            fn is_declared_type(&self, name: &str) -> bool {
                [".$fields", ".$default", ".$interface"]
                    .iter()
                    .any(|suffix| {
                        self.builder
                            .methods
                            .contains(&format!("{}{name}{suffix}", self.builder.prefix))
                            || self.builder.methods.contains(&format!("{name}{suffix}"))
                    })
            }

            fn is_library_handle(&self, module: ModuleId, name: &str) -> bool {
                self.builder
                    .model
                    .counted_library_classes
                    .contains(&(bn_types::ModuleId(module.0), name.to_owned()))
            }

            fn is_standard_library_module(&self, module: ModuleId) -> bool {
                self.builder
                    .model
                    .standard_modules
                    .contains(&bn_types::ModuleId(module.0))
            }
        }
        bn_ir::ownership::is_arc_type(ty, &BuilderOwnership { builder: self })
    }

    /// Whether the assignment target `target` is a weak field
    /// (`obj.next` with `next AS WEAK Node OR NULL`).
    pub(crate) fn is_weak_field(&self, target: &Expression) -> bool {
        let ExpressionKind::Member { name, .. } = &target.kind else {
            return false;
        };
        self.model
            .expression(target.id)
            .and_then(|resolved| resolved.member_target.as_ref())
            .and_then(|member| member.owner.as_deref())
            .is_some_and(|owner| {
                self.methods
                    .contains(&format!("{}{owner}.{name}.$weak", self.prefix))
                    || self.methods.contains(&format!("{owner}.{name}.$weak"))
            })
    }

    /// Whether a call of `callee` may run code of the program, so a `STOP`
    /// in it unwinds through this function: a function or method of the
    /// program, a super call, or a callee only known at run time (a
    /// `FUNCTION` value). An intrinsic, a language global, a library or a
    /// HOST member runs none (a library callback is the end of the release,
    /// 0.7.md, "`STOP`").
    pub(crate) fn may_run_program_code(&self, callee: ValueId) -> bool {
        match self.function_names.get(&callee) {
            Some(name) => {
                let name = name
                    .strip_prefix(bn_ir::names::SUPER_PREFIX)
                    .unwrap_or(name);
                !name.starts_with(bn_ir::names::SYNTHESISED_MARKER) && self.methods.contains(name)
            }
            None => true,
        }
    }

    /// Whether releasing `value` may run a `DESTRUCTOR` of the program, which
    /// may `STOP`: a class object, or a value that holds one. A program
    /// without a `DESTRUCTOR` has no such release.
    fn release_may_run_destructor(&self, value: ValueId) -> bool {
        self.methods.has_destructors()
            && self
                .value_types
                .get(&value)
                .is_some_and(|ty| self.is_arc(ty) && may_hold_object(ty))
    }

    /// Turns off the check after each release, for a body that must finish
    /// its releases whatever a `DESTRUCTOR` does: the caller checks.
    pub(crate) const fn defer_release_checks(&mut self) {
        self.checks_releases = false;
    }

    /// After a call or a release that may have stopped (0.7.md, "`STOP`"):
    /// when it did, release this function's temporaries and open scopes, and
    /// stop with the same code, so every running function releases its
    /// locals, innermost first. The values stay owned on the path that goes
    /// on.
    pub(crate) fn stop_check(&mut self, span: Span) {
        let stopping = self.value();
        let callee = self.function_constant(bn_ir::names::STOPPING, span);
        self.emit(Instruction::Call {
            destination: stopping,
            callee,
            arguments: Vec::new(),
            ty: Type::Boolean,
            span,
        });
        let landing = self.block();
        let next = self.block();
        // Set directly: `terminate` would release the temporaries on both
        // paths.
        self.blocks[self.current.0 as usize].terminator = Some(Terminator::Branch {
            condition: stopping,
            then_block: landing,
            else_block: next,
        });
        self.current = landing;
        // This path already stops, so its own releases need no check.
        let checks_releases = std::mem::replace(&mut self.checks_releases, false);
        for (value, span) in self.owned.clone().into_iter().rev() {
            self.emit(Instruction::Release {
                value,
                destructor: None,
                span,
            });
        }
        self.release_scopes(0);
        // Release vectors held across open FOR EACH loops on the stopping path
        // without draining `self.held` (the continuing path still iterates them).
        for (value, span) in self.held.clone().into_iter().rev() {
            self.emit(Instruction::Release {
                value,
                destructor: None,
                span,
            });
        }
        let code = self.value();
        let callee = self.function_constant(bn_ir::names::STOP_CODE, span);
        self.emit(Instruction::Call {
            destination: code,
            callee,
            arguments: Vec::new(),
            ty: Type::Integer(bn_types::IntegerType::Int32),
            span,
        });
        self.blocks[self.current.0 as usize].terminator = Some(Terminator::Stop { code });
        self.checks_releases = checks_releases;
        self.current = next;
    }

    /// Records the type of the value `instruction` defines, and whether it
    /// arrives owned (`NEW`, a call returning an ARC value).
    pub(crate) fn note_result(&mut self, instruction: &Instruction) {
        if let Instruction::Constant {
            destination,
            value: Constant::Function(name),
            ..
        } = instruction
        {
            self.function_names.insert(*destination, name.clone());
        }
        let Some((value, ty)) = bn_ir::instruction_result(instruction) else {
            return;
        };
        let host_argument = matches!(
            instruction,
            Instruction::Index { object, .. }
                if self.value_types.get(object).is_some_and(|object| {
                    matches!(object, Type::HostArgs | Type::String)
                })
        );
        let owned = (matches!(
            instruction,
            Instruction::Allocate { .. }
                | Instruction::Call { .. }
                | Instruction::DispatchSubmit { .. }
                | Instruction::DispatchAwait { .. }
                | Instruction::Vector { .. }
                | Instruction::Default { .. }
                | Instruction::Input { .. }
        ) || host_argument
            || self.makes_new_string(instruction))
            && self.is_arc(ty);
        self.value_types.insert(value, ty.clone());
        if owned {
            self.owned.push((value, instruction.span()));
        }
    }

    /// Whether `instruction` yields a STRING buffer of its own
    /// (`bn_ir::yields_new_string`): a store moves it and an unstored result
    /// is released at the end of its statement.
    fn makes_new_string(&self, instruction: &Instruction) -> bool {
        let source = match instruction {
            Instruction::Cast { value, .. } => self.value_types.get(value),
            _ => None,
        };
        bn_ir::yields_new_string(instruction, source)
    }

    /// The owned form of `value`, to be consumed by a store or `RETURN`: an
    /// owned value moves; a borrowed ARC value is retained first; a value
    /// that holds no reference is itself.
    pub(crate) fn owned_value(&mut self, value: ValueId, span: Span) -> ValueId {
        let Some(ty) = self.value_types.get(&value).cloned() else {
            return value;
        };
        if !self.is_arc(&ty) {
            return value;
        }
        if let Some(index) = self.owned.iter().position(|(owned, _)| *owned == value) {
            self.owned.remove(index);
            return value;
        }
        let retained = self.value();
        self.emit(Instruction::Retain {
            destination: retained,
            value,
            ty,
            span,
        });
        retained
    }

    /// Releases held `FOR EACH` collections pushed since `from` without
    /// draining `self.held`, for `EXIT`/`CONTINUE` jumping past inner loops.
    pub(crate) fn release_held_from(&mut self, from: usize) {
        let held = self.held.clone();
        while self.held.len() > from
            && let Some((value, span)) = self.held.pop()
        {
            self.emit(Instruction::Release {
                value,
                destructor: None,
                span,
            });
        }
        self.held = held;
    }

    /// Releases values a loop is holding, except `keep` (a `RETURN` of the
    /// vector itself). The loop's exit blocks are not on this path.
    pub(crate) fn release_held(&mut self, keep: Option<ValueId>) {
        // Other exits from the same loop still need this cleanup.
        let held = self.held.clone();
        while let Some(index) = position_except(&self.held, keep) {
            let (value, span) = self.held.remove(index);
            self.emit(Instruction::Release {
                value,
                destructor: None,
                span,
            });
        }
        self.held = held;
    }

    /// Releases the owned values nothing consumed (temporaries), except
    /// `keep` (the value a `RETURN` hands to the caller).
    pub(crate) fn release_temporaries(&mut self, keep: Option<ValueId>) {
        // One at a time: a `DESTRUCTOR` that stops leaves the others to the
        // path that stops.
        while let Some(index) = position_except(&self.owned, keep) {
            let (value, span) = self.owned.remove(index);
            self.emit(Instruction::Release {
                value,
                destructor: None,
                span,
            });
        }
        self.owned.clear();
        let tested = self.take_tested();
        self.release_tested(tested);
    }

    /// Records an ARC local of the innermost scope.
    /// Marks the function as a session entry (see `session_owned_scope`).
    pub(crate) const fn own_outer_scope_by_session(&mut self) {
        self.session_owned_scope = true;
    }

    pub(crate) fn declare_owner(&mut self, symbol: SymbolId, ty: Type, span: Span) {
        if let Some(scope) = self.scopes.last_mut() {
            scope.push((symbol, ty, span));
        }
    }

    /// Releases the ARC locals of every scope from `depth` inward, innermost
    /// first and each scope in reverse declaration order. The scopes stay
    /// open: an early exit (`RETURN`, `EXIT`, `CONTINUE`) leaves them for the
    /// other paths.
    pub(crate) fn release_scopes(&mut self, depth: usize) {
        let tested = &self.tested_symbols;
        let session = self.session_owned_scope;
        let owners = self.scopes[depth..]
            .iter()
            .enumerate()
            .rev()
            .flat_map(|(index, scope)| {
                let kept = session && depth + index == 0;
                scope
                    .iter()
                    .rev()
                    .filter(move |(symbol, ..)| !kept || tested.contains(symbol))
                    .cloned()
            })
            .collect::<Vec<_>>();
        for owner in owners {
            self.release_owner(owner);
        }
    }

    /// Empties the slot of a local and releases what it held. An empty slot
    /// holds nothing.
    fn release_owner(&mut self, (symbol, ty, span): Owner) {
        let taken = self.value();
        self.emit(Instruction::Take {
            destination: taken,
            symbol,
            ty,
            span,
        });
        self.emit(Instruction::Release {
            value: taken,
            destructor: None,
            span,
        });
    }

    pub(crate) fn emit(&mut self, instruction: Instruction) {
        self.note_result(&instruction);
        let stop_check = match &instruction {
            Instruction::Call { callee, span, .. } if self.may_run_program_code(*callee) => {
                Some(*span)
            }
            Instruction::Release { value, span, .. }
                if self.checks_releases && self.release_may_run_destructor(*value) =>
            {
                Some(*span)
            }
            _ => None,
        };
        self.blocks[self.current.0 as usize]
            .instructions
            .push(instruction);
        if let Some(span) = stop_check {
            self.stop_check(span);
        }
    }

    /// Releases the temporaries pushed since `owned_from`. A `DESTRUCTOR` among
    /// them may end the current block, so a caller that names its block reads
    /// `current` after this.
    pub(crate) fn release_owned_since(&mut self, owned_from: usize) {
        while self.owned.len() > owned_from {
            let (value, span) = self.owned.remove(owned_from);
            self.emit(Instruction::Release {
                value,
                destructor: None,
                span,
            });
        }
    }

    /// Checks a release that `release_on_arrival` put at the start of the
    /// current block.
    pub(crate) fn check_arrival(&mut self, value: ValueId, span: Span) {
        if self.checks_releases && self.release_may_run_destructor(value) {
            self.stop_check(span);
        }
    }

    /// Ends the current block while releasing only temporaries pushed since
    /// `owned_from`, preserving enclosing expression temporaries across
    /// internal control-flow diamonds (such as short-circuit `AND`/`OR`).
    pub(crate) fn terminate_releasing_since(&mut self, terminator: Terminator, owned_from: usize) {
        if !self.terminated() {
            self.release_owned_since(owned_from);
        }
        self.blocks[self.current.0 as usize].terminator = Some(terminator);
    }

    pub(crate) fn terminate(&mut self, terminator: Terminator) {
        if !self.terminated() {
            // Temporaries of the statement that ends the block die here; a
            // returned value goes to the caller.
            let keep = match &terminator {
                Terminator::Return { value } => *value,
                _ => None,
            };
            // A loop holds its vector across the jumps inside it. Leaving the
            // function releases that vector here; the loop's own exit does not
            // run on this path.
            if matches!(
                terminator,
                Terminator::Return { .. } | Terminator::Stop { .. }
            ) {
                self.release_held(keep);
            }
            self.release_temporaries(keep);
        }
        self.blocks[self.current.0 as usize].terminator = Some(terminator);
    }

    pub(crate) fn jump_if_open(&mut self, target: BlockId) {
        if !self.terminated() {
            self.terminate(Terminator::Jump { target });
        }
    }

    pub(crate) fn function_constant(&mut self, name: &str, span: Span) -> ValueId {
        let destination = self.value();
        self.emit(Instruction::Constant {
            destination,
            value: Constant::Function(name.into()),
            ty: Type::Unknown,
            span,
        });
        destination
    }
}

/// The first value of `values` other than `keep`.
fn position_except(values: &[(ValueId, Span)], keep: Option<ValueId>) -> Option<usize> {
    values.iter().position(|(value, _)| Some(*value) != keep)
}

/// Whether a counted value of `ty` is an object or may hold one: not a
/// `STRING`, an `Error`, a `Task`, or a `HOST` handle.
pub(super) fn may_hold_object(ty: &Type) -> bool {
    match ty {
        Type::String => false,
        Type::Named(name) => {
            name != "Error" && name != "Task" && !bn_ir::names::is_counted_host_handle(name)
        }
        Type::Vector { element, .. } => may_hold_object(element),
        Type::Alternative(members) => members.iter().any(may_hold_object),
        _ => true,
    }
}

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
        let declared = |name: &str| {
            [".$fields", ".$default", ".$interface"]
                .iter()
                .any(|suffix| {
                    self.methods
                        .contains(&format!("{}{name}{suffix}", self.prefix))
                        || self.methods.contains(&format!("{name}{suffix}"))
                })
        };
        match ty {
            // A counted HOST handle (`FS.File`, an Exec result, an address
            // list) is not an object: the last strong reference closes or frees
            // it (host.md). The count is a runtime table, not `bn_rt_arc_retain`.
            Type::Named(name)
                if name == "Task"
                    || name == "Error"
                    || bn_ir::names::is_counted_host_handle(name) =>
            {
                true
            }
            Type::ImportedNamed { name, .. } if name == "Error" => true,
            // A class its library's binding descriptor counts (`handle`): a
            // copy retains it and the end of its last binding releases it.
            // `qualify_local_type` leaves a library return of an imported
            // library class as `Type::Named("<Alias>.<Class>")`, so also
            // check the unqualified class name against counted library handles.
            Type::Named(name)
                if name.split_once('.').is_some_and(|(_, class)| {
                    self.model
                        .counted_library_classes
                        .iter()
                        .any(|(_, counted)| counted == class)
                }) =>
            {
                true
            }
            Type::Named(name) => declared(name),
            Type::ImportedNamed { module, name }
                if self
                    .model
                    .counted_library_classes
                    .contains(&(*module, name.clone())) =>
            {
                true
            }

            Type::ImportedNamed { module, name } if declared(&format!("#{}.{name}", module.0)) => {
                true
            }
            // Any other type of a natively implemented library is a handle
            // the IR does not count.
            Type::ImportedNamed { module, .. } if self.model.standard_modules.contains(module) => {
                false
            }
            Type::ImportedNamed { module, name } => declared(&format!("#{}.{name}", module.0)),
            Type::Pointer { .. } | Type::String => true,
            Type::Vector { element, .. } => self.is_arc(element),
            Type::Alternative(members) => members.iter().any(|member| self.is_arc(member)),
            _ => false,
        }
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

    /// After a call that may have stopped (0.7.md, "`STOP`"): when it did,
    /// release this function's temporaries and open scopes, and stop with
    /// the same code, so every running function releases its locals,
    /// innermost first. The values stay owned on the path that goes on.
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

    /// Releases values a loop is holding, except `keep` (a `RETURN` of the
    /// vector itself). The loop's exit blocks are not on this path.
    pub(crate) fn release_held(&mut self, keep: Option<ValueId>) {
        // Other exits from the same loop still need this cleanup.
        let pending = self.held.clone();
        for (value, span) in pending {
            if Some(value) == keep {
                continue;
            }
            self.emit(Instruction::Release {
                value,
                destructor: None,
                span,
            });
        }
    }

    /// Releases the owned values nothing consumed (temporaries), except
    /// `keep` (the value a `RETURN` hands to the caller).
    pub(crate) fn release_temporaries(&mut self, keep: Option<ValueId>) {
        let pending = std::mem::take(&mut self.owned);
        for (value, span) in pending {
            if Some(value) == keep {
                continue;
            }
            self.emit(Instruction::Release {
                value,
                destructor: None,
                span,
            });
        }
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
        let depth = if self.session_owned_scope {
            depth.max(1).min(self.scopes.len())
        } else {
            depth
        };
        let locals = self.scopes[depth..]
            .iter()
            .rev()
            .flat_map(|scope| scope.iter().rev().cloned())
            .collect::<Vec<_>>();
        for (symbol, ty, span) in locals {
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
    }

    pub(crate) fn emit(&mut self, instruction: Instruction) {
        self.note_result(&instruction);
        let stop_check = match &instruction {
            Instruction::Call { callee, span, .. } if self.may_run_program_code(*callee) => {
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

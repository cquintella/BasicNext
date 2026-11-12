// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! The LLVM module `bnc` builds in memory and renders once at the end:
//! declarations, globals,
//! functions, block labels and instructions, all typed. There is no way to
//! write LLVM text into it.

use std::fmt::{self, Write as _};

use std::collections::BTreeSet;

use super::{
    abi::{ExternalSignature, Signature},
    debug::MdRef,
    emit::InstSink,
    function::LlvmFunction,
    global::LlvmGlobal,
    instructions::{InstructionEntry, LlvmInst},
    operands::LlvmOperand,
    types::LlvmType,
};

/// Adds the globals `inst` reads to `names`.
fn record_globals(inst: &LlvmInst, names: &mut BTreeSet<String>) {
    for operand in inst.operands() {
        if let LlvmOperand::Global(name) = operand {
            names.insert(name.trim_start_matches('@').to_owned());
        }
    }
}

/// Makes the debug metadata nodes [`LlvmModule::render_debug`] attaches.
pub(crate) trait DebugScopes {
    /// The subprogram of function `name`, declared at `line` of `source`.
    fn subprogram(&mut self, source: u64, line: u32, name: &str) -> MdRef;
    /// The location `line`:`column` inside `scope`.
    fn location(&mut self, line: u32, column: u32, scope: MdRef) -> MdRef;
}

/// One piece of a module, in emission order.
#[derive(Clone, Debug, PartialEq)]
enum Piece {
    /// A typed instruction, rendered on its own line.
    Instruction(InstructionEntry),
    /// The label that starts a basic block.
    Label(String),
    /// A declared function.
    Declaration(Signature),
    /// A declared external function whose signature is dynamic.
    ExternalDeclaration(ExternalSignature),
    /// A global variable or constant.
    Global(LlvmGlobal),
    /// A whole function built with the typed builder.
    Function(LlvmFunction),
    /// The `define ... {` line of a function emitted instruction by instruction.
    FunctionStart(LlvmFunction),
    /// The `}` that closes such a function.
    FunctionEnd,
    /// An empty line between items.
    Blank,
    /// A comment line: `; text`.
    Comment(String),
    /// `bnc -g`: the next function opened describes `name`, declared at
    /// `line` of source `source`. Renders nothing by itself.
    DebugFunction {
        source: u64,
        line: u32,
        name: String,
    },
    /// `bnc -g`: the instructions that follow were lowered from `line`:`column`.
    DebugLocation { line: u32, column: u32 },
    /// The allocas of a function, at the top of its entry block; it fills as
    /// the body is lowered, without moving the pieces after it.
    EntryAllocas(Vec<InstructionEntry>),
}

impl fmt::Display for Piece {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Instruction(entry) => writeln!(f, "{entry}"),
            Self::Label(name) => writeln!(f, "{name}:"),
            Self::Declaration(signature) => writeln!(f, "{signature}"),
            Self::ExternalDeclaration(signature) => writeln!(f, "{signature}"),
            Self::Global(global) => writeln!(f, "{global}"),
            Self::Function(function) => write!(f, "{function}"),
            Self::FunctionStart(function) => writeln!(f, "{}", function.header()),
            Self::FunctionEnd => writeln!(f, "}}"),
            Self::Blank => writeln!(f),
            Self::Comment(text) => writeln!(f, "; {text}"),
            Self::DebugFunction { .. } | Self::DebugLocation { .. } => Ok(()),
            Self::EntryAllocas(entries) => {
                entries.iter().try_for_each(|entry| writeln!(f, "{entry}"))
            }
        }
    }
}

/// An LLVM module under construction. Its rendering is the `.ll` text.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct LlvmModule {
    pieces: Vec<Piece>,
    /// The last number `fresh_tag` returned.
    tags: usize,
    /// The index of the open function's `EntryAllocas` piece.
    entry_slot: Option<usize>,
    /// A function is open and its `EntryAllocas` piece not placed yet: it
    /// goes after the label that opens the entry block, if one comes first.
    entry_pending: bool,
    /// Allocas asked for while `entry_pending`.
    early_allocas: Vec<InstructionEntry>,
    /// Declarations made while a function was open, written after every
    /// piece (`add_declaration`).
    late_declarations: Vec<Piece>,
}

impl LlvmModule {
    #[must_use]
    pub(crate) fn new() -> Self {
        Self::default()
    }

    fn append(&mut self, piece: Piece) {
        if self.entry_pending {
            match piece {
                Piece::Label(_) => {
                    self.pieces.push(piece);
                    self.open_entry();
                    return;
                }
                Piece::Instruction(_) => self.open_entry(),
                _ => {}
            }
        }
        self.pieces.push(piece);
    }

    /// Places the `EntryAllocas` piece here, with the allocas asked for
    /// before the entry block began.
    fn open_entry(&mut self) {
        self.entry_pending = false;
        self.entry_slot = Some(self.pieces.len());
        let early = std::mem::take(&mut self.early_allocas);
        self.pieces.push(Piece::EntryAllocas(early));
    }

    /// `%dest = alloca ty` in the entry block of the open function, so a
    /// slot used inside a loop is reserved once, not once per iteration.
    /// Outside a function opened by [`Self::begin_function`] the alloca is
    /// emitted where it stands.
    pub(crate) fn entry_alloca(&mut self, dest: impl Into<String>, ty: LlvmType) {
        let entry = InstructionEntry::assign(dest, LlvmInst::alloca(ty));
        if self.entry_pending {
            self.early_allocas.push(entry);
            return;
        }
        match self.entry_slot.and_then(|slot| self.pieces.get_mut(slot)) {
            Some(Piece::EntryAllocas(entries)) => entries.push(entry),
            _ => self.append(Piece::Instruction(entry)),
        }
    }

    /// Declares a function if not already declared.
    pub(crate) fn declare(&mut self, signature: Signature) {
        if self.is_declared(signature.name) {
            return;
        }
        self.add_declaration(Piece::Declaration(signature));
    }

    /// Declares an external function with a dynamic signature if not already declared.
    pub(crate) fn declare_external(&mut self, signature: ExternalSignature) {
        if self.is_declared(&signature.name) {
            return;
        }
        self.add_declaration(Piece::ExternalDeclaration(signature));
    }

    fn is_declared(&self, name: &str) -> bool {
        self.pieces
            .iter()
            .chain(&self.late_declarations)
            .any(|piece| match piece {
                Piece::Declaration(signature) => signature.name == name,
                Piece::ExternalDeclaration(signature) => signature.name == name,
                _ => false,
            })
    }

    /// Outside a function a declaration stands where it is made. Inside one
    /// it waits in `late_declarations`, written after every piece: a
    /// `declare` is valid anywhere at module level, and inserting it among
    /// the pieces would move the positions `position` handed out (a
    /// deferred `phi` would land before its label).
    fn add_declaration(&mut self, declaration: Piece) {
        if self.function_open() {
            self.late_declarations.push(declaration);
        } else {
            self.append(declaration);
        }
    }

    const fn function_open(&self) -> bool {
        self.entry_pending || self.entry_slot.is_some()
    }

    /// Defines a global.
    pub(crate) fn global(&mut self, global: LlvmGlobal) {
        self.append(Piece::Global(global));
    }

    /// Defines a whole function.
    pub(crate) fn function(&mut self, function: LlvmFunction) {
        self.append(Piece::Function(function));
    }

    /// Opens a function whose body the emitter writes next.
    pub(crate) fn begin_function(&mut self, header: LlvmFunction) {
        self.append(Piece::FunctionStart(header));
        self.entry_slot = None;
        self.entry_pending = true;
    }

    /// Closes the function [`Self::begin_function`] opened.
    pub(crate) fn end_function(&mut self) {
        if self.entry_pending {
            self.open_entry();
        }
        self.entry_slot = None;
        self.append(Piece::FunctionEnd);
    }

    /// An empty line.
    pub(crate) fn blank(&mut self) {
        self.append(Piece::Blank);
    }

    /// Marks the next function opened as describing `name` (`bnc -g`).
    pub(crate) fn mark_function(&mut self, source: u64, line: u32, name: impl Into<String>) {
        self.append(Piece::DebugFunction {
            source,
            line,
            name: name.into(),
        });
    }

    /// Marks the source position of the instructions that follow (`bnc -g`).
    pub(crate) fn mark_location(&mut self, line: u32, column: u32) {
        self.append(Piece::DebugLocation { line, column });
    }

    /// A comment line.
    pub(crate) fn comment(&mut self, text: impl Into<String>) {
        self.append(Piece::Comment(text.into()));
    }

    /// A number no other `fresh_tag` call of this module returns, for unique
    /// register names.
    pub(crate) fn fresh_tag(&mut self) -> usize {
        self.tags += 1;
        self.tags
    }

    /// The point between the pieces emitted so far and the next one, where
    /// `insert_assign` can add an instruction later (a deferred `phi`).
    #[must_use]
    pub(crate) const fn position(&self) -> usize {
        self.pieces.len()
    }

    /// Inserts `%dest = inst` at `position`, a value `position` returned
    /// earlier; inserting from the last position back keeps the others valid.
    pub(crate) fn insert_assign(
        &mut self,
        position: usize,
        dest: impl Into<String>,
        inst: LlvmInst,
    ) {
        let piece = Piece::Instruction(InstructionEntry::assign(dest, inst));
        self.pieces.insert(position, piece);
    }

    /// The names, without `@`, of every global the module refers to: the
    /// functions it calls and the constants it reads.
    #[must_use]
    pub(crate) fn referenced_globals(&self) -> BTreeSet<String> {
        let mut names = BTreeSet::new();
        for piece in &self.pieces {
            match piece {
                Piece::Instruction(entry) => record_globals(&entry.inst, &mut names),
                Piece::Function(function) => {
                    for block in &function.blocks {
                        for entry in &block.instructions {
                            record_globals(&entry.inst, &mut names);
                        }
                    }
                }
                Piece::Declaration(_)
                | Piece::ExternalDeclaration(_)
                | Piece::Global(_)
                | Piece::FunctionStart(_)
                | Piece::FunctionEnd
                | Piece::Blank
                | Piece::Comment(_)
                | Piece::DebugFunction { .. }
                | Piece::DebugLocation { .. } => {}
                Piece::Label(_) | Piece::EntryAllocas(_) => {}
            }
        }
        names
    }

    /// The `.ll` text with debug attachments (`bnc -g`): a marked function
    /// opens with `!dbg` and its subprogram, and each of its instructions
    /// carries the location last marked (the function's line for the
    /// prologue). `scopes` makes the metadata nodes.
    pub(crate) fn render_debug(&self, scopes: &mut impl DebugScopes) -> String {
        let mut out = String::new();
        let mut pending: Option<(u64, u32, &str)> = None;
        let mut scope: Option<(MdRef, MdRef)> = None;
        for piece in &self.pieces {
            match piece {
                Piece::DebugFunction { source, line, name } => {
                    pending = Some((*source, *line, name));
                }
                Piece::DebugLocation { line, column } => {
                    if let Some((subprogram, _)) = scope {
                        scope = Some((subprogram, scopes.location(*line, *column, subprogram)));
                    }
                }
                Piece::FunctionStart(function) => match pending.take() {
                    Some((source, line, name)) => {
                        let subprogram = scopes.subprogram(source, line, name);
                        scope = Some((subprogram, scopes.location(line, 1, subprogram)));
                        let _ = writeln!(out, "{}", function.header_with_dbg(subprogram));
                    }
                    None => {
                        let _ = write!(out, "{piece}");
                    }
                },
                Piece::FunctionEnd => {
                    scope = None;
                    let _ = write!(out, "{piece}");
                }
                Piece::Instruction(entry) => match scope {
                    Some((_, location)) => {
                        let _ = writeln!(out, "{}", entry.clone().with_dbg(location.0));
                    }
                    None => {
                        let _ = write!(out, "{piece}");
                    }
                },
                _ => {
                    let _ = write!(out, "{piece}");
                }
            }
        }
        for declaration in &self.late_declarations {
            let _ = write!(out, "{declaration}");
        }
        out
    }

    /// The `.ll` text of the module.
    #[must_use]
    pub(crate) fn render(&self) -> String {
        self.to_string()
    }
}

impl fmt::Display for LlvmModule {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.pieces
            .iter()
            .chain(&self.late_declarations)
            .try_for_each(|piece| write!(f, "{piece}"))
    }
}

impl InstSink for LlvmModule {
    fn assign(&mut self, dest: impl Into<String>, inst: LlvmInst) {
        self.append(Piece::Instruction(InstructionEntry::assign(dest, inst)));
    }

    fn emit(&mut self, inst: LlvmInst) {
        self.append(Piece::Instruction(InstructionEntry::void(inst)));
    }

    fn label(&mut self, name: &str) {
        self.append(Piece::Label(name.to_owned()));
    }
}

#[cfg(test)]
mod tests {
    use super::LlvmModule;
    use crate::ir::{
        ExternalSignature, InstSink as _, LlvmFunction, LlvmInst, LlvmOperand, LlvmType,
    };

    /// A slot asked for inside a loop block is reserved at the top of the
    /// entry block, and a position taken before it still holds.
    #[test]
    fn an_entry_alloca_lands_in_the_entry_block_and_keeps_positions() {
        let mut module = LlvmModule::new();
        module.begin_function(LlvmFunction::new_definition("f", LlvmType::Void, vec![]));
        module.comment("prologue");
        module.entry_alloca("early", LlvmType::I32);
        module.label("b0");
        module.emit(LlvmInst::Br {
            dest: "loop".into(),
        });
        module.label("loop");
        let position = module.position();
        module.entry_alloca("slot", LlvmType::Ptr);
        module.emit(LlvmInst::Ret { val: None });
        let phi = LlvmInst::Phi {
            ty: LlvmType::I32,
            incoming: vec![(LlvmOperand::int(1), "b0".into())],
        };
        module.insert_assign(position, "x", phi);
        module.end_function();
        let expected = "define void @f() {\n; prologue\nb0:\n  %early = alloca i32\n  %slot = alloca ptr\n  br label %loop\nloop:\n  %x = phi i32 [ 1, %b0 ]\n  ret void\n}\n";
        assert_eq!(module.render(), expected);
    }

    #[test]
    fn a_module_renders_what_was_emitted_and_inserts_at_a_position() {
        let mut module = LlvmModule::new();
        module.begin_function(LlvmFunction::new_definition("f", LlvmType::Void, vec![]));
        module.label("b0");
        let position = module.position();
        module.emit(LlvmInst::Ret { val: None });
        let phi = LlvmInst::Phi {
            ty: LlvmType::I32,
            incoming: vec![(LlvmOperand::int(1), "b1".into())],
        };
        module.insert_assign(position, "x", phi);
        module.end_function();
        let expected = "define void @f() {\nb0:\n  %x = phi i32 [ 1, %b1 ]\n  ret void\n}\n";
        assert_eq!(module.render(), expected);
        let typed = LlvmInst::store(LlvmType::I32, LlvmOperand::int(1), LlvmOperand::reg("s"));
        module.emit(typed);
        assert!(module.render().ends_with("  store i32 1, ptr %s\n"));
    }

    /// A symbol declared while a function is written goes after the module's
    /// pieces, so a deferred `phi` stays at the position taken before it.
    #[test]
    fn a_declaration_inside_a_function_keeps_a_deferred_phi_after_its_label() {
        let mut module = LlvmModule::new();
        module.begin_function(LlvmFunction::new_definition("f", LlvmType::Void, vec![]));
        module.label("b0");
        module.label("b1");
        let position = module.position();
        let external = || ExternalSignature {
            name: "bn_test_member".into(),
            ret: LlvmType::I32,
            params: vec![LlvmType::Ptr],
            variadic: false,
        };
        module.declare_external(external());
        module.declare_external(external());
        module.emit(LlvmInst::Ret { val: None });
        let phi = LlvmInst::Phi {
            ty: LlvmType::I32,
            incoming: vec![(LlvmOperand::int(1), "b0".into())],
        };
        module.insert_assign(position, "x", phi);
        module.end_function();
        let expected = "define void @f() {\nb0:\nb1:\n  %x = phi i32 [ 1, %b0 ]\n  ret void\n}\ndeclare i32 @bn_test_member(ptr)\n";
        assert_eq!(module.render(), expected);
    }
}

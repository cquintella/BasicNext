// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one using the MPL-2.0 license.

#[allow(clippy::wildcard_imports)]
use super::*;

impl Builder<'_> {
    pub(crate) fn symbol(&mut self, span: Span) -> Result<SymbolId, Diagnostic> {
        let sym = self
            .model
            .symbol_at(span)
            .ok_or_else(|| ir_error("declaration has no resolved SymbolId", span))?;
        let symbol_id = super::super::ir_symbol_id(sym.id);
        self.symbol_names.insert(symbol_id, sym.name.clone());
        Ok(symbol_id)
    }

    pub(crate) fn block(&mut self) -> BlockId {
        let id = BlockId(u32::try_from(self.blocks.len()).expect("IR block count fits u32"));
        self.blocks.push(OpenBlock {
            instructions: Vec::new(),
            terminator: None,
        });
        id
    }

    pub(crate) fn value(&mut self) -> ValueId {
        let id = ValueId(self.next_value);
        self.next_value += 1;
        id
    }

    pub(crate) fn patch_await_type(&mut self, value: ValueId, ty: Type) {
        if let Some(Instruction::DispatchAwait {
            destination,
            ty: current,
            ..
        }) = self.blocks[self.current.0 as usize].instructions.last_mut()
            && *destination == value
            && matches!(current, Type::Unknown)
        {
            *current = ty;
        }
    }

    /// Keeps where a statement that has no instruction of its own begins.
    pub(crate) fn mark_jump(&mut self, span: Span) {
        if !self.terminated() {
            let before = self.blocks[self.current.0 as usize].instructions.len();
            self.jumps
                .insert(self.current, bn_ir::Jump { before, span });
        }
    }

    pub(crate) fn terminated(&self) -> bool {
        self.blocks[self.current.0 as usize].terminator.is_some()
    }

    pub(crate) fn take_symbol_names(
        &mut self,
        parameters: &[bn_ir::Parameter],
    ) -> HashMap<SymbolId, String> {
        if let Some((receiver, _)) = &self.receiver {
            self.symbol_names.insert(*receiver, "SELF".into());
        }
        for bn_ir::Parameter { symbol, .. } in parameters {
            if let Some(sym) = self
                .model
                .symbols
                .iter()
                .find(|s| s.id.value() == symbol.value())
            {
                self.symbol_names
                    .entry(*symbol)
                    .or_insert_with(|| sym.name.clone());
            }
        }
        for block in &self.blocks {
            for instruction in &block.instructions {
                if let Some(sym) = instruction_symbol(instruction)
                    && let Some(sym_record) = self
                        .model
                        .symbols
                        .iter()
                        .find(|s| s.id.value() == sym.value())
                {
                    self.symbol_names
                        .entry(sym)
                        .or_insert_with(|| sym_record.name.clone());
                }
            }
        }
        std::mem::take(&mut self.symbol_names)
    }

    pub(crate) fn finish(self) -> Result<Vec<BasicBlock>, Diagnostic> {
        self.blocks
            .into_iter()
            .enumerate()
            .map(|(index, block)| {
                Ok(BasicBlock {
                    id: BlockId(u32::try_from(index).expect("IR block count fits u32")),
                    instructions: block.instructions,
                    terminator: block.terminator.ok_or_else(|| {
                        ir_error("generated basic block has no terminator", Span::unknown())
                    })?,
                })
            })
            .collect()
    }
}

fn instruction_symbol(instruction: &Instruction) -> Option<SymbolId> {
    match instruction {
        Instruction::Load { symbol, .. }
        | Instruction::Take { symbol, .. }
        | Instruction::EndBinding { symbol, .. }
        | Instruction::Store { symbol, .. }
        | Instruction::SetIndex { symbol, .. }
        | Instruction::SetFieldIndex { symbol, .. }
        | Instruction::SetField { symbol, .. } => Some(*symbol),
        _ => None,
    }
}

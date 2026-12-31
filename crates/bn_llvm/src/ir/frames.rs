// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! The size of each function's frame, known once its body is emitted, and the
//! stack checks that need it (0.7.md, "Program stack").

use std::collections::HashMap;

use super::{LlvmInst, LlvmModule, LlvmType, module::Piece};

/// A frame above this size is entered through a stack check that counts it, so
/// the optimizer must not move it into a caller whose own check did not.
const INLINE_FRAME_BYTES: usize = 1024;

/// The strictest alignment of a field, taken for each one: the sizes below are
/// upper bounds on every target.
const FIELD_ALIGNMENT: usize = 16;

/// The most bytes a value of `ty` takes.
fn bytes(ty: &LlvmType) -> usize {
    match ty {
        LlvmType::Void => 0,
        LlvmType::I1 | LlvmType::I8 => 1,
        LlvmType::I16 => 2,
        LlvmType::I32 | LlvmType::Float => 4,
        LlvmType::I64 | LlvmType::Double | LlvmType::Ptr => 8,
        LlvmType::I128 => 16,
        LlvmType::Array(count, element) => bytes(element).saturating_mul(*count),
        LlvmType::Struct(fields) => fields.iter().fold(0_usize, |sum, field| {
            sum.saturating_add(bytes(field).next_multiple_of(FIELD_ALIGNMENT))
        }),
    }
}

impl LlvmModule {
    /// The most bytes the thread-local globals defined so far take on each thread.
    pub(crate) fn thread_storage(&self) -> usize {
        self.pieces.iter().fold(0_usize, |sum, piece| match piece {
            Piece::Global(global) if global.thread_local => {
                sum.saturating_add(bytes(&global.ty).next_multiple_of(FIELD_ALIGNMENT))
            }
            _ => sum,
        })
    }

    /// Gives each stack check the size of the largest frame it may enter, and
    /// keeps the functions with a large frame out of their callers.
    pub(crate) fn resolve_frames(&mut self) {
        let mut frames: HashMap<String, usize> = HashMap::new();
        let mut open = None;
        for piece in &self.pieces {
            match piece {
                Piece::FunctionStart(function) => open = Some(function.name.clone()),
                Piece::FunctionEnd => open = None,
                Piece::EntryAllocas(entries) => {
                    let size = entries
                        .iter()
                        .fold(0_usize, |sum, entry| match &entry.inst {
                            LlvmInst::Alloca { ty, .. } => {
                                sum.saturating_add(bytes(ty).next_multiple_of(FIELD_ALIGNMENT))
                            }
                            _ => sum,
                        });
                    if let Some(name) = &open {
                        frames.insert(name.clone(), size);
                    }
                }
                _ => {}
            }
        }
        for piece in &mut self.pieces {
            match piece {
                Piece::FunctionStart(function)
                    if frames
                        .get(&function.name)
                        .is_some_and(|size| *size > INLINE_FRAME_BYTES) =>
                {
                    function.add_attribute("noinline");
                }
                Piece::StackCheck(check) => {
                    check.bytes = (check.callees.iter())
                        .filter_map(|callee| frames.get(callee).copied())
                        .max()
                        .unwrap_or(0);
                }
                _ => {}
            }
        }
    }
}

#[cfg(test)]
#[path = "frames_tests.rs"]
mod tests;

// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Pure-Rust typed LLVM IR builder: types, operands, instructions with short
//! constructors and a buffer sink, typed C-ABI signatures, debug-information
//! metadata, and the canonical textual rendering.

pub(crate) mod abi;
pub mod block;
pub mod debug;
pub mod emit;
pub(crate) mod frames;
pub mod function;
pub(crate) mod global;
pub mod instructions;
pub mod module;
pub(crate) mod operands;
pub mod types;

pub(crate) use abi::{AbiType, Intrinsic, RuntimeFn, VariadicFn, write_declarations};
pub use abi::{Declaration, ExternalSignature, Signature};
pub use block::BasicBlock;
pub(crate) use debug::{DebugFormat, DebugMetadata, MdRef};
pub(crate) use emit::InstSink;
pub(crate) use function::LlvmFunction;
pub(crate) use global::{GlobalKind, Linkage, LlvmGlobal};
pub(crate) use instructions::{BinaryOp, CastOp, FCmpCond, ICmpCond, LlvmInst};
pub(crate) use module::{DebugScopes, LlvmModule};
pub use operands::LlvmOperand;
pub(crate) use types::LlvmType;

#[cfg(test)]
#[path = "mod_tests.rs"]
mod tests;

// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If applicable, see the MPL-2.0 license.

//! Language-owned BN IR model, validation, and backend handoff proof.

#![allow(
    clippy::panic,
    clippy::expect_used,
    clippy::string_slice,
    clippy::let_underscore_must_use,
    clippy::allow_attributes_without_reason,
    unreachable_pub,
    reason = "third-tier lint"
)]

use std::sync::{Arc, OnceLock};

use bn_diag::{DiagId, Diagnostic, Label, LabelStyle};
use bn_source::Span;

pub mod binding;
pub mod callee;
mod capability;
pub mod dispatch;
pub mod escape;
mod held_members;
mod model;
pub mod names;
mod native_member;
pub mod ownership;
mod validate;
pub mod watch;

pub use capability::capability_ceiling;
pub use model::{
    BasicBlock, BinaryOp, BlockId, Constant, FieldId, FieldLayout, FieldLayoutEntry, FieldPath,
    FieldRef, FieldSlot, Function, FunctionKind, HostUses, Instruction, Jump, LengthUnit,
    MemberRef, Module, ModuleId, OutputStream, Parameter, StaticRef, SymbolId, Terminator, UnaryOp,
    ValueId,
};
pub use native_member::NativeWithoutLibrary;
pub use validate::{
    OwnedValues, defined_value_types, instruction_result, instruction_uses, validate,
    yields_new_string,
};

pub use bn_types::{FloatType, IntegerType, PointerLength, Type, class_model::ClassModel};

/// IR that has passed the language-level validation contract. It never changes
/// after that, so a clone shares it: a task or a callback runs on the module of
/// its program without a copy or another validation.
#[derive(Clone, Debug)]
pub struct ValidatedModule {
    shared: Arc<Shared>,
}

#[derive(Debug)]
struct Shared {
    module: Module,
    /// Every callee of the module, resolved on the first call.
    callees: OnceLock<callee::CalleeTable>,
}

impl std::ops::Deref for ValidatedModule {
    type Target = Module;

    fn deref(&self) -> &Module {
        self.as_module()
    }
}

impl ValidatedModule {
    #[must_use]
    pub fn as_module(&self) -> &Module {
        &self.shared.module
    }

    /// Every callee of the module, resolved once for all who share it.
    #[must_use]
    pub fn callees(&self) -> &callee::CalleeTable {
        self.shared
            .callees
            .get_or_init(|| callee::CalleeTable::new(&self.shared.module))
    }

    #[must_use]
    pub fn into_module(self) -> Module {
        match Arc::try_unwrap(self.shared) {
            Ok(only) => only.module,
            Err(shared) => shared.module.clone(),
        }
    }
}

/// Constructs the stable language-level diagnostic for malformed IR.
pub(crate) fn invalid_ir(message: impl Into<String>, span: Span) -> Diagnostic {
    Diagnostic::structured(
        DiagId::INVALID_IR,
        vec![("detail".into(), message.into().into())],
        vec![Label {
            span,
            style: LabelStyle::Primary,
            text: None,
        }],
    )
    .expect("invalid IR diagnostic schema is registered")
}

/// Proves that a module satisfies the language-level IR contract.
///
/// # Errors
///
/// Returns `INVALID_IR` when the module is not well formed.
pub fn validate_module(mut module: Module) -> Result<ValidatedModule, Diagnostic> {
    held_members::state_held_members(&mut module);
    validate(&module)?;
    let callees = OnceLock::new();
    Ok(ValidatedModule {
        shared: Arc::new(Shared { module, callees }),
    })
}

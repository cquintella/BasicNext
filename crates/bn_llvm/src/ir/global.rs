// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Global variables and constants of an LLVM module: linkage, attributes,
//! type and initializer.

use std::fmt;

use super::{operands::LlvmOperand, types::LlvmType};

/// How a global is linked.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Linkage {
    /// Visible to other modules (no keyword).
    Default,
    /// `private`: this module only, no symbol.
    Private,
    /// `internal`: this module only, with a local symbol.
    Internal,
    /// `external`: defined elsewhere; the global has no initializer.
    External,
}

/// What a global is.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum GlobalKind {
    /// A variable or constant with its own storage.
    Storage,
    /// `alias`: another name for the address `init` computes (a constant
    /// `getelementptr` into a global); `ty` is the aliased type.
    Alias,
}

/// A global: `@name = [linkage] [thread_local] [unnamed_addr] global|constant
/// <type> [initializer]`.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct LlvmGlobal {
    pub name: String,
    pub linkage: Linkage,
    pub thread_local: bool,
    pub unnamed_addr: bool,
    pub constant: bool,
    pub ty: LlvmType,
    pub init: Option<LlvmOperand>,
    /// `align N` when the value's address is significant (a STRING header).
    pub align: Option<u32>,
    /// A global with storage, or an alias of an address.
    pub kind: GlobalKind,
}

/// Alignment of a static STRING header (`[i64 count][i64 len][bytes]`).
const STRING_GLOBAL_ALIGNMENT: u32 = 8;
/// Bit pattern of `u64::MAX`: an immortal buffer.
const IMMORTAL_REF_COUNT_BITS: i64 = -1;

impl LlvmGlobal {
    /// A mutable global with an initializer and default linkage.
    #[must_use]
    pub(crate) fn variable(name: impl Into<String>, ty: LlvmType, init: LlvmOperand) -> Self {
        Self {
            name: name.into(),
            linkage: Linkage::Default,
            thread_local: false,
            unnamed_addr: false,
            constant: false,
            ty,
            init: Some(init),
            align: None,
            kind: GlobalKind::Storage,
        }
    }

    /// A private constant whose address says nothing: LLVM may join it with an
    /// equal one.
    #[must_use]
    pub(crate) fn private_constant(
        name: impl Into<String>,
        ty: LlvmType,
        init: LlvmOperand,
    ) -> Self {
        Self {
            linkage: Linkage::Private,
            unnamed_addr: true,
            constant: true,
            ..Self::variable(name, ty, init)
        }
    }

    /// A private C string constant: `private [unnamed_addr] constant
    /// [N x i8] c"..."`, the bytes ending with their NUL.
    #[must_use]
    pub(crate) fn c_string(name: impl Into<String>, bytes: Vec<u8>, unnamed_addr: bool) -> Self {
        let ty = LlvmType::Array(bytes.len(), Box::new(LlvmType::I8));
        Self {
            name: name.into(),
            linkage: Linkage::Private,
            thread_local: false,
            unnamed_addr,
            constant: true,
            ty,
            init: Some(LlvmOperand::ConstBytes(bytes)),
            align: None,
            kind: GlobalKind::Storage,
        }
    }

    /// A private constant holding `text` and its terminating NUL.
    #[must_use]
    pub(crate) fn text(name: impl Into<String>, text: &str, unnamed_addr: bool) -> Self {
        let bytes = text.bytes().chain(std::iter::once(0)).collect();
        Self::c_string(name, bytes, unnamed_addr)
    }

    /// A static STRING: immortal count, byte length, payload and trailing NUL.
    /// The value pointer is 16 bytes into this global.
    ///
    /// # Panics
    ///
    /// Panics when the byte length does not fit in `i64`. A source string
    /// that large is not a program this compiler accepts.
    #[must_use]
    pub(crate) fn string_literal(name: impl Into<String>, text: &str, unnamed_addr: bool) -> Self {
        let mut payload: Vec<u8> = text.bytes().collect();
        payload.push(0);
        let len = i64::try_from(payload.len() - 1).unwrap_or_else(|_| {
            panic!("{}", bn_catalog::text("llvm", "msg.string_length_fits_i64"))
        });
        let array = LlvmType::Array(payload.len(), Box::new(LlvmType::I8));
        let ty = LlvmType::struct_of([LlvmType::I64, LlvmType::I64, array.clone()]);
        let init = LlvmOperand::ConstStruct(vec![
            (LlvmType::I64, LlvmOperand::int(IMMORTAL_REF_COUNT_BITS)),
            (LlvmType::I64, LlvmOperand::int(len)),
            (array, LlvmOperand::ConstBytes(payload)),
        ]);
        Self {
            name: name.into(),
            linkage: Linkage::Private,
            thread_local: false,
            unnamed_addr,
            constant: true,
            ty,
            init: Some(init),
            align: Some(STRING_GLOBAL_ALIGNMENT),
            kind: GlobalKind::Storage,
        }
    }

    /// A private alias: `@name = private alias <ty>, ptr <target>`, the
    /// address `target` computes.
    #[must_use]
    pub(crate) fn alias(name: impl Into<String>, ty: LlvmType, target: LlvmOperand) -> Self {
        Self {
            name: name.into(),
            linkage: Linkage::Private,
            thread_local: false,
            unnamed_addr: false,
            constant: false,
            ty,
            init: Some(target),
            align: None,
            kind: GlobalKind::Alias,
        }
    }

    /// A global defined in another module.
    #[must_use]
    pub(crate) fn external(name: impl Into<String>, ty: LlvmType) -> Self {
        Self {
            name: name.into(),
            linkage: Linkage::External,
            thread_local: false,
            unnamed_addr: false,
            constant: false,
            ty,
            init: None,
            align: None,
            kind: GlobalKind::Storage,
        }
    }

    #[must_use]
    pub(crate) const fn with_linkage(mut self, linkage: Linkage) -> Self {
        self.linkage = linkage;
        self
    }

    #[must_use]
    pub(crate) const fn thread_local(mut self) -> Self {
        self.thread_local = true;
        self
    }
}

impl fmt::Display for LlvmGlobal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let name = self.name.strip_prefix('@').unwrap_or(&self.name);
        write!(f, "@{name} = ")?;
        if self.kind == GlobalKind::Alias {
            let target = self.init.as_ref().unwrap_or(&LlvmOperand::Null);
            return write!(f, "private alias {}, ptr {target}", self.ty);
        }
        match self.linkage {
            Linkage::Default => {}
            Linkage::Private => write!(f, "private ")?,
            Linkage::Internal => write!(f, "internal ")?,
            Linkage::External => write!(f, "external ")?,
        }
        if self.thread_local {
            write!(f, "thread_local ")?;
        }
        if self.unnamed_addr {
            write!(f, "unnamed_addr ")?;
        }
        let kind = if self.constant { "constant" } else { "global" };
        write!(f, "{kind} {}", self.ty)?;
        if let Some(init) = &self.init {
            write!(f, " {init}")?;
        }
        if let Some(align) = self.align {
            write!(f, ", align {align}")?;
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "global_tests.rs"]
mod tests;

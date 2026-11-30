//! Static visibility of a class member.

#![allow(clippy::wildcard_imports)]
use super::*;

/// Static visibility of a class member (0.5.2 O3 adds `Protected`).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum MemberVisibility {
    Public,
    /// The declaring class and classes that `EXTENDS` it.
    Protected,
    Private,
}

impl MemberVisibility {
    pub(super) fn of(kind: DeclarationKind, visibility: Option<crate::ast::Visibility>) -> Self {
        if kind != DeclarationKind::Class {
            return Self::Public;
        }
        match visibility {
            Some(crate::ast::Visibility::Public) => Self::Public,
            Some(crate::ast::Visibility::Protected) => Self::Protected,
            Some(crate::ast::Visibility::Private) | None => Self::Private,
        }
    }
}

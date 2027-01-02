// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! What a program uses of `HOST`, and where it imports it.

#![allow(clippy::wildcard_imports)]
use super::*;

/// The first use of each host capability `model` resolved, through
/// `HOST.` or an alias, with or without `IMPORT` (0.7.md, "Host
/// capabilities"); an import nothing names is not a use.
pub(crate) fn host_uses(model: &SemanticModel) -> bn_ir::HostUses {
    let mut uses = bn_ir::HostUses::default();
    for expression in &model.expressions {
        let slot = match expression.ty {
            Type::HostClock => &mut uses.clock,
            Type::HostRandom => &mut uses.random,
            Type::HostConsole => &mut uses.console,
            Type::HostKeyboard => &mut uses.keyboard,
            Type::HostFileSystem => &mut uses.filesystem,
            Type::HostNet => &mut uses.net,
            Type::HostExec => &mut uses.exec,
            Type::HostEnv => &mut uses.env,
            _ => continue,
        };
        slot.get_or_insert(expression.span);
    }
    uses
}

/// `first` with the uses `other` adds where `first` has none.
pub(crate) fn merged_uses(first: &bn_ir::HostUses, other: &bn_ir::HostUses) -> bn_ir::HostUses {
    bn_ir::HostUses {
        clock: first.clock.or(other.clock),
        random: first.random.or(other.random),
        console: first.console.or(other.console),
        keyboard: first.keyboard.or(other.keyboard),
        filesystem: first.filesystem.or(other.filesystem),
        net: first.net.or(other.net),
        exec: first.exec.or(other.exec),
        env: first.env.or(other.env),
    }
}

pub(crate) fn filesystem_import_span(program: &Program) -> Option<Span> {
    program.items.iter().find_map(|item| match item {
        Item::Import { path, span, .. }
            if path.len() == 2 && path[0] == "HOST" && path[1] == "FileSystem" =>
        {
            Some(*span)
        }
        _ => None,
    })
}

pub(crate) fn console_import_span(program: &Program) -> Option<Span> {
    program.items.iter().find_map(|item| match item {
        Item::Import { path, span, .. }
            if path.len() == 2 && path[0] == "HOST" && path[1] == "Console" =>
        {
            Some(*span)
        }
        _ => None,
    })
}

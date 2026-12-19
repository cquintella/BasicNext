// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! A program's capability ceiling (0.7.md, "Capabilities a native library
//! uses"): the one function every backend builds it with, so `bni` and `bnc`
//! never disagree on what a program or its libraries may reach.

use bn_capability::{Capability, CapabilitySet};

use crate::{Constant, Instruction, Module};

/// The capabilities the program may exercise: those it imports, those it uses
/// qualified (`HOST.Console.Beep()`, `HOST.Clock.Now()`), and the `uses` records
/// of the binding descriptors of the native libraries it imports.
#[must_use]
pub fn capability_ceiling(module: &Module) -> CapabilitySet {
    let mut ceiling = CapabilitySet::EMPTY;
    for instruction in module
        .functions
        .iter()
        .flat_map(|function| &function.blocks)
        .flat_map(|block| &block.instructions)
    {
        match instruction {
            Instruction::Constant {
                value: Constant::HostConsole,
                ..
            } => ceiling = ceiling.with(Capability::Console),
            Instruction::Constant {
                value: Constant::Type(name),
                ..
            } if name == Capability::Clock.name() => ceiling = ceiling.with(Capability::Clock),
            Instruction::Constant {
                value: Constant::Function(name),
                ..
            } if name == bn_types::HOST_CONFIG_SET => {
                ceiling = ceiling.with(Capability::FileSystem);
            }
            _ => {}
        }
    }
    // The capabilities the program uses directly, through optional `IMPORT`
    // aliases, or through imported native libraries whose `.binding` declares
    // `uses <Capability>`. Runtime `bnconfig.toml` still narrows or denies
    // these capabilities at startup.
    let uses = &module.host_uses;
    for (used, capability) in [
        (uses.clock, Capability::Clock),
        (uses.random, Capability::Random),
        (uses.exec, Capability::Exec),
        (uses.env, Capability::Env),
        (uses.console.or(module.console_import), Capability::Console),
        (uses.keyboard, Capability::Keyboard),
        (
            uses.filesystem.or(module.filesystem_import),
            Capability::FileSystem,
        ),
        (uses.net, Capability::Net),
    ] {
        if used.is_some() {
            ceiling = ceiling.with(capability);
        }
    }
    let mut tables = module.library_bindings.iter().collect::<Vec<_>>();
    tables.sort_by_key(|(id, _)| id.0);
    for (_, table) in tables {
        for capability in &table.uses {
            match capability.as_str() {
                "Clock" => ceiling = ceiling.with(Capability::Clock),
                "Console" => ceiling = ceiling.with(Capability::Console),
                "Keyboard" => ceiling = ceiling.with(Capability::Keyboard),
                "FileSystem" => ceiling = ceiling.with(Capability::FileSystem),
                "Net" => ceiling = ceiling.with(Capability::Net),
                "Random" => ceiling = ceiling.with(Capability::Random),
                "Exec" => ceiling = ceiling.with(Capability::Exec),
                "Env" => ceiling = ceiling.with(Capability::Env),
                _ => {}
            }
        }
    }
    if !module.library_modules.is_empty() {
        ceiling = ceiling.with(Capability::LibraryDispatch);
    }
    ceiling
}

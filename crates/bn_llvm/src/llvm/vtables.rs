// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! The class descriptor of a compiled program (BDFL decision, 2026-12-05): `@.bn_vt_<C>` holds a
//! table of function pointers, then the class name; `@.bn_cls_<C>`, what an
//! object header stores, is an alias of the name inside it, so `bn_rt`
//! reads the name as before. Slot `k` sits `8 * (k + 1)` bytes before the
//! name: slot 0 is the destruction (`bn_arc_destroy`), then each method two
//! or more classes of the hierarchy declare, by name, the same slot for
//! every class with the same root. A virtual call and the destruction are
//! one indexed load, whatever the number of classes.

use std::collections::{BTreeMap, BTreeSet};

use bn_ir::{FunctionKind, Module};

use crate::ir::{LlvmGlobal, LlvmOperand, LlvmType};
use crate::{llvm_function_symbol, sanitize_symbol};

/// The slot of the destruction in every table.
pub(crate) const DESTROY_SLOT: usize = 0;

/// Bytes of one table entry (a function pointer).
const SLOT_BYTES: i64 = 8;

/// The class at the top of `class`'s hierarchy.
fn root<'a>(module: &'a Module, class: &'a str) -> &'a str {
    module
        .class_model
        .ancestors(class)
        .last()
        .copied()
        .unwrap_or(class)
}

/// The methods of the hierarchy under `root` that get a slot: the names two
/// or more of its classes declare, in name order.
fn method_slots<'a>(module: &'a Module, root_class: &str) -> Vec<&'a str> {
    let mut declared = BTreeMap::<&str, usize>::new();
    for function in &module.functions {
        if function.kind != FunctionKind::User {
            continue;
        }
        let Some(owner) = function.owner.as_deref() else {
            continue;
        };
        if root(module, owner) != root_class {
            continue;
        }
        if let Some((_, method)) = function.name.rsplit_once('.') {
            *declared.entry(method).or_default() += 1;
        }
    }
    declared
        .into_iter()
        .filter(|(_, count)| *count > 1)
        .map(|(method, _)| method)
        .collect()
}

/// The slot of `method` in the table of `class` (and of every class with
/// the same root), when it has one.
pub(crate) fn method_slot(module: &Module, class: &str, method: &str) -> Option<usize> {
    method_slots(module, root(module, class))
        .iter()
        .position(|declared| *declared == method)
        .map(|index| index + 1)
}

/// The byte offset of `slot` from the class name an object header holds.
pub(crate) fn slot_offset(slot: usize) -> i64 {
    let slot = i64::try_from(slot).unwrap_or(i64::MAX / SLOT_BYTES - 1);
    -SLOT_BYTES * (slot + 1)
}

/// Emits the descriptor of `class`: its table, then its name, and the alias
/// `@.bn_cls_<C>` of the name. `destroy` is the class's destruction, when it
/// has one; a method entry names a function only if it is `emitted`, else it
/// is null (no call of it is reachable).
pub(crate) fn emit_descriptor(
    text: &mut crate::ir::LlvmModule,
    module: &Module,
    class: &str,
    emitted: &BTreeSet<&str>,
    destroy: Option<&str>,
) {
    let mut slots = vec![destroy.map(str::to_owned)];
    for method in method_slots(module, root(module, class)) {
        slots.push(
            bn_ir::dispatch::resolve_method(module, class, method)
                .filter(|function| emitted.contains(function))
                .map(llvm_function_symbol),
        );
    }
    let entries = slots
        .into_iter()
        .rev()
        .map(|symbol| {
            (
                LlvmType::Ptr,
                symbol.map_or(LlvmOperand::Null, LlvmOperand::global),
            )
        })
        .collect::<Vec<_>>();
    let table_ty = LlvmType::Array(entries.len(), Box::new(LlvmType::Ptr));
    let name = class.bytes().chain(std::iter::once(0)).collect::<Vec<_>>();
    let name_ty = LlvmType::Array(name.len(), Box::new(LlvmType::I8));
    let ty = LlvmType::struct_of([table_ty.clone(), name_ty.clone()]);
    let symbol = sanitize_symbol(class);
    let table = format!(".bn_vt_{symbol}");
    text.global(LlvmGlobal {
        name: table.clone(),
        linkage: crate::ir::Linkage::Private,
        thread_local: false,
        unnamed_addr: false,
        constant: true,
        ty: ty.clone(),
        init: Some(LlvmOperand::ConstStruct(vec![
            (table_ty, LlvmOperand::ConstArray(entries)),
            (name_ty, LlvmOperand::ConstBytes(name)),
        ])),
        align: Some(8),
        kind: crate::ir::GlobalKind::Storage,
    });
    text.global(LlvmGlobal::alias(
        format!(".bn_cls_{symbol}"),
        LlvmType::I8,
        LlvmOperand::ConstGep {
            element: ty,
            base: table,
            indices: vec![
                (LlvmType::I32, LlvmOperand::int(0)),
                (LlvmType::I32, LlvmOperand::int(1)),
            ],
        },
    ));
}

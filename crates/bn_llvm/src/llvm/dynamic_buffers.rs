// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

// The heap buffers that instructions own for the vectors of computed
// dimensions they make, and the copy of an alternative that holds one.
#![allow(clippy::too_many_arguments)]
use bn_ir::{BlockId, Module, ValueId};
use bn_types::Type;
use bn_types::alternatives::member_code;

use crate::general_alternative::{general_alternative, layout};
use crate::ir::{
    BinaryOp, CastOp, ICmpCond, InstSink as _, LlvmInst as I, LlvmModule, LlvmOperand as O,
    LlvmType as T,
};
use crate::layout::{struct_owner, vector_ty};
use crate::{EmissionState, LoweringAnalysis, emission1_dynamic, struct_elements, vectors};

/// The buffer of one vector: a slot with its elements, one with its rows for
/// two or more dimensions, and one with its length for `STRUCT` elements.
pub(crate) struct Buffer<'a> {
    tag: String,
    ty: &'a Type,
}

/// A slot of a buffer, with its type and its empty content.
type Slot = (String, T, O);

/// The members of `ty` with a computed dimension.
pub(crate) fn members(ty: &Type) -> impl Iterator<Item = &Type> {
    general_alternative(ty)
        .into_iter()
        .flatten()
        .filter(|member| vectors::is_dynamic_vector(member))
}

/// Whether `ty` is an alternative with a member of computed dimensions, in a
/// native form or not.
pub(crate) fn has_member(ty: &Type) -> bool {
    matches!(ty, Type::Alternative(members) if members.iter().any(vectors::is_dynamic_vector))
}

/// The buffers of the function under `analysis`, in the order of their values.
/// A copy of an alternative has two for each member: a store gives back the
/// content it replaces, which the copy of the turn before of a loop may own.
pub(crate) fn of<'a>(analysis: &'a LoweringAnalysis<'_>) -> Vec<Buffer<'a>> {
    let mut owners: Vec<ValueId> = analysis.dynamic_vector_buffers.iter().copied().collect();
    owners.sort_by_key(|value| value.0);
    let mut buffers = Vec::new();
    for value in owners {
        let Some(ty) = analysis.values.get(&value) else {
            continue;
        };
        if vectors::is_dynamic_vector(ty) {
            let tag = value.0.to_string();
            buffers.push(Buffer { tag, ty });
        }
        for (index, ty) in members(ty).enumerate() {
            let (tag, kept) = (Buffer::member(value, index), Buffer::kept(value, index));
            buffers.extend([Buffer { tag, ty }, Buffer { tag: kept, ty }]);
        }
    }
    buffers
}

impl Buffer<'_> {
    fn member(value: ValueId, index: usize) -> String {
        format!("{}m{index}", value.0)
    }

    fn kept(value: ValueId, index: usize) -> String {
        format!("{}k{index}", value.0)
    }

    pub(crate) fn elements_slot(tag: &str) -> String {
        format!("dynvecowned{tag}")
    }

    pub(crate) fn rows_slot(tag: &str) -> String {
        format!("dynvecrows{tag}")
    }

    pub(crate) fn length_slot(tag: &str) -> String {
        format!("dynveclen{tag}")
    }

    pub(crate) fn slots(&self, module: &Module) -> Vec<Slot> {
        let tag = &self.tag;
        let mut slots = vec![(Self::elements_slot(tag), T::Ptr, O::null())];
        if crate::dynamic_shapes::rank(self.ty) > 1 {
            slots.push((Self::rows_slot(tag), T::Ptr, O::null()));
        }
        if self.owner(module).is_some() {
            slots.push((Self::length_slot(tag), T::I64, O::int(0)));
        }
        slots
    }

    /// The `STRUCT` of the elements.
    fn owner(&self, module: &Module) -> Option<String> {
        match self.ty {
            Type::Vector { element, .. } => struct_owner(module, element),
            _ => None,
        }
    }

    /// Frees what the buffer holds, and leaves its slots as they were.
    pub(crate) fn emit_free(&self, text: &mut LlvmModule, module: &Module) {
        let tag = &self.tag;
        let mut load = |ty: T, slot: String| {
            let held = format!("dynvecheld{}", text.fresh_tag());
            text.assign(&held, I::load(ty, O::reg(slot)));
            O::reg(held)
        };
        let elements = load(T::Ptr, Self::elements_slot(tag));
        if crate::dynamic_shapes::rank(self.ty) > 1 {
            let rows = load(T::Ptr, Self::rows_slot(tag));
            vectors::free(text, rows);
        }
        if let Some(owner) = self.owner(module) {
            let held = format!("dynvecheld{}", text.fresh_tag());
            text.assign(&held, I::load(T::I64, O::reg(Self::length_slot(tag))));
            struct_elements::emit_dynamic_free(text, &owner, elements, O::reg(held));
        } else {
            vectors::free(text, elements);
        }
    }
}

/// Makes room for the next copy of the member `index`: frees the buffer kept
/// until now, and keeps the current one.
fn emit_keep(text: &mut LlvmModule, module: &Module, value: ValueId, index: usize, ty: &Type) {
    let current = Buffer {
        tag: Buffer::member(value, index),
        ty,
    };
    let kept = Buffer {
        tag: Buffer::kept(value, index),
        ty,
    };
    kept.emit_free(text, module);
    for ((from, slot, empty), (to, ..)) in current.slots(module).into_iter().zip(kept.slots(module))
    {
        let moved = format!("dynveckeep{}", text.fresh_tag());
        text.assign(&moved, I::load(slot.clone(), O::reg(&from)));
        text.emit(I::store(slot.clone(), O::reg(moved), O::reg(to)));
        text.emit(I::store(slot, empty, O::reg(from)));
    }
}

/// The vector value in the content `held` of an alternative.
fn emit_fat(text: &mut LlvmModule, held: &O) -> O {
    let tag = text.fresh_tag();
    let r = |name: &str| O::reg(format!("dynalt{name}{tag}"));
    let pointer = I::extract(layout(), held.clone(), 1);
    text.assign(format!("dynaltptr{tag}"), pointer);
    let payload = I::extract(layout(), held.clone(), 2);
    text.assign(format!("dynaltpayload{tag}"), payload);
    let length = I::cast(CastOp::Trunc, T::I64, r("payload"), T::I32);
    text.assign(format!("dynaltlength{tag}"), length);
    vectors::emit_fat(
        text,
        format!("dynalthalf{tag}"),
        format!("dynaltfat{tag}"),
        r("ptr"),
        r("length"),
    );
    r("fat")
}

/// Whether the alternative value `held` holds the member of this `code`.
fn emit_holds(text: &mut LlvmModule, held: &O, code: u32) -> O {
    let tag = text.fresh_tag();
    let (kind, holds) = (format!("dynaltkind{tag}"), format!("dynaltholds{tag}"));
    text.assign(&kind, I::extract(layout(), held.clone(), 0));
    let code = O::uint(u64::from(code));
    text.assign(&holds, I::icmp(ICmpCond::Eq, T::I32, O::reg(kind), code));
    O::reg(holds)
}

/// The vector in `v{value}` that a check of dimensions compares, and whether
/// it holds that vector: an alternative with another content gives an empty
/// one, and any other value none.
pub(crate) fn emit_compared(
    text: &mut LlvmModule,
    analysis: &LoweringAnalysis<'_>,
    value: ValueId,
    compared: Option<&[Type]>,
) -> Option<(O, O)> {
    let held = O::reg(format!("v{}", value.0));
    let ty = analysis.values.get(&value)?;
    if matches!(ty, Type::Vector { .. }) {
        return Some((held, O::bool(true)));
    }
    general_alternative(ty)?;
    let Some(compared) = compared else {
        return Some((emit_fat(text, &held), O::bool(true)));
    };
    let mut holds = O::bool(false);
    for member in compared {
        let code = member_code(member)?;
        let one = emit_holds(text, &held, code);
        let any = format!("dynaltany{}", text.fresh_tag());
        text.assign(&any, I::binary(BinaryOp::Or, T::I1, holds, one));
        holds = O::reg(any);
    }
    let fat = emit_fat(text, &held);
    let compared = format!("dynaltcompared{}", text.fresh_tag());
    text.assign(
        &compared,
        I::select(holds.clone(), vector_ty(), fat, O::zero_initializer()),
    );
    Some((O::reg(compared), holds))
}

/// `v{destination}`: `source` as a value of the alternative `ty`, whose vector
/// of computed dimensions, if it holds one, lies in a buffer of this copy.
pub(crate) fn lower_alternative_copy(
    text: &mut LlvmModule,
    module: &Module,
    analysis: &LoweringAnalysis<'_>,
    block_id: BlockId,
    destination: ValueId,
    source: ValueId,
    ty: &Type,
    state: &mut EmissionState,
) {
    let dest = destination.0;
    let from = analysis.values.get(&source).expect("validated copy source");
    let held = crate::coercions::coerce_to_type(text, module, source, from, ty);
    let slot = format!("dynaltcopy{dest}");
    text.entry_alloca(&slot, layout());
    text.emit(I::store(layout(), held.clone(), O::reg(&slot)));
    for (index, member) in members(ty).enumerate() {
        let code = member_code(member).expect("validated vector member");
        let holds = emit_holds(text, &held, code);
        let (copy, next) = (
            format!("dynaltdo{dest}_{index}"),
            format!("dynaltnext{dest}_{index}"),
        );
        text.emit(I::cond_br(holds, &copy, &next));
        state.control_flow.label(text, copy);
        emit_keep(text, module, destination, index, member);
        let fat = emit_fat(text, &held);
        let tag = Buffer::member(destination, index);
        emission1_dynamic::lower_dynamic_copy(text, module, block_id, &tag, &fat, member, state);
        let (pointer, moved) = (format!("dynaltnew{tag}"), format!("dynaltmoved{tag}"));
        let copied = O::reg(format!("v{tag}"));
        text.assign(&pointer, I::extract(vector_ty(), copied, 0));
        text.assign(
            &moved,
            I::insert(layout(), held.clone(), T::Ptr, O::reg(pointer), 1),
        );
        text.emit(I::store(layout(), O::reg(moved), O::reg(&slot)));
        text.emit(I::Br { dest: next.clone() });
        state.control_flow.label(text, next);
    }
    text.assign(format!("v{dest}"), I::load(layout(), O::reg(slot)));
}

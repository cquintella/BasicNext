// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! The storage of one call frame: the SSA values, indexed by their dense
//! `ValueId`, and the bindings, keyed by `SymbolId` with a hasher made for
//! compiler-assigned integer ids (every instruction reads
//! or writes them, and `SipHash` was the largest cost of the interpreter).

use std::collections::{HashMap, HashSet};
use std::hash::{BuildHasherDefault, Hasher};

use bn_diag::Diagnostic;
use bn_ir::{BasicBlock, BlockId, Function, SymbolId, ValueId};
use bn_source::Span;
use bn_types::{FloatType, IntegerType};
use bn_value::Value;

use crate::diagnostics::runtime_error;

/// The SSA values of a frame. `ValueId`s are dense from zero within a
/// function (the lowering counts them), so a vector indexed by the id holds
/// them; a slot is `None` until its instruction runs.
#[derive(Debug, Default)]
pub(crate) struct ValueSlots {
    slots: Vec<Option<Value>>,
}

impl ValueSlots {
    #[inline]
    fn slot(id: ValueId) -> usize {
        id.0 as usize
    }

    #[inline]
    pub(crate) fn has(&self, id: ValueId) -> bool {
        self.slots.get(Self::slot(id)).is_some_and(Option::is_some)
    }

    #[inline]
    pub(crate) fn get(&self, id: ValueId) -> Option<&Value> {
        self.slots.get(Self::slot(id)).and_then(Option::as_ref)
    }

    #[inline]
    pub(crate) fn get_mut(&mut self, id: ValueId) -> Option<&mut Value> {
        self.slots.get_mut(Self::slot(id)).and_then(Option::as_mut)
    }

    /// Stores `value` in `id`'s slot, returning what the slot held.
    pub(crate) fn insert(&mut self, id: ValueId, value: Value) -> Option<Value> {
        let slot = Self::slot(id);
        if slot >= self.slots.len() {
            self.slots.resize_with(slot + 1, || None);
        }
        self.slots[slot].replace(value)
    }

    /// Writes an integer directly into `id`'s slot, overwriting in place when
    /// the slot already holds an integer so `Drop` on `Value` is skipped.
    #[inline]
    pub(crate) fn set_int(&mut self, id: ValueId, value: i128, kind: IntegerType) {
        let slot = Self::slot(id);
        if let Some(Some(Value::Integer(dst_val, dst_kind))) = self.slots.get_mut(slot) {
            *dst_val = value;
            *dst_kind = kind;
            return;
        }
        self.insert(id, Value::Integer(value, kind));
    }

    /// Writes a float directly into `id`'s slot, overwriting in place when
    /// the slot already holds a float.
    #[inline]
    pub(crate) fn set_float(&mut self, id: ValueId, value: f64, kind: FloatType) {
        let slot = Self::slot(id);
        if let Some(Some(Value::Float(dst_val, dst_kind))) = self.slots.get_mut(slot) {
            *dst_val = value;
            *dst_kind = kind;
            return;
        }
        self.insert(id, Value::Float(value, kind));
    }

    /// Writes a boolean directly into `id`'s slot, overwriting in place when
    /// the slot already holds a boolean.
    #[inline]
    pub(crate) fn set_bool(&mut self, id: ValueId, value: bool) {
        let slot = Self::slot(id);
        if let Some(Some(Value::Boolean(dst_val))) = self.slots.get_mut(slot) {
            *dst_val = value;
            return;
        }
        self.insert(id, Value::Boolean(value));
    }

    /// Empties every slot and keeps the capacity, for the next call.
    pub(crate) fn clear(&mut self) {
        self.slots.clear();
    }
}

/// Number of consecutive `SymbolId`s kept in a frame's direct-indexed table
/// before falling back to the overflow hash map.
const SYMBOL_WINDOW: u32 = 256;

/// The local bindings of one call frame.
///
/// Within a single function, compiler-assigned `SymbolId`s are allocated in a
/// tight contiguous range, so a small base-offset vector serves almost every
/// `Load` and `Store` in O(1) without hashing; bindings outside that window
/// (such as REPL session bindings) fall back to `overflow`.
#[derive(Debug, Default)]
pub(crate) struct SymbolSlots {
    base: u32,
    slots: Vec<Option<Value>>,
    overflow: IdMap<SymbolId, Value>,
}

impl SymbolSlots {
    #[inline]
    fn window_index(&self, id: SymbolId) -> Option<usize> {
        let idx = id.0.wrapping_sub(self.base) as usize;
        if idx < self.slots.len() {
            Some(idx)
        } else {
            None
        }
    }

    #[inline]
    pub(crate) fn get(&self, id: SymbolId) -> Option<&Value> {
        let idx = id.0.wrapping_sub(self.base) as usize;
        if let Some(slot) = self.slots.get(idx) {
            return slot.as_ref();
        }
        if self.overflow.is_empty() {
            None
        } else {
            self.overflow.get(&id)
        }
    }

    #[inline]
    pub(crate) fn get_mut(&mut self, id: SymbolId) -> Option<&mut Value> {
        let idx = id.0.wrapping_sub(self.base) as usize;
        if let Some(slot) = self.slots.get_mut(idx) {
            return slot.as_mut();
        }
        if self.overflow.is_empty() {
            None
        } else {
            self.overflow.get_mut(&id)
        }
    }

    pub(crate) fn insert(&mut self, id: SymbolId, value: Value) -> Option<Value> {
        if self.slots.is_empty() && id.0 <= u32::MAX - SYMBOL_WINDOW {
            self.base = id.0;
            self.slots.push(Some(value));
            return None;
        }
        if !self.slots.is_empty()
            && let Some(offset) = id.0.checked_sub(self.base)
            && offset < SYMBOL_WINDOW
        {
            let index = offset as usize;
            if index >= self.slots.len() {
                self.slots.resize_with(index + 1, || None);
            }
            return self.slots[index].replace(value);
        }
        self.overflow.insert(id, value)
    }

    /// Writes an integer directly into `id`'s binding, overwriting in place
    /// when the binding already holds an integer.
    #[inline]
    pub(crate) fn set_int(&mut self, id: SymbolId, value: i128, kind: IntegerType) {
        let idx = id.0.wrapping_sub(self.base) as usize;
        if let Some(Some(Value::Integer(dst_val, dst_kind))) = self.slots.get_mut(idx) {
            *dst_val = value;
            *dst_kind = kind;
            return;
        }
        self.insert(id, Value::Integer(value, kind));
    }

    pub(crate) fn remove(&mut self, id: SymbolId) -> Option<Value> {
        if let Some(index) = self.window_index(id) {
            return self.slots.get_mut(index).and_then(Option::take);
        }
        if self.overflow.is_empty() {
            None
        } else {
            self.overflow.remove(&id)
        }
    }

    pub(crate) fn extend<I: IntoIterator<Item = (SymbolId, Value)>>(&mut self, iter: I) {
        for (id, value) in iter {
            self.insert(id, value);
        }
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = (SymbolId, &Value)> {
        let base = self.base;
        let dense = self
            .slots
            .iter()
            .enumerate()
            .filter_map(move |(index, slot)| {
                let id = SymbolId(base + u32::try_from(index).expect("window fits u32"));
                slot.as_ref().map(|value| (id, value))
            });
        let overflow = self.overflow.iter().map(|(id, value)| (*id, value));
        dense.chain(overflow)
    }

    pub(crate) fn drain_into(&mut self, target: &mut HashMap<SymbolId, Value>) {
        let base = self.base;
        for (index, slot) in self.slots.drain(..).enumerate() {
            if let Some(value) = slot {
                let id = SymbolId(base + u32::try_from(index).expect("window fits u32"));
                target.insert(id, value);
            }
        }
        #[expect(
            clippy::iter_over_hash_type,
            reason = "inserts into a map: the order changes nothing"
        )]
        for (id, value) in self.overflow.drain() {
            target.insert(id, value);
        }
        self.base = 0;
    }

    pub(crate) fn clear(&mut self) {
        self.slots.clear();
        self.overflow.clear();
        self.base = 0;
    }
}

/// The multiplier of `IdHasher`: the odd 64-bit constant nearest to
/// 2^64 / φ, which spreads consecutive ids over the hash range.
const ID_HASH_MULTIPLIER: u64 = 0x9E37_79B9_7F4A_7C15;

/// A hasher for compiler-assigned integer ids. The keys never come from a
/// program's input, so the chosen-key resistance of `SipHash` buys nothing here.
#[derive(Debug, Default)]
pub(crate) struct IdHasher {
    hash: u64,
}

impl IdHasher {
    fn add(&mut self, word: u64) {
        self.hash = (self.hash.rotate_left(5) ^ word).wrapping_mul(ID_HASH_MULTIPLIER);
    }
}

impl Hasher for IdHasher {
    fn finish(&self) -> u64 {
        self.hash
    }

    fn write(&mut self, bytes: &[u8]) {
        for byte in bytes {
            self.add(u64::from(*byte));
        }
    }

    fn write_u32(&mut self, word: u32) {
        self.add(u64::from(word));
    }

    fn write_u64(&mut self, word: u64) {
        self.add(word);
    }
}

/// A map keyed by compiler-assigned ids (`SymbolId`).
pub(crate) type IdMap<K, V> = HashMap<K, V, BuildHasherDefault<IdHasher>>;

/// A set of compiler-assigned ids (`SymbolId`).
pub(crate) type IdSet<K> = HashSet<K, BuildHasherDefault<IdHasher>>;

/// The bindings and values of one call.
type FrameStorage = (SymbolSlots, ValueSlots);

/// How many returned frames the pool keeps: enough for the call depth of
/// ordinary programs, without holding a deep recursion's memory afterwards.
const FRAME_POOL_CAPACITY: usize = 64;

/// Frames of returned calls, reused so a call does not allocate its maps
/// again. A call takes a frame for itself, so nested
/// calls never share one, and a frame comes back empty: a reused slot must
/// never show a value of an earlier call.
#[derive(Debug, Default)]
pub(crate) struct FramePool {
    frames: Vec<FrameStorage>,
}

impl FramePool {
    pub(crate) fn take(&mut self) -> FrameStorage {
        self.frames.pop().unwrap_or_default()
    }

    pub(crate) fn give_back(&mut self, mut symbols: SymbolSlots, mut values: ValueSlots) {
        if self.frames.len() < FRAME_POOL_CAPACITY {
            symbols.clear();
            values.clear();
            self.frames.push((symbols, values));
        }
    }
}

pub(super) fn find_block(function: &Function, id: BlockId) -> Result<&BasicBlock, Diagnostic> {
    function
        .blocks
        .get(id.0 as usize)
        .filter(|block| block.id == id)
        .ok_or_else(|| {
            runtime_error(
                bn_diag::DiagId::INVALID_IR,
                "basic block does not exist",
                function.span,
            )
        })
}

pub(super) fn set(values: &mut ValueSlots, destination: ValueId, value: Value) {
    values.insert(destination, value);
}

pub(super) fn value(values: &ValueSlots, id: ValueId, span: Span) -> Result<&Value, Diagnostic> {
    values.get(id).ok_or_else(|| {
        runtime_error(
            bn_diag::DiagId::INVALID_IR,
            format!("value %{} is undefined", id.0),
            span,
        )
    })
}

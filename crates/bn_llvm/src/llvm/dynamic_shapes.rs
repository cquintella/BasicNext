// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

// The dimensions of vectors that have one known only at run time: how a
// value tells them, the check that two are equal, and the assignment, which
// writes the elements into the buffer that the target already owns.
#![allow(clippy::too_many_arguments)]
use bn_ir::{BlockId, Module, ValueId};
use bn_types::Type;

use super::emission1_dynamic::{self, Shape};
use crate::ir::{
    BinaryOp, CastOp, ICmpCond, InstSink as _, LlvmInst as I, LlvmModule, LlvmOperand as O,
    LlvmType as T,
};
use crate::layout::vector_ty;
use crate::traps::{self, Fact};
use crate::{EmissionState, struct_elements, vectors};

/// The largest `INTEGER`, and so the largest `LEN`.
const LARGEST: i64 = i32::MAX as i64;

/// The dimensions of one vector.
pub(crate) struct Dimensions {
    /// Each one as an `i64`.
    pub(crate) lengths: Vec<O>,
    /// The same as an array of `i32`, for `bn_rt`; `None` for one dimension.
    array: Option<O>,
}

/// What a vector of some dimensions holds, as `i64` counts that stay at
/// `LARGEST + 1` once they pass it.
pub(crate) struct Extent {
    pub(crate) elements: O,
    /// The rows of every level but the last.
    pub(crate) rows: O,
    /// The rows of each of those levels.
    levels: Vec<O>,
}

/// The number of dimensions of the vector type `ty`.
pub(crate) fn rank(ty: &Type) -> usize {
    match ty {
        Type::Vector { dimensions, .. } => dimensions.len(),
        _ => 0,
    }
}

fn rank_operand(rank: usize) -> (T, O) {
    (T::I32, O::uint(rank as u64))
}

fn part(text: &mut LlvmModule, fat: &O, index: usize) -> O {
    let name = format!("dynpart{}", text.fresh_tag());
    text.assign(&name, I::extract(vector_ty(), fat.clone(), index));
    O::reg(name)
}

/// The first element or row of the vector value `fat`.
fn data(text: &mut LlvmModule, fat: &O) -> O {
    part(text, fat, 0)
}

fn widened(text: &mut LlvmModule, value: O) -> O {
    let name = format!("dynwide{}", text.fresh_tag());
    text.assign(&name, I::cast(CastOp::ZExt, T::I32, value, T::I64));
    O::reg(name)
}

impl Dimensions {
    /// Those of a vector about to be made.
    pub(crate) fn new(text: &mut LlvmModule, lengths: Vec<O>) -> Self {
        let array = (lengths.len() > 1).then(|| {
            let array = Self::reserve(text, lengths.len());
            for (level, length) in lengths.iter().enumerate() {
                let narrow = format!("dynnarrow{}", text.fresh_tag());
                text.assign(
                    &narrow,
                    I::cast(CastOp::Trunc, T::I64, length.clone(), T::I32),
                );
                let slot = Self::slot(text, &array, level);
                text.emit(I::store(T::I32, O::reg(narrow), slot));
            }
            array
        });
        Self { lengths, array }
    }

    /// Those that the vector value `fat` of `rank` dimensions has.
    pub(crate) fn of(text: &mut LlvmModule, fat: &O, rank: usize) -> Self {
        let length = part(text, fat, 1);
        if rank < 2 {
            return Self {
                lengths: vec![widened(text, length)],
                array: None,
            };
        }
        let array = Self::reserve(text, rank);
        let rows = data(text, fat);
        let args = vec![
            (T::Ptr, rows),
            (T::I32, length),
            rank_operand(rank),
            (T::Ptr, array.clone()),
        ];
        text.emit(I::call(
            T::Void,
            crate::runtime_abi::VECTOR_DIMENSIONS.name,
            args,
        ));
        let lengths = (0..rank)
            .map(|level| {
                let slot = Self::slot(text, &array, level);
                let read = format!("dynread{}", text.fresh_tag());
                text.assign(&read, I::load(T::I32, slot));
                widened(text, O::reg(read))
            })
            .collect();
        Self {
            lengths,
            array: Some(array),
        }
    }

    fn reserve(text: &mut LlvmModule, rank: usize) -> O {
        let name = format!("dyndims{}", text.fresh_tag());
        text.entry_alloca(&name, T::Array(rank, Box::new(T::I32)));
        O::reg(name)
    }

    fn slot(text: &mut LlvmModule, array: &O, level: usize) -> O {
        let name = format!("dyndim{}", text.fresh_tag());
        let at = vec![(T::I64, O::uint(level as u64))];
        text.assign(&name, I::gep(T::I32, array.clone(), at));
        O::reg(name)
    }

    pub(crate) fn extent(&self, text: &mut LlvmModule) -> Extent {
        let (first, rest) = self.lengths.split_first().expect("a vector dimension");
        let mut elements = first.clone();
        let mut rows = O::int(0);
        let mut levels = Vec::new();
        for length in rest {
            let tag = text.fresh_tag();
            let r = |name: &str| O::reg(format!("dynext{name}{tag}"));
            let add = I::binary(BinaryOp::Add, T::I64, rows, elements.clone());
            text.assign(format!("dynextrows{tag}"), add);
            levels.push(elements.clone());
            // Both are below 2^32, so the product of two fits.
            let product = I::binary(BinaryOp::Mul, T::I64, elements, length.clone());
            text.assign(format!("dynextproduct{tag}"), product);
            let over = I::icmp(ICmpCond::Ugt, T::I64, r("product"), O::int(LARGEST));
            text.assign(format!("dynextover{tag}"), over);
            let kept = I::select(r("over"), T::I64, O::int(LARGEST + 1), r("product"));
            text.assign(format!("dynextcount{tag}"), kept);
            (rows, elements) = (r("rows"), r("count"));
        }
        Extent {
            elements,
            rows,
            levels,
        }
    }

    /// Links `rows` and `leaves` as a vector of these dimensions, and copies
    /// into it the elements of the vector whose rows are `source` (`null`:
    /// none).
    pub(crate) fn emit_nest(
        &self,
        text: &mut LlvmModule,
        rows: &O,
        leaves: &O,
        source: O,
        bytes: u64,
    ) {
        self.call(
            text,
            "bn_rt_vector_nest",
            vec![
                (T::Ptr, rows.clone()),
                (T::Ptr, leaves.clone()),
                (T::Ptr, source),
            ],
            bytes,
        );
    }

    fn call(&self, text: &mut LlvmModule, name: &str, mut args: Vec<(T, O)>, bytes: u64) {
        let array = self.array.clone().expect("the dimensions of rows");
        args.extend([
            (T::Ptr, array),
            rank_operand(self.lengths.len()),
            (T::I64, O::uint(bytes)),
        ]);
        text.emit(I::call(T::Void, name, args));
    }

    /// A buffer, for the caller to free, with the element pointers of each of
    /// `vectors`, vectors of `STRUCT`s of these dimensions, one after another.
    pub(crate) fn gather_pointers(
        &self,
        text: &mut LlvmModule,
        block_id: BlockId,
        elements: &O,
        vectors: &[&O],
        state: &mut EmissionState,
    ) -> (O, Vec<O>) {
        let tag = text.fresh_tag();
        let count = format!("dyngathercount{tag}");
        let tables = O::uint(vectors.len() as u64);
        text.assign(
            &count,
            I::binary(BinaryOp::Mul, T::I64, elements.clone(), tables),
        );
        let name = format!("dyngather{tag}");
        let table = emit_calloc(
            text,
            block_id,
            &name,
            O::reg(count),
            O::uint(struct_elements::POINTER_BYTES),
            state,
        );
        let mut parts = Vec::new();
        for (index, fat) in vectors.iter().enumerate() {
            let start = format!("dyngatherstart{tag}_{index}");
            let skipped = I::binary(
                BinaryOp::Mul,
                T::I64,
                elements.clone(),
                O::uint(index as u64),
            );
            text.assign(&start, skipped);
            let to = format!("dyngatherto{tag}_{index}");
            text.assign(
                &to,
                I::gep(T::Ptr, table.clone(), vec![(T::I64, O::reg(start))]),
            );
            let rows = data(text, fat);
            self.call(
                text,
                crate::runtime_abi::VECTOR_GATHER.name,
                vec![(T::Ptr, O::reg(&to)), (T::Ptr, rows)],
                struct_elements::POINTER_BYTES,
            );
            parts.push(O::reg(to));
        }
        (table, parts)
    }
}

impl Extent {
    /// Stops when the elements are more than the largest `INTEGER`, or the rows
    /// of a level that a later dimension of 0 leaves empty.
    pub(crate) fn emit_limits(
        &self,
        text: &mut LlvmModule,
        block_id: BlockId,
        dest: &str,
        state: &mut EmissionState,
    ) {
        if self.levels.is_empty() {
            return;
        }
        emit_above_largest(
            text,
            block_id,
            &format!("dynvecmany{dest}"),
            &self.elements,
            (
                bn_diag::DiagId::NUMERIC_OVERFLOW,
                (
                    "operation",
                    Fact::Text(bn_diag::trap_texts::CONVERTING_TO_INTEGER.into()),
                ),
            ),
            state,
        );
        for (level, rows) in self.levels.iter().enumerate().skip(1) {
            emit_above_largest(
                text,
                block_id,
                &format!("dynvecrowsmany{dest}_{level}"),
                rows,
                (bn_diag::DiagId::ALLOCATION_TOO_LARGE, allocation_detail()),
                state,
            );
        }
    }
}

fn emit_above_largest(
    text: &mut LlvmModule,
    block_id: BlockId,
    name: &str,
    count: &O,
    (id, fact): (bn_diag::DiagId, (&'static str, Fact)),
    state: &mut EmissionState,
) {
    let above = I::icmp(ICmpCond::Ugt, T::I64, count.clone(), O::int(LARGEST));
    text.assign(name, above);
    let fits = format!("{name}_fits");
    traps::emit_trap(text, block_id, state, &O::reg(name), fits, id, vec![fact]);
}

fn allocation_detail() -> (&'static str, Fact) {
    let detail = bn_catalog::text("llvm", "msg.vector_allocation_failed");
    ("detail", Fact::Text(detail.into()))
}

/// `name`: a zeroed buffer of `count` items of `stride` bytes, never null: one
/// of no items has room for one.
pub(crate) fn emit_calloc(
    text: &mut LlvmModule,
    block_id: BlockId,
    name: &str,
    count: O,
    stride: O,
    state: &mut EmissionState,
) -> O {
    let (none, room) = (format!("{name}_none"), format!("{name}_room"));
    text.assign(
        &none,
        I::icmp(ICmpCond::Eq, T::I64, count.clone(), O::int(0)),
    );
    text.assign(&room, I::select(O::reg(none), T::I64, O::int(1), count));
    // `calloc` refuses a product that does not fit; a `mul` here would wrap.
    let args = vec![(T::I64, O::reg(room)), (T::I64, stride)];
    text.assign(name, I::call(T::Ptr, "calloc", args));
    let refused = format!("{name}_refused");
    text.assign(
        &refused,
        I::icmp(ICmpCond::Eq, T::Ptr, O::reg(name), O::null()),
    );
    traps::emit_trap(
        text,
        block_id,
        state,
        &O::reg(refused),
        format!("{name}_made"),
        bn_diag::DiagId::ALLOCATION_TOO_LARGE,
        vec![allocation_detail()],
    );
    O::reg(name)
}

/// Stops with `VECTOR_LENGTH_MISMATCH` unless `held` are the `declared`
/// dimensions, where `compared` is true. Below a dimension of 0 there are no
/// rows to differ.
pub(crate) fn emit_same(
    text: &mut LlvmModule,
    block_id: BlockId,
    declared: &[O],
    held: &Dimensions,
    compared: O,
    state: &mut EmissionState,
) {
    let mut differs = O::bool(false);
    let mut inhabited = compared;
    for (declared, held) in declared.iter().zip(&held.lengths) {
        let tag = text.fresh_tag();
        let r = |name: &str| O::reg(format!("dynsame{name}{tag}"));
        let other = I::icmp(ICmpCond::Ne, T::I64, declared.clone(), held.clone());
        text.assign(format!("dynsameother{tag}"), other);
        let counts = I::binary(BinaryOp::And, T::I1, r("other"), inhabited.clone());
        text.assign(format!("dynsamecounts{tag}"), counts);
        let either = I::binary(BinaryOp::Or, T::I1, differs, r("counts"));
        text.assign(format!("dynsamediffers{tag}"), either);
        let some = I::icmp(ICmpCond::Ne, T::I64, declared.clone(), O::int(0));
        text.assign(format!("dynsamesome{tag}"), some);
        let still = I::binary(BinaryOp::And, T::I1, inhabited, r("some"));
        text.assign(format!("dynsamestill{tag}"), still);
        (differs, inhabited) = (r("differs"), r("still"));
    }
    let facts = [
        ("message", "vector_assignment.message"),
        ("cause", "vector_assignment.cause"),
        ("help", "vector_assignment.help"),
    ]
    .map(|(name, key)| (name, Fact::Text(bn_catalog::text("modules", key).into())));
    let same = format!("dynsameok{}", text.fresh_tag());
    traps::emit_trap(
        text,
        block_id,
        state,
        &differs,
        same,
        bn_diag::DiagId::VECTOR_LENGTH_MISMATCH,
        facts.into(),
    );
}

/// Copies the elements of the vector value `source` over those of `target`,
/// both of type `ty`, after the check of their dimensions. `previous` is then
/// a copy of what the target held, for the IR to release.
pub(crate) fn lower_store(
    text: &mut LlvmModule,
    module: &Module,
    block_id: BlockId,
    target: &O,
    source: &O,
    ty: &Type,
    previous: Option<ValueId>,
    state: &mut EmissionState,
) {
    let rank = rank(ty);
    let into = Dimensions::of(text, target, rank);
    let from = Dimensions::of(text, source, rank);
    emit_same(text, block_id, &into.lengths, &from, O::bool(true), state);
    if let Some(previous) = previous {
        let previous = previous.0.to_string();
        emission1_dynamic::lower_dynamic_copy(text, module, block_id, &previous, target, ty, state);
    }
    let elements = into.extent(text).elements;
    match (Shape::of(module, ty), rank) {
        (Shape::Structs(owner), 0 | 1) => {
            let (to, from) = (data(text, target), data(text, source));
            struct_elements::emit_pointed_copy(text, &owner, &to, from, &elements);
        }
        (Shape::Structs(owner), _) => {
            let (table, parts) =
                into.gather_pointers(text, block_id, &elements, &[target, source], state);
            struct_elements::emit_pointed_copy(
                text,
                &owner,
                &parts[0],
                parts[1].clone(),
                &elements,
            );
            vectors::free(text, table);
        }
        (Shape::Plain(bytes), 0 | 1) => {
            let (to, from) = (data(text, target), data(text, source));
            emit_move_elements(text, to, from, &elements, bytes);
        }
        (Shape::Plain(bytes), _) => {
            let args = vec![(T::Ptr, data(text, target)), (T::Ptr, data(text, source))];
            into.call(text, crate::runtime_abi::VECTOR_STORE.name, args, bytes);
        }
    }
}

/// Stops unless the `rows` of a literal, vectors of `rank` dimensions, all have
/// those of the first one.
pub(crate) fn emit_same_rows(
    text: &mut LlvmModule,
    block_id: BlockId,
    rows: &[ValueId],
    rank: usize,
    state: &mut EmissionState,
) {
    let Some((first, others)) = rows.split_first() else {
        return;
    };
    let held = |text: &mut LlvmModule, row: &ValueId| {
        Dimensions::of(text, &O::reg(format!("v{}", row.0)), rank)
    };
    let first = held(text, first);
    for row in others {
        let row = held(text, row);
        emit_same(text, block_id, &first.lengths, &row, O::bool(true), state);
    }
}

/// Moves `count` elements of `bytes` bytes each.
pub(crate) fn emit_move_elements(
    text: &mut LlvmModule,
    target: O,
    source: O,
    count: &O,
    bytes: u64,
) {
    let size = format!("dynmovebytes{}", text.fresh_tag());
    text.assign(
        &size,
        I::binary(BinaryOp::Mul, T::I64, count.clone(), O::uint(bytes)),
    );
    vectors::emit_move_bytes(text, target, source, O::reg(size));
}

/// The number of elements of the vector value `fat`, its `LEN`, as `name`.
pub(crate) fn emit_elements(text: &mut LlvmModule, name: &str, fat: &O, rank: usize) {
    let elements = Dimensions::of(text, fat, rank).extent(text).elements;
    text.assign(name, I::cast(CastOp::Trunc, T::I64, elements, T::I32));
}

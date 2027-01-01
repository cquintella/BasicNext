// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

// The storage of fixed vectors of two or more dimensions:
// one block per binding with every row level, the elements and the
// dimensions, which `bn_rt_vector_nest` links and fills, so a copy takes the
// elements and never shares a row.
use bn_ir::ValueId;
use bn_types::Type;

use crate::LoweringAnalysis;
use crate::ir::{BinaryOp, CastOp, InstSink as _, LlvmInst as I, LlvmOperand as O, LlvmType as T};
use crate::layout::{handle_result_ty, llvm_type, status_pointer_ty, vector_ty};
use crate::names::value_reg as v;

/// The field of [`Nest::storage`] that holds the elements.
pub(crate) const NEST_ELEMENTS_FIELD: i64 = 1;

/// A fixed vector of rank ≥ 2: its dimensions and LLVM element type.
pub(crate) struct Nest {
    dimensions: Vec<u64>,
    element: T,
}

/// The nested shape of `ty`, when it is a fixed vector of two or more
/// dimensions.
pub(crate) fn nest(ty: &Type) -> Option<Nest> {
    let Type::Vector {
        element,
        dimensions,
    } = ty
    else {
        return None;
    };
    if dimensions.len() < 2 {
        return None;
    }
    Some(Nest {
        dimensions: dimensions
            .iter()
            .map(|dimension| dimension.fixed())
            .collect::<Option<_>>()?,
        element: llvm_type(element)?,
    })
}

/// The outermost length of a vector literal, which its type states.
pub(crate) fn literal_length(dimensions: &[bn_types::Dimension]) -> u32 {
    dimensions
        .first()
        .and_then(|length| length.fixed())
        .and_then(|length| u32::try_from(length).ok())
        .expect("validated vector literal")
}

/// A validated fixed vector has a length that fits the target's memory.
fn count(length: u64) -> usize {
    let Ok(length) = usize::try_from(length) else {
        unreachable!()
    };
    length
}

impl Nest {
    fn rows_at(&self, level: usize) -> u64 {
        self.dimensions[..=level].iter().product()
    }

    fn rows(&self) -> u64 {
        (0..self.dimensions.len() - 1)
            .map(|l| self.rows_at(l))
            .sum()
    }

    fn leaves(&self) -> u64 {
        self.dimensions.iter().product()
    }

    /// `[K x i32]`: the type of the dimensions stored in the block.
    fn dimension_ty(&self) -> T {
        T::Array(self.dimensions.len(), Box::new(T::I32))
    }

    /// `[i32 2, i32 3]`: the dimensions as a constant.
    fn dimension_values(&self) -> O {
        O::array(
            self.dimensions
                .iter()
                .map(|&d| (T::I32, O::uint(d)))
                .collect(),
        )
    }

    /// Whether a `Default` with `dimensions` builds this shape: the same
    /// dimensions, each a row length, of scalar or reference elements.
    pub(crate) fn has_default(&self, dimensions: &[usize]) -> bool {
        let same =
            |(&own, &d): (&u64, &usize)| u32::try_from(own).is_ok() && u64::try_from(d) == Ok(own);
        let scalar = self.element.integer_bits().is_some_and(|bits| bits <= 64)
            || self.element.is_floating()
            || self.element == T::Ptr;
        let reference = [handle_result_ty(), status_pointer_ty()].contains(&self.element);
        (scalar || reference)
            && self.dimensions.len() == dimensions.len()
            && self.dimensions.iter().zip(dimensions).all(same)
    }

    /// The outermost length: the count of the binding's `{ ptr, i32 }`.
    pub(crate) fn count(&self) -> u64 {
        self.dimensions[0]
    }

    /// `{ rows, elements, dimensions }`: rows outermost level first.
    pub(crate) fn storage(&self) -> T {
        T::Struct(vec![
            T::Array(count(self.rows()), Box::new(vector_ty())),
            T::Array(count(self.leaves()), Box::new(self.element.clone())),
            self.dimension_ty(),
        ])
    }

    /// The default value `v{destination}`: a vector of zero elements (the
    /// scalar default payload for `STRING` and `TIMEZONE`) in the storage of its
    /// binding, or a block of its own.
    pub(crate) fn emit_default(
        &self,
        text: &mut crate::ir::LlvmModule,
        module: &bn_ir::Module,
        destination: bn_ir::ValueId,
        (ty, element): (&Type, &Type),
        state: &mut crate::EmissionState,
    ) {
        let storage = self.storage();
        let base = crate::direct_defaults::storage(text, module, destination, ty, &storage, state);
        let destination = destination.0;
        crate::vectors::emit_zero(text, &storage, base.clone());
        self.emit_copy(text, &base, O::null());
        if crate::type_names::is_net_endpoint_type(element) {
            let (tag, leaves) = (format!("vecdefendpoint{destination}"), count(self.leaves()));
            let value_name = format!("{tag}_value");
            crate::layout::emit_endpoint_default(text, &tag, &value_name);
            let value = O::reg(&value_name);
            crate::counted_loop::emit_counted_loop(text, state, &tag, leaves, |text, _, at| {
                let at = vec![
                    (T::I32, O::int(0)),
                    (T::I32, O::int(NEST_ELEMENTS_FIELD)),
                    (T::I64, at.clone()),
                ];
                let leaf = format!("vecdefaultleaf{destination}");
                text.assign(&leaf, I::gep(storage.clone(), base.clone(), at));
                text.emit(I::store(vector_ty(), value.clone(), O::reg(leaf)));
            });
        } else if let Some(global) = crate::layout::default_payload_global(element) {
            let (tag, leaves) = (format!("vecdefptr{destination}"), count(self.leaves()));
            crate::counted_loop::emit_counted_loop(text, state, &tag, leaves, |text, _, at| {
                let at = vec![
                    (T::I32, O::int(0)),
                    (T::I32, O::int(NEST_ELEMENTS_FIELD)),
                    (T::I64, at.clone()),
                ];
                let leaf = format!("vecdefaultleaf{destination}");
                text.assign(&leaf, I::gep(storage.clone(), base.clone(), at));
                let payload = crate::layout::string_payload(global);
                text.emit(I::store(T::Ptr, payload, O::reg(leaf)));
            });
        }
        let first = format!("vecdefaultfat{destination}");
        text.assign(&first, I::insert(vector_ty(), O::undef(), T::Ptr, base, 0));
        let count = O::uint(self.count());
        let fat = I::insert(vector_ty(), O::reg(first), T::I32, count, 1);
        text.assign(format!("v{destination}"), fat);
    }

    /// The elements, one after the other, of the vector whose rows start at
    /// `source`, which need not follow one another.
    pub(crate) fn emit_gathered(&self, text: &mut crate::ir::LlvmModule, source: O) -> O {
        let tag = text.fresh_tag();
        let (rows, leaves) = (format!("vgrows{tag}"), format!("vgleaves{tag}"));
        let storage = self.storage();
        text.entry_alloca(&rows, storage.clone());
        crate::vectors::emit_zero(text, &storage, O::reg(&rows));
        self.emit_copy(text, &O::reg(&rows), source);
        let field = vec![(T::I32, O::int(0)), (T::I32, O::int(NEST_ELEMENTS_FIELD))];
        text.assign(&leaves, I::gep(storage, O::reg(rows), field));
        O::reg(leaves)
    }

    /// The first element of the vector whose rows start at `rows`, a part of a
    /// storage, where the elements follow one another. The vector has one.
    pub(crate) fn emit_first(&self, text: &mut crate::ir::LlvmModule, rows: O) -> O {
        let tag = text.fresh_tag();
        (1..self.dimensions.len()).fold(rows, |row, level| {
            let next = format!("vgfirst{tag}_{level}");
            text.assign(&next, I::load(T::Ptr, row));
            O::reg(next)
        })
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.leaves() == 0
    }

    /// Copies the elements of the vector whose rows start at `source` over
    /// those of the one at `target`, a part of a storage.
    pub(crate) fn emit_store(&self, text: &mut crate::ir::LlvmModule, target: O, source: O) {
        if self.is_empty() {
            return;
        }
        let source = self.emit_gathered(text, source);
        let target = self.emit_first(text, target);
        let block = T::Array(count(self.leaves()), Box::new(self.element.clone()));
        crate::vectors::emit_move(text, &block, target, source);
    }

    /// Links the storage at `target` and copies into it the elements of the
    /// vector whose rows start at `source` (`null`: no copy).
    pub(crate) fn emit_copy(&self, text: &mut crate::ir::LlvmModule, target: &O, source: O) {
        let tag = text.fresh_tag();
        let storage = self.storage();
        let field = |index: i64| vec![(T::I32, O::int(0)), (T::I32, O::int(index))];
        text.assign(
            format!("vnleaves{tag}"),
            I::gep(storage.clone(), target.clone(), field(1)),
        );
        text.assign(
            format!("vndims{tag}"),
            I::gep(storage, target.clone(), field(2)),
        );
        let dims = O::reg(format!("vndims{tag}"));
        let values = self.dimension_values();
        text.emit(I::store(self.dimension_ty(), values, dims.clone()));
        let size = I::gep(self.element.clone(), O::null(), vec![(T::I32, O::int(1))]);
        text.assign(format!("vnsize{tag}"), size);
        let bytes = I::cast(
            CastOp::PtrToInt,
            T::Ptr,
            O::reg(format!("vnsize{tag}")),
            T::I64,
        );
        text.assign(format!("vnbytes{tag}"), bytes);
        let args = vec![
            (T::Ptr, target.clone()),
            (T::Ptr, O::reg(format!("vnleaves{tag}"))),
            (T::Ptr, source),
            (T::Ptr, dims),
            (T::I32, O::uint(self.dimensions.len() as u64)),
            (T::I64, O::reg(format!("vnbytes{tag}"))),
        ];
        text.emit(I::call(T::Void, "bn_rt_vector_nest", args));
    }
}

/// `LEN` of a vector or region, or its rows only (`unit`).
pub(crate) fn emit_vector_length(
    text: &mut crate::ir::LlvmModule,
    destination: ValueId,
    vector: ValueId,
    unit: bn_ir::LengthUnit,
    analysis: &LoweringAnalysis<'_>,
) {
    let held = analysis.values.get(&vector);
    let ty = held
        .and_then(llvm_type)
        .unwrap_or(crate::layout::vector_ty());
    let destination = format!("v{}", destination.0);
    let rows = I::extract(ty, v(vector), 1);
    if let (bn_ir::LengthUnit::Elements, Some(Type::Vector { dimensions, .. })) = (unit, held)
        && bn_types::has_runtime_dimension(&dimensions[1..])
    {
        crate::dynamic_shapes::emit_elements(text, &destination, &v(vector), dimensions.len());
        return;
    }
    // The first dimension is the one the value carries. Creating the vector
    // checked that the product is an `INTEGER`.
    let row = match (unit, held) {
        (bn_ir::LengthUnit::Elements, Some(Type::Vector { dimensions, .. })) => {
            bn_types::dimension_product(&dimensions[1..]).unwrap_or(1)
        }
        _ => 1,
    };
    if row == 1 {
        text.assign(destination, rows);
        return;
    }
    let count = format!("{destination}rows");
    text.assign(&count, rows);
    text.assign(
        destination,
        I::binary(BinaryOp::Mul, T::I32, O::reg(count), O::uint(row)),
    );
}

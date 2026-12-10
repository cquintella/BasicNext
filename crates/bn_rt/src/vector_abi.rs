// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Fixed vectors of two or more dimensions in compiled programs (0.7.md,
//! value semantics): links the rows of a binding's own
//! storage and copies the elements of another vector of the same shape into
//! it, so no binding shares a row with another.

/// One vector row as `bnc` lays it out: LLVM `{ ptr, i32 }`.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct Row {
    elements: *mut u8,
    length: i32,
}

/// The shape of a nested vector: its dimensions and element size.
struct Shape<'a> {
    dimensions: &'a [u32],
    element_bytes: usize,
}

impl Shape<'_> {
    /// The rows of level `level`: the product of the dimensions up to it.
    fn rows_at(&self, level: usize) -> usize {
        self.dimensions[..=level]
            .iter()
            .map(|&dimension| dimension as usize)
            .product()
    }

    /// The bytes of one innermost row.
    fn leaf_row_bytes(&self) -> usize {
        self.dimensions[self.dimensions.len() - 1] as usize * self.element_bytes
    }

    fn total_bytes_valid(&self) -> bool {
        self.dimensions
            .iter()
            .try_fold(self.element_bytes, |acc, &d| acc.checked_mul(d as usize))
            .is_some()
            && self
                .dimensions
                .iter()
                .try_fold(1usize, |acc, &d| {
                    if i32::try_from(d).is_err() {
                        return None;
                    }
                    acc.checked_mul(d as usize)
                })
                .is_some()
            && (0..self.dimensions.len().saturating_sub(1))
                .try_fold(0usize, |acc, level| acc.checked_add(self.rows_at(level)))
                .is_some()
    }
}

/// Points every row of `rows` (all row levels, outermost first) at the next
/// level, and the innermost rows at consecutive runs of `leaves`.
#[allow(unsafe_code)] // Writes rows inside the caller's storage.
fn link(rows: *mut Row, leaves: *mut u8, shape: &Shape<'_>) {
    let levels = shape.dimensions.len() - 1;
    let mut level_start = 0;
    for level in 0..levels {
        let count = shape.rows_at(level);
        let next_start = level_start + count;
        let length = shape.dimensions[level + 1];
        for index in 0..count {
            let child = index * length as usize;
            // `rows` holds the rows of every level (`bnc` sizes the storage
            // from the same dimensions) and `leaves` every element.
            let elements = if level + 1 == levels {
                // SAFETY: `child * element_bytes` stays inside the elements.
                unsafe { leaves.add(child * shape.element_bytes) }
            } else {
                // SAFETY: `next_start + child` stays inside the rows.
                unsafe { rows.add(next_start + child) }.cast::<u8>()
            };
            // SAFETY: `level_start + index` stays inside the rows.
            let slot = unsafe { rows.add(level_start + index) };
            // SAFETY: `slot` is a row of the caller's storage, aligned for `Row`.
            unsafe {
                slot.write(Row {
                    elements,
                    length: i32::try_from(length).unwrap_or(i32::MAX),
                });
            }
        }
        level_start = next_start;
    }
}

/// Copies the elements under `source` (rows of level `level`) to `cursor`,
/// in row order, and returns the position after them.
#[allow(unsafe_code)] // Reads the source vector's rows and elements.
fn copy_leaves(source: *const Row, level: usize, cursor: *mut u8, shape: &Shape<'_>) -> *mut u8 {
    let mut cursor = cursor;
    for index in 0..shape.dimensions[level] as usize {
        // `source` is a vector of the same fixed shape (the IR is validated),
        // so it has `dimensions[level]` rows at this level and each innermost
        // row `leaf_row_bytes` of elements.
        // SAFETY: `index` is below `dimensions[level]`, inside the rows.
        let row_ptr = unsafe { source.add(index) };
        // SAFETY: `row_ptr` is a live, aligned `Row` of `source`.
        let row = unsafe { row_ptr.read() };
        if level + 2 == shape.dimensions.len() {
            // SAFETY: the row has `leaf_row_bytes` of elements and `cursor` room
            // for them; `ptr::copy` allows the regions to overlap.
            unsafe { std::ptr::copy(row.elements, cursor, shape.leaf_row_bytes()) };
            // SAFETY: the destination holds every leaf row, so `cursor` stays
            // inside it (or one past its end after the last row).
            cursor = unsafe { cursor.add(shape.leaf_row_bytes()) };
        } else {
            // An outer row points at the next row level, which `link` laid out
            // as `Row`s: the cast keeps their alignment.
            #[allow(clippy::cast_ptr_alignment)]
            let inner = row.elements.cast::<Row>();
            cursor = copy_leaves(inner, level + 1, cursor, shape);
        }
    }
    cursor
}

/// Makes `rows` and `leaves` (the storage of a fixed vector of `rank ≥ 2`
/// dimensions `dimensions`, elements of `element_bytes`) a vector whose rows
/// point into that storage, then copies the elements of `source` (the
/// outermost rows of a vector of the same shape) into it. A null `source`,
/// or the storage itself, copies nothing.
#[allow(unsafe_code)] // C ABI export.
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_vector_nest(
    rows: *mut Row,
    leaves: *mut u8,
    source: *const Row,
    dimensions: *const u32,
    rank: u32,
    element_bytes: u64,
) {
    if rows.is_null()
        || !rows.is_aligned()
        || leaves.is_null()
        || dimensions.is_null()
        || !dimensions.is_aligned()
        || (!source.is_null() && !source.is_aligned())
        || rank < 2
    {
        return;
    }
    let Ok(element_bytes) = usize::try_from(element_bytes) else {
        return;
    };
    // SAFETY: `bnc` passes `rank` dimensions in a stack array that lives
    // for the call.
    let dimensions = unsafe { std::slice::from_raw_parts(dimensions, rank as usize) };
    let shape = Shape {
        dimensions,
        element_bytes,
    };
    if !shape.total_bytes_valid() {
        return;
    }
    link(rows, leaves, &shape);
    if !source.is_null() && source != rows.cast_const() {
        copy_leaves(source, 0, leaves, &shape);
    }
}

#[cfg(test)]
#[path = "vector_abi_tests.rs"]
mod tests;

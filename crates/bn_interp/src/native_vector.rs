// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! A vector argument laid out as a compiled program lays it out: numbers
//! packed at their own width, a `BOOLEAN` as one byte, a `STRING` as one
//! payload pointer. The element code is the one `bnc` passes
//! (`bn_types::numeric_abi`; 0 for a `BOOLEAN` or `STRING` element).

use std::ffi::c_char;

use bn_abi::thunk::{VectorArgument, Word};
use bn_diag::Diagnostic;
use bn_rt::string::c_string_from_bytes;
use bn_runtime::Heap;
use bn_source::Span;
use bn_types::numeric_abi::NumericElement;
use bn_types::{FloatType, IntegerType};
use bn_value::Value;

/// How one element type crosses.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Layout {
    Number(NumericElement),
    Boolean,
    String,
}

/// The packed elements of one argument; the buffer the pointer names.
#[derive(Debug)]
pub(crate) enum Packed {
    Byte(Vec<u8>),
    Int8(Vec<i8>),
    Int16(Vec<i16>),
    Int32(Vec<i32>),
    Int64(Vec<i64>),
    UInt16(Vec<u16>),
    UInt32(Vec<u32>),
    UInt64(Vec<u64>),
    Float32(Vec<f32>),
    Float64(Vec<f64>),
    Boolean(Vec<u8>),
    String(Vec<*const c_char>),
}

fn library_call() -> &'static str {
    bn_catalog::text("modules", "op.library_call")
}

fn mismatch(expected: &str, span: Span) -> Diagnostic {
    crate::type_mismatch(
        expected,
        bn_catalog::text("modules", "msg.vector_element"),
        library_call(),
        span,
    )
}

fn overflow(span: Span) -> Diagnostic {
    crate::runtime_error(bn_diag::DiagId::NUMERIC_OVERFLOW, library_call(), span)
}

fn integers<T: TryFrom<i128>>(items: &[Value], span: Span) -> Result<Vec<T>, Diagnostic> {
    items
        .iter()
        .map(|item| match item {
            Value::Integer(number, _) => T::try_from(*number).map_err(|_| overflow(span)),
            _ => Err(mismatch("integer", span)),
        })
        .collect()
}

fn floats(items: &[Value], span: Span) -> Result<Vec<f64>, Diagnostic> {
    items
        .iter()
        .map(|item| match item {
            Value::Float(number, _) => Ok(*number),
            _ => Err(mismatch("float", span)),
        })
        .collect()
}

impl Layout {
    /// The layout of the element type a thunk word names (`INTEGER`,
    /// `FLOAT32`, `BOOLEAN`, `STRING`).
    pub(crate) fn of(element: &str) -> Option<Self> {
        match element {
            "BOOLEAN" => Some(Self::Boolean),
            "STRING" => Some(Self::String),
            _ => bn_types::scalar_test_type(element)
                .as_ref()
                .and_then(NumericElement::of)
                .map(Self::Number),
        }
    }

    /// The layout of `value`'s own type, when it is an element a vector
    /// carries.
    pub(crate) fn of_value(value: &Value) -> Option<Self> {
        match value {
            Value::Integer(_, kind) => Some(Self::Number(NumericElement::Integer(*kind))),
            Value::Float(_, kind) => Some(Self::Number(NumericElement::Float(*kind))),
            Value::Boolean(_) => Some(Self::Boolean),
            Value::String(_) => Some(Self::String),
            _ => None,
        }
    }

    /// A numeric element: the only kind a writable region holds.
    pub(crate) const fn is_number(self) -> bool {
        matches!(self, Self::Number(_))
    }

    /// The code `bnc` passes for this element type.
    fn code(self) -> i32 {
        match self {
            Self::Number(element) => element.code(),
            Self::Boolean | Self::String => 0,
        }
    }

    /// Packs `items`. A `STRING` element is copied into a payload that
    /// `held` releases after the call.
    pub(crate) fn pack(
        self,
        items: &[Value],
        held: &mut Vec<*mut c_char>,
        span: Span,
    ) -> Result<Packed, Diagnostic> {
        Ok(match self {
            Self::Number(NumericElement::Integer(kind)) => match kind {
                IntegerType::Byte => Packed::Byte(integers(items, span)?),
                IntegerType::Int8 => Packed::Int8(integers(items, span)?),
                IntegerType::Int16 => Packed::Int16(integers(items, span)?),
                IntegerType::Int32 => Packed::Int32(integers(items, span)?),
                IntegerType::Int64 => Packed::Int64(integers(items, span)?),
                IntegerType::UInt16 => Packed::UInt16(integers(items, span)?),
                IntegerType::UInt32 => Packed::UInt32(integers(items, span)?),
                IntegerType::UInt64 => Packed::UInt64(integers(items, span)?),
            },
            Self::Number(NumericElement::Float(FloatType::Float64)) => {
                Packed::Float64(floats(items, span)?)
            }
            Self::Number(NumericElement::Float(FloatType::Float32)) => {
                Packed::Float32(floats(items, span)?.into_iter().map(narrow_float).collect())
            }
            Self::Boolean => Packed::Boolean(
                items
                    .iter()
                    .map(|item| match item {
                        Value::Boolean(flag) => Ok(u8::from(*flag)),
                        _ => Err(mismatch("BOOLEAN", span)),
                    })
                    .collect::<Result<_, _>>()?,
            ),
            Self::String => {
                let mut pointers = Vec::with_capacity(items.len());
                for item in items {
                    let Value::String(text) = item else {
                        return Err(mismatch("STRING", span));
                    };
                    let pointer = c_string_from_bytes(text.as_bytes());
                    if pointer.is_null() {
                        return Err(crate::runtime_error(
                            bn_diag::DiagId::ALLOCATION_TOO_LARGE,
                            bn_catalog::text("string", "msg.string_size_fits_address_space"),
                            span,
                        ));
                    }
                    held.push(pointer);
                    pointers.push(pointer.cast_const());
                }
                Packed::String(pointers)
            }
        })
    }
}

fn widen<T: Copy + Into<i128>>(items: &[T]) -> Vec<i128> {
    items.iter().map(|item| (*item).into()).collect()
}

/// A `FLOAT32` element holds a value already rounded to `f32`, so the
/// narrowing is exact.
#[allow(
    clippy::cast_possible_truncation,
    reason = "a FLOAT32 element is an f32 value held as f64"
)]
fn narrow_float(number: f64) -> f32 {
    number as f32
}

impl Packed {
    /// The elements as values of `layout`'s type: what a library left in a
    /// writable region.
    pub(crate) fn values(&self) -> Vec<Value> {
        let integers = |kind: IntegerType, items: Vec<i128>| {
            items
                .into_iter()
                .map(|item| Value::Integer(item, kind))
                .collect()
        };
        match self {
            Self::Byte(items) => integers(IntegerType::Byte, widen(items)),
            Self::Int8(items) => integers(IntegerType::Int8, widen(items)),
            Self::Int16(items) => integers(IntegerType::Int16, widen(items)),
            Self::Int32(items) => integers(IntegerType::Int32, widen(items)),
            Self::Int64(items) => integers(IntegerType::Int64, widen(items)),
            Self::UInt16(items) => integers(IntegerType::UInt16, widen(items)),
            Self::UInt32(items) => integers(IntegerType::UInt32, widen(items)),
            Self::UInt64(items) => integers(IntegerType::UInt64, widen(items)),
            Self::Float32(items) => items
                .iter()
                .map(|item| Value::Float(f64::from(*item), FloatType::Float32))
                .collect(),
            Self::Float64(items) => items
                .iter()
                .map(|item| Value::Float(*item, FloatType::Float64))
                .collect(),
            Self::Boolean(items) => items
                .iter()
                .map(|item| Value::Boolean(*item != 0))
                .collect(),
            // A region holds numbers only; a STRING buffer is never read back.
            Self::String(_) => Vec::new(),
        }
    }

    fn parts(&self) -> (*const u8, usize) {
        match self {
            Self::Byte(items) | Self::Boolean(items) => (items.as_ptr(), items.len()),
            Self::Int8(items) => (items.as_ptr().cast(), items.len()),
            Self::Int16(items) => (items.as_ptr().cast(), items.len()),
            Self::Int32(items) => (items.as_ptr().cast(), items.len()),
            Self::Int64(items) => (items.as_ptr().cast(), items.len()),
            Self::UInt16(items) => (items.as_ptr().cast(), items.len()),
            Self::UInt32(items) => (items.as_ptr().cast(), items.len()),
            Self::UInt64(items) => (items.as_ptr().cast(), items.len()),
            Self::Float32(items) => (items.as_ptr().cast(), items.len()),
            Self::Float64(items) => (items.as_ptr().cast(), items.len()),
            Self::String(items) => (items.as_ptr().cast(), items.len()),
        }
    }

    /// The argument naming this buffer: null when empty, so a library never
    /// gets a dangling pointer. The buffer stays put while `self` lives.
    pub(crate) fn argument(
        &self,
        layout: Layout,
        span: Span,
    ) -> Result<VectorArgument, Diagnostic> {
        let (pointer, length) = self.parts();
        let length = i32::try_from(length).map_err(|_| overflow(span))?;
        Ok(VectorArgument {
            pointer: if length == 0 {
                std::ptr::null()
            } else {
                pointer
            },
            length,
            element: layout.code(),
        })
    }
}

/// A `Send`-safe numeric buffer whose heap backing stays at a fixed address
/// while its length is unchanged.
#[derive(Debug)]
pub(crate) enum NumericBuffer {
    Byte(Vec<u8>),
    Int8(Vec<i8>),
    Int16(Vec<i16>),
    Int32(Vec<i32>),
    Int64(Vec<i64>),
    UInt16(Vec<u16>),
    UInt32(Vec<u32>),
    UInt64(Vec<u64>),
    Float32(Vec<f32>),
    Float64(Vec<f64>),
}

impl NumericBuffer {
    /// Packs `items` of `layout` into a new buffer.
    ///
    /// # Errors
    ///
    /// Returns a diagnostic if `layout` is not numeric or an element mismatches/overflows.
    pub(crate) fn pack(layout: Layout, items: &[Value], span: Span) -> Result<Self, Diagnostic> {
        let mut held = Vec::new();
        match layout.pack(items, &mut held, span)? {
            Packed::Byte(v) => Ok(Self::Byte(v)),
            Packed::Int8(v) => Ok(Self::Int8(v)),
            Packed::Int16(v) => Ok(Self::Int16(v)),
            Packed::Int32(v) => Ok(Self::Int32(v)),
            Packed::Int64(v) => Ok(Self::Int64(v)),
            Packed::UInt16(v) => Ok(Self::UInt16(v)),
            Packed::UInt32(v) => Ok(Self::UInt32(v)),
            Packed::UInt64(v) => Ok(Self::UInt64(v)),
            Packed::Float32(v) => Ok(Self::Float32(v)),
            Packed::Float64(v) => Ok(Self::Float64(v)),
            Packed::Boolean(_) | Packed::String(_) => Err(mismatch("number", span)),
        }
    }

    /// Writes what the library left in this buffer back to `handle` in `memory`.
    ///
    /// # Errors
    ///
    /// A stale pointer or out-of-bounds index.
    pub(crate) fn write_to(
        &self,
        memory: &mut Heap<Value>,
        handle: bn_runtime::Handle,
        span: Span,
    ) -> Result<(), Diagnostic> {
        let integers = |kind: IntegerType, items: Vec<i128>| -> Vec<Value> {
            items
                .into_iter()
                .map(|item| Value::Integer(item, kind))
                .collect()
        };
        let values = match self {
            Self::Byte(items) => integers(IntegerType::Byte, widen(items)),
            Self::Int8(items) => integers(IntegerType::Int8, widen(items)),
            Self::Int16(items) => integers(IntegerType::Int16, widen(items)),
            Self::Int32(items) => integers(IntegerType::Int32, widen(items)),
            Self::Int64(items) => integers(IntegerType::Int64, widen(items)),
            Self::UInt16(items) => integers(IntegerType::UInt16, widen(items)),
            Self::UInt32(items) => integers(IntegerType::UInt32, widen(items)),
            Self::UInt64(items) => integers(IntegerType::UInt64, widen(items)),
            Self::Float32(items) => items
                .iter()
                .map(|item| Value::Float(f64::from(*item), FloatType::Float32))
                .collect(),
            Self::Float64(items) => items
                .iter()
                .map(|item| Value::Float(*item, FloatType::Float64))
                .collect(),
        };
        for (index, value) in values.into_iter().enumerate() {
            *memory.get_mut(handle, index, span)? = value;
        }
        Ok(())
    }

    /// Refreshes this buffer in place from `handle` in `memory` when the length
    /// still matches so the backing allocation does not move.
    ///
    /// # Errors
    ///
    /// A type mismatch or overflow while packing elements.
    pub(crate) fn refresh_from(
        &mut self,
        layout: Layout,
        memory: &Heap<Value>,
        handle: bn_runtime::Handle,
        span: Span,
    ) -> Result<(), Diagnostic> {
        let Ok(length) = memory.len(handle, span) else {
            return Ok(());
        };
        let mut items = Vec::with_capacity(length);
        for index in 0..length {
            items.push(memory.get(handle, index, span)?.clone());
        }
        let fresh = Self::pack(layout, &items, span)?;
        match (self, fresh) {
            (Self::Byte(dst), Self::Byte(src)) if dst.len() == src.len() => {
                dst.copy_from_slice(&src);
            }
            (Self::Int8(dst), Self::Int8(src)) if dst.len() == src.len() => {
                dst.copy_from_slice(&src);
            }
            (Self::Int16(dst), Self::Int16(src)) if dst.len() == src.len() => {
                dst.copy_from_slice(&src);
            }
            (Self::Int32(dst), Self::Int32(src)) if dst.len() == src.len() => {
                dst.copy_from_slice(&src);
            }
            (Self::Int64(dst), Self::Int64(src)) if dst.len() == src.len() => {
                dst.copy_from_slice(&src);
            }
            (Self::UInt16(dst), Self::UInt16(src)) if dst.len() == src.len() => {
                dst.copy_from_slice(&src);
            }
            (Self::UInt32(dst), Self::UInt32(src)) if dst.len() == src.len() => {
                dst.copy_from_slice(&src);
            }
            (Self::UInt64(dst), Self::UInt64(src)) if dst.len() == src.len() => {
                dst.copy_from_slice(&src);
            }
            (Self::Float32(dst), Self::Float32(src)) if dst.len() == src.len() => {
                dst.copy_from_slice(&src);
            }
            (Self::Float64(dst), Self::Float64(src)) if dst.len() == src.len() => {
                dst.copy_from_slice(&src);
            }
            (slot, replacement) => *slot = replacement,
        }
        Ok(())
    }

    /// The `VectorArgument` pointing into this buffer.
    pub(crate) fn argument(
        &self,
        layout: Layout,
        span: Span,
    ) -> Result<VectorArgument, Diagnostic> {
        let (pointer, length) = match self {
            Self::Byte(items) => (items.as_ptr(), items.len()),
            Self::Int8(items) => (items.as_ptr().cast(), items.len()),
            Self::Int16(items) => (items.as_ptr().cast(), items.len()),
            Self::Int32(items) => (items.as_ptr().cast(), items.len()),
            Self::Int64(items) => (items.as_ptr().cast(), items.len()),
            Self::UInt16(items) => (items.as_ptr().cast(), items.len()),
            Self::UInt32(items) => (items.as_ptr().cast(), items.len()),
            Self::UInt64(items) => (items.as_ptr().cast(), items.len()),
            Self::Float32(items) => (items.as_ptr().cast(), items.len()),
            Self::Float64(items) => (items.as_ptr().cast(), items.len()),
        };
        let length = i32::try_from(length).map_err(|_| overflow(span))?;
        Ok(VectorArgument {
            pointer: if length == 0 {
                std::ptr::null()
            } else {
                pointer
            },
            length,
            element: layout.code(),
        })
    }
}

/// A writable region argument: the allocation the program's pointer names.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Region {
    handle: bn_runtime::Handle,
}

/// The arguments with each writable region replaced by the vector of its
/// current elements, and the regions to write back, in parameter order. A
/// region passed where the member takes a vector (math.md: "a vector or
/// region") is read the same way and not written back.
///
/// # Errors
///
/// A region argument that is not a pointer, or a stale pointer.
pub(crate) fn read_regions(
    words: &[Word],
    arguments: &[Value],
    memory: &Heap<Value>,
    span: Span,
) -> Result<(Vec<Value>, Vec<Region>), Diagnostic> {
    let mut prepared = arguments.to_vec();
    let mut regions = Vec::new();
    for (word, argument) in words.iter().zip(prepared.iter_mut()) {
        let (element, writable) = match word {
            Word::Region(element) => (element, true),
            Word::Vector(element) if matches!(argument, Value::Pointer { .. }) => (element, false),
            _ => continue,
        };
        let Value::Pointer { handle, .. } = argument else {
            return Err(mismatch(element, span));
        };
        let handle = *handle;
        let length = memory.len(handle, span)?;
        let mut items = Vec::with_capacity(length);
        for index in 0..length {
            items.push(memory.get(handle, index, span)?.clone());
        }
        *argument = Value::Vector(std::sync::Arc::new(items));
        if writable {
            regions.push(Region { handle });
        }
    }
    Ok((prepared, regions))
}

/// Writes what the library left in each region back into the program's
/// memory.
///
/// # Errors
///
/// A stale pointer, or a region the call resized (never: the buffer has the
/// region's length).
pub(crate) fn write_regions(
    memory: &mut Heap<Value>,
    regions: &[Region],
    written: Vec<Vec<Value>>,
    span: Span,
) -> Result<(), Diagnostic> {
    for (region, values) in regions.iter().zip(written) {
        for (index, value) in values.into_iter().enumerate() {
            *memory.get_mut(region.handle, index, span)? = value;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use bn_types::Type;

    /// These unit tests pack outside any program, so no call site exists.
    fn test_span() -> Span {
        let position = bn_source::Position {
            source_id: bn_source::SourceId::UNKNOWN,
            revision: bn_source::Revision::UNKNOWN,
            offset: 0,
            line: 1,
            column: 1,
        };
        Span {
            start: position,
            end: position,
        }
    }

    #[test]
    fn element_codes_match_the_compiled_program() {
        let int32 = Layout::of("INTEGER").expect("INTEGER");
        assert_eq!(
            int32.code(),
            NumericElement::Integer(IntegerType::Int32).code()
        );
        let float = Layout::of("FLOAT").expect("FLOAT");
        assert_eq!(
            float.code(),
            NumericElement::Float(FloatType::Float64).code()
        );
        assert_eq!(Layout::of("BOOLEAN").map(Layout::code), Some(0));
        assert_eq!(Layout::of("STRING").map(Layout::code), Some(0));
        assert!(Layout::of("Event").is_none());
        assert!(matches!(
            bn_types::scalar_test_type("INTEGER"),
            Some(Type::Integer(IntegerType::Int32))
        ));
    }

    #[test]
    fn an_element_that_does_not_fit_is_an_overflow() {
        let mut held = Vec::new();
        let items = [Value::Integer(300, IntegerType::Int32)];
        assert!(
            Layout::of("BYTE")
                .expect("BYTE")
                .pack(&items, &mut held, test_span())
                .is_err()
        );
        let packed = Layout::of("INT16")
            .expect("INT16")
            .pack(&items, &mut held, test_span())
            .expect("pack");
        let argument = packed
            .argument(Layout::of("INT16").expect("INT16"), test_span())
            .expect("argument");
        assert_eq!(argument.length, 1);
        assert!(!argument.pointer.is_null());
    }

    #[test]
    fn an_empty_vector_passes_a_null_pointer() {
        let mut held = Vec::new();
        let layout = Layout::of("FLOAT").expect("FLOAT");
        let packed = layout.pack(&[], &mut held, test_span()).expect("pack");
        let argument = packed.argument(layout, test_span()).expect("argument");
        assert!(argument.pointer.is_null());
        assert_eq!(argument.length, 0);
    }
}

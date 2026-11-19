// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! A vector argument laid out as a compiled program lays it out: numbers
//! packed at their own width, a `BOOLEAN` as one byte, a `STRING` as one
//! payload pointer. The element code is the one `bnc` passes
//! (`bn_types::numeric_abi`; 0 for a `BOOLEAN` or `STRING` element).

use std::ffi::c_char;

use bn_abi::thunk::VectorArgument;
use bn_diag::Diagnostic;
use bn_rt::string::c_string_from_bytes;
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

fn call_span() -> bn_source::Span {
    let position = bn_source::Position {
        source_id: bn_source::SourceId::UNKNOWN,
        revision: bn_source::Revision::UNKNOWN,
        offset: 0,
        line: 1,
        column: 1,
    };
    bn_source::Span {
        start: position,
        end: position,
    }
}

fn library_call() -> &'static str {
    bn_catalog::text("modules", "op.library_call")
}

fn mismatch(expected: &str) -> Diagnostic {
    crate::type_mismatch(
        expected,
        bn_catalog::text("modules", "msg.vector_element"),
        library_call(),
        call_span(),
    )
}

fn overflow() -> Diagnostic {
    crate::runtime_error(
        bn_diag::DiagId::NUMERIC_OVERFLOW,
        library_call(),
        call_span(),
    )
}

fn integers<T: TryFrom<i128>>(items: &[Value]) -> Result<Vec<T>, Diagnostic> {
    items
        .iter()
        .map(|item| match item {
            Value::Integer(number, _) => T::try_from(*number).map_err(|_| overflow()),
            _ => Err(mismatch("integer")),
        })
        .collect()
}

fn floats(items: &[Value]) -> Result<Vec<f64>, Diagnostic> {
    items
        .iter()
        .map(|item| match item {
            Value::Float(number, _) => Ok(*number),
            _ => Err(mismatch("float")),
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
    ) -> Result<Packed, Diagnostic> {
        Ok(match self {
            Self::Number(NumericElement::Integer(kind)) => match kind {
                IntegerType::Byte => Packed::Byte(integers(items)?),
                IntegerType::Int8 => Packed::Int8(integers(items)?),
                IntegerType::Int16 => Packed::Int16(integers(items)?),
                IntegerType::Int32 => Packed::Int32(integers(items)?),
                IntegerType::Int64 => Packed::Int64(integers(items)?),
                IntegerType::UInt16 => Packed::UInt16(integers(items)?),
                IntegerType::UInt32 => Packed::UInt32(integers(items)?),
                IntegerType::UInt64 => Packed::UInt64(integers(items)?),
            },
            Self::Number(NumericElement::Float(FloatType::Float64)) => {
                Packed::Float64(floats(items)?)
            }
            Self::Number(NumericElement::Float(FloatType::Float32)) => {
                Packed::Float32(floats(items)?.into_iter().map(narrow_float).collect())
            }
            Self::Boolean => Packed::Boolean(
                items
                    .iter()
                    .map(|item| match item {
                        Value::Boolean(flag) => Ok(u8::from(*flag)),
                        _ => Err(mismatch("BOOLEAN")),
                    })
                    .collect::<Result<_, _>>()?,
            ),
            Self::String => {
                let mut pointers = Vec::with_capacity(items.len());
                for item in items {
                    let Value::String(text) = item else {
                        return Err(mismatch("STRING"));
                    };
                    let pointer = c_string_from_bytes(text.as_bytes());
                    if pointer.is_null() {
                        return Err(crate::runtime_error(
                            bn_diag::DiagId::ALLOCATION_TOO_LARGE,
                            bn_catalog::text("string", "msg.string_size_fits_address_space"),
                            call_span(),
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
    pub(crate) fn argument(&self, layout: Layout) -> Result<VectorArgument, Diagnostic> {
        let (pointer, length) = self.parts();
        let length = i32::try_from(length).map_err(|_| overflow())?;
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

#[cfg(test)]
mod tests {
    use super::*;
    use bn_types::Type;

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
                .pack(&items, &mut held)
                .is_err()
        );
        let packed = Layout::of("INT16")
            .expect("INT16")
            .pack(&items, &mut held)
            .expect("pack");
        let argument = packed
            .argument(Layout::of("INT16").expect("INT16"))
            .expect("argument");
        assert_eq!(argument.length, 1);
        assert!(!argument.pointer.is_null());
    }

    #[test]
    fn an_empty_vector_passes_a_null_pointer() {
        let mut held = Vec::new();
        let layout = Layout::of("FLOAT").expect("FLOAT");
        let packed = layout.pack(&[], &mut held).expect("pack");
        let argument = packed.argument(layout).expect("argument");
        assert!(argument.pointer.is_null());
        assert_eq!(argument.length, 0);
    }
}

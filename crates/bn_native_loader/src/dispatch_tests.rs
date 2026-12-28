// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

use std::ffi::{c_char, c_void};

use bn_abi::thunk::{Argument, ResultShape, Value, VectorArgument, Word};
use bn_abi::{BN_OK, bn_ctx, bn_report};

use super::supports_signature;
use crate::{SymbolPtr, call_symbol};

fn test_ctx(report: &mut bn_report) -> bn_ctx {
    bn_ctx::new(std::ptr::null(), std::ptr::null_mut(), &raw mut *report)
}

fn sym(ptr: *const c_void) -> SymbolPtr {
    SymbolPtr::from_test_ptr(ptr)
}

extern "C" fn probe_a0(_ctx: *const bn_ctx) -> i64 {
    77
}

extern "C" fn probe_a3_fma(_ctx: *const bn_ctx, a: f64, b: f64, c: f64) -> f64 {
    a.mul_add(b, c)
}

extern "C" fn probe_a3_fillna(_ctx: *const bn_ctx, h: u64, name: *const c_char, val: f64) -> i32 {
    if h == 10 && !name.is_null() && (val - 3.5).abs() < 1e-12 {
        BN_OK
    } else {
        -1
    }
}

extern "C" fn probe_a4_quantile(
    _ctx: *const bn_ctx,
    ptr: *const u8,
    len: i32,
    elem: i32,
    p: f64,
) -> f64 {
    if !ptr.is_null() && len == 2 && elem == 9 {
        p * 10.0
    } else {
        -1.0
    }
}

extern "C" fn probe_a4_mode(
    _ctx: *const bn_ctx,
    ptr: *const u8,
    len: i32,
    elem: i32,
    out: *mut f64,
    na: *mut u8,
) -> i32 {
    if len == 0 && ptr.is_null() && elem == 9 && !na.is_null() {
        // SAFETY: probe test passes a caller-owned writable NA flag.
        #[allow(unsafe_code, reason = "test writes caller-owned NA flag")]
        unsafe {
            *na = 1;
        }
        return BN_OK;
    }
    if !out.is_null() && len > 0 {
        // SAFETY: probe test passes a caller-owned writable slot.
        #[allow(unsafe_code, reason = "test writes caller-owned f64 slot")]
        unsafe {
            *out = 42.0;
        }
        return BN_OK;
    }
    -1
}

extern "C" fn probe_a5_col(
    _ctx: *const bn_ctx,
    h: u64,
    name: *const c_char,
    ptr: *const u8,
    len: i32,
    elem: i32,
) -> i32 {
    if h == 9 && !name.is_null() && !ptr.is_null() && len == 3 && elem == 3 {
        BN_OK
    } else {
        -2
    }
}

extern "C" fn probe_a5_get(
    _ctx: *const bn_ctx,
    h: u64,
    row: i32,
    name: *const c_char,
    out: *mut i64,
    out_na: *mut u8,
) -> i32 {
    if out.is_null() || out_na.is_null() || name.is_null() {
        return -3;
    }
    if row == 1 {
        // SAFETY: `out_na` was checked non-null above and points to a test-owned slot.
        #[allow(unsafe_code, reason = "test writes caller-owned out_na slot")]
        unsafe {
            *out_na = 1;
        }
    } else {
        // SAFETY: `out` was checked non-null above and points to a test-owned slot.
        #[allow(unsafe_code, reason = "test writes caller-owned out slot")]
        unsafe {
            *out = i64::try_from(h).unwrap_or(0) + i64::from(row) * 10;
        }
        // SAFETY: `out_na` was checked non-null above and points to a test-owned slot.
        #[allow(unsafe_code, reason = "test writes caller-owned out_na slot")]
        unsafe {
            *out_na = 0;
        }
    }
    BN_OK
}

extern "C" fn probe_a6_slice(
    _ctx: *const bn_ctx,
    h: u64,
    r0: i32,
    rc: i32,
    c0: i32,
    cc: i32,
    out: *mut u64,
) -> i32 {
    if out.is_null() {
        return -4;
    }
    // SAFETY: `out` was checked non-null above and points to a test-owned slot.
    #[allow(unsafe_code, reason = "test writes caller-owned u64 out slot")]
    unsafe {
        *out = h + u64::try_from(r0 + rc + c0 + cc).unwrap_or(0);
    }
    BN_OK
}

/// A column of vectors: each word has a value no other has, so a word read from
/// the place of another fails.
extern "C" fn probe_a6_add_vectors(
    _ctx: *const bn_ctx,
    h: u64,
    name: *const c_char,
    values: *const u8,
    len: i32,
    element: i32,
    size: i32,
) -> i32 {
    let is_ours = h == 11 && !name.is_null() && !values.is_null() && values != name.cast();
    if is_ours && (len, element, size) == (12, 10, 4) {
        BN_OK
    } else {
        -4
    }
}

extern "C" fn probe_a6_copy_vector(
    _ctx: *const bn_ctx,
    h: u64,
    row: i32,
    name: *const c_char,
    dest: *mut u8,
    len: i32,
    element: i32,
) -> i32 {
    let is_ours = h == 11 && !name.is_null() && !dest.is_null() && dest.cast_const() != name.cast();
    if is_ours && (row, len, element) == (2, 4, 10) {
        BN_OK
    } else {
        -4
    }
}

extern "C" fn probe_a6_two_handles(
    _ctx: *const bn_ctx,
    first: u64,
    second: u64,
    name: *const c_char,
    values: *const u8,
    len: i32,
    element: i32,
) -> i32 {
    let is_ours = !name.is_null() && !values.is_null() && values != name.cast();
    if is_ours && (first, second, len, element) == (11, 12, 6, 10) {
        BN_OK
    } else {
        -4
    }
}

extern "C" fn probe_a8_search(
    _ctx: *const bn_ctx,
    h: u64,
    name: *const c_char,
    values: *const u8,
    len: i32,
    element: i32,
    model: *const c_char,
    limit: i32,
    out: *mut u64,
) -> i32 {
    let has_texts = !name.is_null() && model == name && values != name.cast();
    if out.is_null() || !has_texts || (h, len, element, limit) != (11, 6, 10, 3) {
        return -4;
    }
    // SAFETY: `out` was checked non-null above and points to a test-owned slot.
    #[allow(unsafe_code, reason = "test writes caller-owned u64 out slot")]
    unsafe {
        *out = 42;
    }
    BN_OK
}

extern "C" fn probe_a7_dot(
    _ctx: *const bn_ctx,
    _p1: *const u8,
    l1: i32,
    e1: i32,
    _p2: *const u8,
    l2: i32,
    e2: i32,
    out: *mut f64,
) -> i32 {
    if out.is_null() || l1 != l2 || e1 != 9 || e2 != 9 {
        return -5;
    }
    // SAFETY: `out` was checked non-null above and points to a test-owned slot.
    #[allow(unsafe_code, reason = "test writes caller-owned f64 out slot")]
    unsafe {
        *out = f64::from(l1) * 2.5;
    }
    BN_OK
}

extern "C" fn probe_a8_select(
    _ctx: *const bn_ctx,
    h: u64,
    _rp: *const u8,
    rl: i32,
    re: i32,
    _cp: *const u8,
    cl: i32,
    ce: i32,
    out: *mut u64,
) -> i32 {
    if out.is_null() || re != 3 || ce != 3 {
        return -6;
    }
    // SAFETY: `out` was checked non-null above and points to a test-owned slot.
    #[allow(unsafe_code, reason = "test writes caller-owned u64 out slot")]
    unsafe {
        *out = h + u64::try_from(rl * 100 + cl).unwrap_or(0);
    }
    BN_OK
}

#[test]
fn call_symbol_dispatches_arities_zero_through_eight() {
    let mut report = bn_report::empty();
    let ctx = test_ctx(&mut report);
    let label = c"col";
    let dummy_bytes = [1_u8, 2, 3, 4];
    assert_arities_zero_to_four(&ctx, label.as_ptr(), &dummy_bytes);
    assert_arities_five_and_six(&ctx, label.as_ptr(), &dummy_bytes);
    assert_vector_shapes(&ctx, label.as_ptr(), &dummy_bytes);
    assert_arities_seven_and_eight(&ctx, &dummy_bytes);
}

#[allow(
    unsafe_code,
    reason = "unit tests verify call_symbol across arities 0..=4 with exact matching extern C targets"
)]
fn assert_arities_zero_to_four(ctx: &bn_ctx, label: *const c_char, dummy_bytes: &[u8; 4]) {
    // SAFETY: probe_a0 matches () -> Int64.
    let v0 = unsafe { call_symbol(sym(probe_a0 as *const c_void), ctx, &[], ResultShape::Int64) }
        .expect("a0");
    assert_eq!(v0, Value::Int64(77));

    // SAFETY: probe_a3_fma matches (f64, f64, f64) -> Float64.
    let v3_fma = unsafe {
        call_symbol(
            sym(probe_a3_fma as *const c_void),
            ctx,
            &[
                Argument::Float64(1e8 + 1.0),
                Argument::Float64(1e8 - 1.0),
                Argument::Float64(-1e16),
            ],
            ResultShape::Float64,
        )
    }
    .expect("fma");
    assert_eq!(v3_fma, Value::Float64(-1.0_f64));

    // SAFETY: probe_a3_fillna matches (Handle, String, f64) -> VoidOrError.
    let v3_fill = unsafe {
        call_symbol(
            sym(probe_a3_fillna as *const c_void),
            ctx,
            &[
                Argument::Handle(10),
                Argument::String(label),
                Argument::Float64(3.5),
            ],
            ResultShape::VoidOrError,
        )
    }
    .expect("fillna");
    assert_eq!(v3_fill, Value::None);

    let vec_f = Argument::Vector(VectorArgument {
        pointer: dummy_bytes.as_ptr(),
        length: 2,
        element: 9,
    });
    // SAFETY: probe_a4_quantile matches (Vector, f64) -> Float64.
    let v4_q = unsafe {
        call_symbol(
            sym(probe_a4_quantile as *const c_void),
            ctx,
            &[vec_f, Argument::Float64(0.75)],
            ResultShape::Float64,
        )
    }
    .expect("quantile");
    assert_eq!(v4_q, Value::Float64(7.5));

    let empty_f = Argument::Vector(VectorArgument {
        pointer: std::ptr::null(),
        length: 0,
        element: 9,
    });
    // SAFETY: probe_a4_mode matches (Vector) -> Float64OrNaOrError.
    let v4_mode_na = unsafe {
        call_symbol(
            sym(probe_a4_mode as *const c_void),
            ctx,
            &[empty_f],
            ResultShape::Float64OrNaOrError,
        )
    }
    .expect("mode NA");
    assert_eq!(v4_mode_na, Value::NotAvailable);
}

#[allow(
    unsafe_code,
    reason = "unit tests verify call_symbol across arities 5..=6 with exact matching extern C targets"
)]
fn assert_arities_five_and_six(ctx: &bn_ctx, label: *const c_char, dummy_bytes: &[u8; 4]) {
    let reg_i = Argument::Region(VectorArgument {
        pointer: dummy_bytes.as_ptr(),
        length: 3,
        element: 3,
    });
    // SAFETY: probe_a5_col matches (Handle, String, Region) -> VoidOrError.
    let v5_col = unsafe {
        call_symbol(
            sym(probe_a5_col as *const c_void),
            ctx,
            &[Argument::Handle(9), Argument::String(label), reg_i],
            ResultShape::VoidOrError,
        )
    }
    .expect("add/copy col");
    assert_eq!(v5_col, Value::None);

    // SAFETY: probe_a5_get matches (Handle, Int32, String) -> Int64OrNaOrError.
    let v5_get_val = unsafe {
        call_symbol(
            sym(probe_a5_get as *const c_void),
            ctx,
            &[
                Argument::Handle(5),
                Argument::Int32(2),
                Argument::String(label),
            ],
            ResultShape::Int64OrNaOrError,
        )
    }
    .expect("get val");
    assert_eq!(v5_get_val, Value::Int64(25));

    // SAFETY: probe_a5_get matches (Handle, Int32, String) -> Int64OrNaOrError.
    let v5_get_na = unsafe {
        call_symbol(
            sym(probe_a5_get as *const c_void),
            ctx,
            &[
                Argument::Handle(5),
                Argument::Int32(1),
                Argument::String(label),
            ],
            ResultShape::Int64OrNaOrError,
        )
    }
    .expect("get na");
    assert_eq!(v5_get_na, Value::NotAvailable);

    // SAFETY: probe_a6_slice matches (Handle, Int32, Int32, Int32, Int32) -> HandleOrError.
    let v6_slice = unsafe {
        call_symbol(
            sym(probe_a6_slice as *const c_void),
            ctx,
            &[
                Argument::Handle(100),
                Argument::Int32(1),
                Argument::Int32(2),
                Argument::Int32(3),
                Argument::Int32(4),
            ],
            ResultShape::HandleOrError,
        )
    }
    .expect("slice");
    assert_eq!(v6_slice, Value::Handle(110));
}

#[allow(
    unsafe_code,
    reason = "unit tests verify call_symbol with exact matching extern C targets"
)]
fn assert_vector_shapes(ctx: &bn_ctx, label: *const c_char, dummy_bytes: &[u8; 4]) {
    let words = |length| VectorArgument {
        pointer: dummy_bytes.as_ptr(),
        length,
        element: 10,
    };
    // SAFETY: probe_a6_add_vectors matches (Handle, String, Vector, Int32) -> VoidOrError.
    let added = unsafe {
        call_symbol(
            sym(probe_a6_add_vectors as *const c_void),
            ctx,
            &[
                Argument::Handle(11),
                Argument::String(label),
                Argument::Vector(words(12)),
                Argument::Int32(4),
            ],
            ResultShape::VoidOrError,
        )
    };
    assert_eq!(added, Ok(Value::None));

    // SAFETY: probe_a6_copy_vector matches (Handle, Int32, String, Region) -> VoidOrError.
    let copied = unsafe {
        call_symbol(
            sym(probe_a6_copy_vector as *const c_void),
            ctx,
            &[
                Argument::Handle(11),
                Argument::Int32(2),
                Argument::String(label),
                Argument::Region(words(4)),
            ],
            ResultShape::VoidOrError,
        )
    };
    assert_eq!(copied, Ok(Value::None));

    // SAFETY: probe_a6_two_handles matches (Handle, Handle, String, Vector) -> VoidOrError.
    let extended = unsafe {
        call_symbol(
            sym(probe_a6_two_handles as *const c_void),
            ctx,
            &[
                Argument::Handle(11),
                Argument::Handle(12),
                Argument::String(label),
                Argument::Vector(words(6)),
            ],
            ResultShape::VoidOrError,
        )
    };
    assert_eq!(extended, Ok(Value::None));

    // SAFETY: probe_a8_search matches (Handle, String, Vector, String, Int32) -> HandleOrError.
    let found = unsafe {
        call_symbol(
            sym(probe_a8_search as *const c_void),
            ctx,
            &[
                Argument::Handle(11),
                Argument::String(label),
                Argument::Vector(words(6)),
                Argument::String(label),
                Argument::Int32(3),
            ],
            ResultShape::HandleOrError,
        )
    };
    assert_eq!(found, Ok(Value::Handle(42)));
}

#[allow(
    unsafe_code,
    reason = "unit tests verify call_symbol across arities 7..=8 with exact matching extern C targets"
)]
fn assert_arities_seven_and_eight(ctx: &bn_ctx, dummy_bytes: &[u8; 4]) {
    // SAFETY: probe_a7_dot matches (Vector, Vector) -> Float64OrError.
    let v7_dot = unsafe {
        call_symbol(
            sym(probe_a7_dot as *const c_void),
            ctx,
            &[
                Argument::Vector(VectorArgument {
                    pointer: dummy_bytes.as_ptr(),
                    length: 4,
                    element: 9,
                }),
                Argument::Vector(VectorArgument {
                    pointer: dummy_bytes.as_ptr(),
                    length: 4,
                    element: 9,
                }),
            ],
            ResultShape::Float64OrError,
        )
    }
    .expect("dot");
    assert_eq!(v7_dot, Value::Float64(10.0));

    // SAFETY: probe_a8_select matches (Handle, Vector, Vector) -> HandleOrError.
    let v8_select = unsafe {
        call_symbol(
            sym(probe_a8_select as *const c_void),
            ctx,
            &[
                Argument::Handle(1000),
                Argument::Vector(VectorArgument {
                    pointer: dummy_bytes.as_ptr(),
                    length: 3,
                    element: 3,
                }),
                Argument::Vector(VectorArgument {
                    pointer: dummy_bytes.as_ptr(),
                    length: 2,
                    element: 3,
                }),
            ],
            ResultShape::HandleOrError,
        )
    }
    .expect("select");
    assert_eq!(v8_select, Value::Handle(1302));
}

#[test]
fn supports_signature_accepts_abi0_shapes_and_refuses_unhandled_combinations() {
    assert!(supports_signature(
        &[Word::Float64, Word::Float64, Word::Float64],
        ResultShape::Float64
    ));
    assert!(supports_signature(
        &[Word::Vector("FLOAT"), Word::Vector("FLOAT")],
        ResultShape::Float64OrError
    ));
    assert!(supports_signature(
        &[
            Word::Handle,
            Word::Vector("INTEGER"),
            Word::Vector("INTEGER")
        ],
        ResultShape::HandleOrError
    ));
    assert!(supports_signature(
        &[Word::Handle, Word::String, Word::Region("FLOAT")],
        ResultShape::VoidOrError
    ));
    assert!(supports_signature(
        &[Word::Handle, Word::Int32, Word::String],
        ResultShape::Int64OrNaOrError
    ));

    assert!(supports_signature(
        &[Word::Handle, Word::Callback],
        ResultShape::HandleOrError
    ));
    assert!(supports_signature(
        &[Word::Handle, Word::String, Word::Callback],
        ResultShape::VoidOrError
    ));
    assert!(supports_signature(
        &[Word::Handle, Word::String, Word::String, Word::Callback],
        ResultShape::VoidOrError
    ));
    assert!(supports_signature(
        &[Word::Handle, Word::Int64],
        ResultShape::CallbackValue
    ));
    assert!(!supports_signature(&[Word::Struct("E")], ResultShape::Void));
    assert!(!supports_signature(&[Word::Int32; 9], ResultShape::Void));
}

/// Writes `1` to the out slot and returns `BN_OK` when `matched`; otherwise
/// leaves the slot alone and returns a non-zero status.
fn probe_outcome(matched: bool, out: *mut u64) -> i32 {
    if !matched || out.is_null() {
        return -1;
    }
    // SAFETY: `out` was checked non-null above and points to a test-owned slot.
    #[allow(unsafe_code, reason = "test writes caller-owned u64 out slot")]
    unsafe {
        *out = 1;
    }
    BN_OK
}

extern "C" fn probe_iiiu(_ctx: *const bn_ctx, a: i32, b: i32, c: i32, out: *mut u64) -> i32 {
    probe_outcome((a, b, c) == (1, 2, 3), out)
}

extern "C" fn probe_uiiiu(
    _ctx: *const bn_ctx,
    h: u64,
    a: i32,
    b: i32,
    c: i32,
    out: *mut u64,
) -> i32 {
    probe_outcome((h, a, b, c) == (41, 1, 2, 3), out)
}

extern "C" fn probe_uuiiiu(
    _ctx: *const bn_ctx,
    handle: u64,
    other: u64,
    first: i32,
    second: i32,
    third: i32,
    out: *mut u64,
) -> i32 {
    probe_outcome(
        (handle, other, first, second, third) == (41, 42, 1, 2, 3),
        out,
    )
}

extern "C" fn probe_uuiuiu(
    _ctx: *const bn_ctx,
    handle: u64,
    other: u64,
    first: i32,
    text: *const c_char,
    second: i32,
    out: *mut u64,
) -> i32 {
    probe_outcome(
        (handle, other, first, second) == (41, 42, 1, 2) && !text.is_null(),
        out,
    )
}

extern "C" fn probe_iiiiiu(
    _ctx: *const bn_ctx,
    first: i32,
    second: i32,
    third: i32,
    fourth: i32,
    fifth: i32,
    out: *mut u64,
) -> i32 {
    probe_outcome(
        (first, second, third, fourth, fifth) == (1, 2, 3, 4, 5),
        out,
    )
}

/// The shapes a provider's `T OR Error` members take when their parameters are
/// a run of `INTEGER`s, alone or after one or two handles (a struct argument
/// spreads into such a run): each argument reaches its own position.
#[allow(
    unsafe_code,
    reason = "unit test verifies call_symbol with exact matching extern C targets"
)]
#[test]
fn call_symbol_dispatches_integer_runs_after_handles() {
    let mut report = bn_report::empty();
    let ctx = test_ctx(&mut report);
    let text = c"text";
    let (h, g) = (Argument::Handle(41), Argument::Handle(42));
    let i = |n: i32| Argument::Int32(n);
    let cases: [(*const c_void, Vec<Argument>); 5] = [
        (probe_iiiu as *const c_void, vec![i(1), i(2), i(3)]),
        (probe_uiiiu as *const c_void, vec![h, i(1), i(2), i(3)]),
        (probe_uuiiiu as *const c_void, vec![h, g, i(1), i(2), i(3)]),
        (
            probe_uuiuiu as *const c_void,
            vec![h, g, i(1), Argument::String(text.as_ptr()), i(2)],
        ),
        (
            probe_iiiiiu as *const c_void,
            vec![i(1), i(2), i(3), i(4), i(5)],
        ),
    ];
    for (index, (probe, arguments)) in cases.iter().enumerate() {
        // SAFETY: each probe matches its arguments followed by a `u64` out slot.
        let value =
            unsafe { call_symbol(sym(*probe), &ctx, arguments, ResultShape::HandleOrError) };
        assert_eq!(value.ok(), Some(Value::Handle(1)), "case {index}");
    }
}

// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Safe marshalling, signature planning, and load-time validation between
//! `bn_abi::thunk` shapes and the C ABI invoker in [`crate::os`].

use std::ffi::c_char;

use bn_abi::BN_OK;
use bn_abi::thunk::{Argument, Failure, ResultShape, Value, Word};

pub(crate) const ERR_UNSUPPORTED_SIGNATURE: i32 = -100;

/// Coarse C ABI register/stack slot class for one flat argument after `ctx`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum FlatKind {
    I32,
    U64,
    F64,
}

#[derive(Clone, Copy)]
pub(crate) enum FlatArg {
    I32(i32),
    U64(u64),
    F64(f64),
}

impl FlatArg {
    const fn kind(self) -> FlatKind {
        match self {
            Self::I32(_) => FlatKind::I32,
            Self::U64(_) => FlatKind::U64,
            Self::F64(_) => FlatKind::F64,
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) enum FlatRet {
    Void,
    I32,
    I64,
    U64,
    F64,
    Ptr,
}

pub(crate) enum FlatRetValue {
    Void,
    I32(i32),
    I64(i64),
    U64(u64),
    F64(f64),
    Ptr(*mut c_char),
}

/// Every ABI-0 flat argument signature supported for dynamic `bni` calls.
/// `I` = `i32`, `U` = `u64`, `F` = `f64` (after the leading `*const bn_ctx`).
#[allow(
    clippy::upper_case_acronyms,
    reason = "compact positional ABI slot codes keep plan names readable"
)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum DispatchPlan {
    A0,
    // Arity 1 (all 3)
    A1I,
    A1U,
    A1F,
    // Arity 2 (all 9)
    A2II,
    A2IU,
    A2IF,
    A2UI,
    A2UU,
    A2UF,
    A2FI,
    A2FU,
    A2FF,
    // Arity 3 (all 27)
    A3III,
    A3IIU,
    A3IIF,
    A3IUI,
    A3IUU,
    A3IUF,
    A3IFI,
    A3IFU,
    A3IFF,
    A3UII,
    A3UIU,
    A3UIF,
    A3UUI,
    A3UUU,
    A3UUF,
    A3UFI,
    A3UFU,
    A3UFF,
    A3FII,
    A3FIU,
    A3FIF,
    A3FUI,
    A3FUU,
    A3FUF,
    A3FFI,
    A3FFU,
    A3FFF,
    // Arity 4
    A4UIIU,
    A4UIIF,
    A4UIII,
    A4UUII,
    A4UIUU,
    A4UUUU,
    A4UUIU,
    A4UUFU,
    A4UFUU,
    A4IUUU,
    A4FFFU,
    A4UIFU,
    A4FUUU,
    A4UIUI,
    A4IIUU,
    A4IIIU,
    // Arity 5
    A5UUUII,
    A5UIUUU,
    A5UUUUU,
    A5UIIUU,
    A5UUIIU,
    A5UUUIU,
    A5UUIUU,
    A5UIIFU,
    A5UUFUU,
    A5IUIUU,
    A5UUUUI,
    A5FFUUU,
    A5IUUUU,
    A5FUUUU,
    A5UIIUI,
    A5UIIIU,
    A5IIIIU,
    // Arity 6
    A6UUUUUI,
    A6UIIIIU,
    A6UUUIIU,
    A6UIIUII,
    A6UUUUUU,
    A6UUUUIU,
    A6UUUIUU,
    A6UUFIIU,
    A6UUIIUU,
    A6UUIFUU,
    A6UIIFUU,
    A6UUIIIU,
    A6UUIUIU,
    A6IIIIIU,
    A6UUUIII,
    A6UIUUII,
    A6UUUUII,
    // Arity 7
    A7UUUUUIU,
    A7UUUUUUI,
    A7UIIUIIU,
    A7UUUUUUU,
    A7UUUIIUU,
    A7UUIUUII,
    A7UUUUIIU,
    A7UIIUUII,
    // Arity 8
    A8UUUUUUUI,
    A8UUUUUUIU,
    A8UUIIUIIU,
    A8UUUUUUUU,
    A8UIIUIIUU,
    A8UUUIIUII,
    A8UUUIIUIU,
    // Arity 9
    A9UUUUUIIIU,
    // Arity 19 (a constructor of numeric options)
    A19IIIIIIIIIIIIIIIIIIU,
}

#[rustfmt::skip]
#[allow(clippy::too_many_lines, reason = "flat lookup table maps ABI slot tuples 1:1 to DispatchPlan")]
pub(crate) fn plan_for(kinds: &[FlatKind]) -> Option<DispatchPlan> {
    use FlatKind::{F64 as F, I32 as I, U64 as U};
    Some(match kinds {
        [] => DispatchPlan::A0,

        [I] => DispatchPlan::A1I,
        [U] => DispatchPlan::A1U,
        [F] => DispatchPlan::A1F,

        [I, I] => DispatchPlan::A2II,
        [I, U] => DispatchPlan::A2IU,
        [I, F] => DispatchPlan::A2IF,
        [U, I] => DispatchPlan::A2UI,
        [U, U] => DispatchPlan::A2UU,
        [U, F] => DispatchPlan::A2UF,
        [F, I] => DispatchPlan::A2FI,
        [F, U] => DispatchPlan::A2FU,
        [F, F] => DispatchPlan::A2FF,

        [I, I, I] => DispatchPlan::A3III,
        [I, I, U] => DispatchPlan::A3IIU,
        [I, I, F] => DispatchPlan::A3IIF,
        [I, U, I] => DispatchPlan::A3IUI,
        [I, U, U] => DispatchPlan::A3IUU,
        [I, U, F] => DispatchPlan::A3IUF,
        [I, F, I] => DispatchPlan::A3IFI,
        [I, F, U] => DispatchPlan::A3IFU,
        [I, F, F] => DispatchPlan::A3IFF,
        [U, I, I] => DispatchPlan::A3UII,
        [U, I, U] => DispatchPlan::A3UIU,
        [U, I, F] => DispatchPlan::A3UIF,
        [U, U, I] => DispatchPlan::A3UUI,
        [U, U, U] => DispatchPlan::A3UUU,
        [U, U, F] => DispatchPlan::A3UUF,
        [U, F, I] => DispatchPlan::A3UFI,
        [U, F, U] => DispatchPlan::A3UFU,
        [U, F, F] => DispatchPlan::A3UFF,
        [F, I, I] => DispatchPlan::A3FII,
        [F, I, U] => DispatchPlan::A3FIU,
        [F, I, F] => DispatchPlan::A3FIF,
        [F, U, I] => DispatchPlan::A3FUI,
        [F, U, U] => DispatchPlan::A3FUU,
        [F, U, F] => DispatchPlan::A3FUF,
        [F, F, I] => DispatchPlan::A3FFI,
        [F, F, U] => DispatchPlan::A3FFU,
        [F, F, F] => DispatchPlan::A3FFF,

        [U, I, I, U] => DispatchPlan::A4UIIU,
        [U, I, I, F] => DispatchPlan::A4UIIF,
        [U, I, I, I] => DispatchPlan::A4UIII,
        [U, U, I, I] => DispatchPlan::A4UUII,
        [U, I, U, U] => DispatchPlan::A4UIUU,
        [U, U, U, U] => DispatchPlan::A4UUUU,
        [U, U, I, U] => DispatchPlan::A4UUIU,
        [U, U, F, U] => DispatchPlan::A4UUFU,
        [U, F, U, U] => DispatchPlan::A4UFUU,
        [I, U, U, U] => DispatchPlan::A4IUUU,
        [F, F, F, U] => DispatchPlan::A4FFFU,
        [U, I, F, U] => DispatchPlan::A4UIFU,
        [F, U, U, U] => DispatchPlan::A4FUUU,
        [U, I, U, I] => DispatchPlan::A4UIUI,
        [I, I, U, U] => DispatchPlan::A4IIUU,
        [I, I, I, U] => DispatchPlan::A4IIIU,

        [U, U, U, I, I] => DispatchPlan::A5UUUII,
        [U, I, U, U, U] => DispatchPlan::A5UIUUU,
        [U, U, U, U, U] => DispatchPlan::A5UUUUU,
        [U, I, I, U, U] => DispatchPlan::A5UIIUU,
        [U, U, I, I, U] => DispatchPlan::A5UUIIU,
        [U, U, U, I, U] => DispatchPlan::A5UUUIU,
        [U, U, I, U, U] => DispatchPlan::A5UUIUU,
        [U, I, I, F, U] => DispatchPlan::A5UIIFU,
        [U, U, F, U, U] => DispatchPlan::A5UUFUU,
        [I, U, I, U, U] => DispatchPlan::A5IUIUU,
        [U, U, U, U, I] => DispatchPlan::A5UUUUI,
        [F, F, U, U, U] => DispatchPlan::A5FFUUU,
        [I, U, U, U, U] => DispatchPlan::A5IUUUU,
        [F, U, U, U, U] => DispatchPlan::A5FUUUU,
        [U, I, I, U, I] => DispatchPlan::A5UIIUI,
        [U, I, I, I, U] => DispatchPlan::A5UIIIU,
        [I, I, I, I, U] => DispatchPlan::A5IIIIU,

        [U, U, U, U, U, I] => DispatchPlan::A6UUUUUI,
        [U, I, I, I, I, U] => DispatchPlan::A6UIIIIU,
        [U, U, U, I, I, U] => DispatchPlan::A6UUUIIU,
        [U, I, I, U, I, I] => DispatchPlan::A6UIIUII,
        [U, U, U, U, U, U] => DispatchPlan::A6UUUUUU,
        [U, U, U, U, I, U] => DispatchPlan::A6UUUUIU,
        [U, U, U, I, U, U] => DispatchPlan::A6UUUIUU,
        [U, U, F, I, I, U] => DispatchPlan::A6UUFIIU,
        [U, U, I, I, U, U] => DispatchPlan::A6UUIIUU,
        [U, U, I, F, U, U] => DispatchPlan::A6UUIFUU,
        [U, I, I, F, U, U] => DispatchPlan::A6UIIFUU,
        [U, U, I, I, I, U] => DispatchPlan::A6UUIIIU,
        [U, U, I, U, I, U] => DispatchPlan::A6UUIUIU,
        [I, I, I, I, I, U] => DispatchPlan::A6IIIIIU,
        [U, U, U, I, I, I] => DispatchPlan::A6UUUIII,
        [U, I, U, U, I, I] => DispatchPlan::A6UIUUII,
        [U, U, U, U, I, I] => DispatchPlan::A6UUUUII,

        [U, U, U, U, U, I, U] => DispatchPlan::A7UUUUUIU,
        [U, U, U, U, U, U, I] => DispatchPlan::A7UUUUUUI,
        [U, I, I, U, I, I, U] => DispatchPlan::A7UIIUIIU,
        [U, U, U, U, U, U, U] => DispatchPlan::A7UUUUUUU,
        [U, U, U, I, I, U, U] => DispatchPlan::A7UUUIIUU,
        [U, U, I, U, U, I, I] => DispatchPlan::A7UUIUUII,
        [U, U, U, U, I, I, U] => DispatchPlan::A7UUUUIIU,
        [U, I, I, U, U, I, I] => DispatchPlan::A7UIIUUII,

        [U, U, U, U, U, U, U, I] => DispatchPlan::A8UUUUUUUI,
        [U, U, U, U, U, U, I, U] => DispatchPlan::A8UUUUUUIU,
        [U, U, I, I, U, I, I, U] => DispatchPlan::A8UUIIUIIU,
        [U, U, U, U, U, U, U, U] => DispatchPlan::A8UUUUUUUU,
        [U, I, I, U, I, I, U, U] => DispatchPlan::A8UIIUIIUU,
        [U, U, U, I, I, U, I, I] => DispatchPlan::A8UUUIIUII,
        [U, U, U, I, I, U, I, U] => DispatchPlan::A8UUUIIUIU,

        [U, U, U, U, U, I, I, I, U] => DispatchPlan::A9UUUUUIIIU,
        [I, I, I, I, I, I, I, I, I, I, I, I, I, I, I, I, I, I, U] => {
            DispatchPlan::A19IIIIIIIIIIIIIIIIIIU
        }
        _ => return None,
    })
}

/// Answers at provider load time whether [`crate::call_symbol`] supports a
/// member's `(params, result)` signature so unsupported shapes are refused
/// upfront instead of failing during execution.
#[must_use]
pub fn supports_signature(params: &[Word], result: ResultShape) -> bool {
    let mut kinds = Vec::with_capacity(params.len() + 2);
    for word in params {
        match word {
            Word::Int32 | Word::Boolean => kinds.push(FlatKind::I32),
            Word::Int64 | Word::Handle | Word::String | Word::Address => kinds.push(FlatKind::U64),
            Word::Float64 => kinds.push(FlatKind::F64),
            Word::Endpoint | Word::Cidr => {
                kinds.push(FlatKind::U64);
                kinds.push(FlatKind::I32);
            }
            Word::Vector(_) | Word::Region(_) => {
                kinds.push(FlatKind::U64);
                kinds.push(FlatKind::I32);
                kinds.push(FlatKind::I32);
            }
            Word::Callback => {
                kinds.push(FlatKind::U64);
                kinds.push(FlatKind::U64);
                kinds.push(FlatKind::U64);
                kinds.push(FlatKind::U64);
                kinds.push(FlatKind::I32);
            }
            Word::Struct(_) => return false,
        }
    }
    match result {
        ResultShape::Status
        | ResultShape::Void
        | ResultShape::VoidOrError
        | ResultShape::Int32
        | ResultShape::Int64
        | ResultShape::Float64
        | ResultShape::Boolean
        | ResultShape::String
        | ResultShape::Address
        | ResultShape::Handle
        | ResultShape::ErrorOrNa => {}
        ResultShape::StringOrError
        | ResultShape::AddressOrError
        | ResultShape::HandleOrError
        | ResultShape::Int64OrError
        | ResultShape::Float64OrError
        | ResultShape::BooleanOrError => kinds.push(FlatKind::U64),
        ResultShape::Int64OrNaOrError
        | ResultShape::Float64OrNaOrError
        | ResultShape::StringOrNaOrError
        | ResultShape::BooleanOrNaOrError
        | ResultShape::CallbackValue => {
            kinds.push(FlatKind::U64);
            kinds.push(FlatKind::U64);
        }
    }
    plan_for(&kinds).is_some()
}

fn addr_to_u64(addr: usize) -> u64 {
    const {
        assert!(
            std::mem::size_of::<usize>() == std::mem::size_of::<u64>(),
            "u64_ptr_slot"
        );
    }
    u64::try_from(addr).unwrap_or(0)
}

fn ptr_to_u64<T>(ptr: *const T) -> u64 {
    addr_to_u64(ptr.expose_provenance())
}

fn mut_ptr_to_u64<T>(ptr: *mut T) -> u64 {
    addr_to_u64(ptr.expose_provenance())
}

fn flatten_args(args: &[Argument]) -> Result<Vec<FlatArg>, Failure> {
    let mut flat = Vec::with_capacity(args.len() + 2);
    for arg in args {
        match *arg {
            Argument::Int32(value) | Argument::Boolean(value) => flat.push(FlatArg::I32(value)),
            Argument::Int64(value) => {
                flat.push(FlatArg::U64(u64::from_ne_bytes(value.to_ne_bytes())));
            }
            Argument::Float64(value) => flat.push(FlatArg::F64(value)),
            Argument::String(ptr) | Argument::Address(ptr) => {
                flat.push(FlatArg::U64(ptr_to_u64(ptr)));
            }
            Argument::Handle(value) => flat.push(FlatArg::U64(value)),
            Argument::Endpoint(endpoint) => {
                flat.push(FlatArg::U64(ptr_to_u64(endpoint.address)));
                flat.push(FlatArg::I32(endpoint.port));
            }
            Argument::Cidr(cidr) => {
                flat.push(FlatArg::U64(ptr_to_u64(cidr.net)));
                flat.push(FlatArg::I32(cidr.prefix));
            }
            Argument::Vector(vec_arg) | Argument::Region(vec_arg) => {
                flat.push(FlatArg::U64(ptr_to_u64(vec_arg.pointer)));
                flat.push(FlatArg::I32(vec_arg.length));
                flat.push(FlatArg::I32(vec_arg.element));
            }
            Argument::Callback(cb) => {
                let task_addr = cb.task.map_or(0, |f| addr_to_u64(f as usize));
                let drop_addr = cb.drop_context.map_or(0, |f| addr_to_u64(f as usize));
                flat.push(FlatArg::U64(task_addr));
                flat.push(FlatArg::U64(mut_ptr_to_u64(cb.context)));
                flat.push(FlatArg::U64(drop_addr));
                flat.push(FlatArg::U64(ptr_to_u64(cb.arguments)));
                flat.push(FlatArg::I32(cb.argument_count.cast_signed()));
            }
            Argument::Struct(_) => {
                return Err(Failure {
                    status: ERR_UNSUPPORTED_SIGNATURE,
                });
            }
        }
    }
    Ok(flat)
}

fn plan_dispatch(
    flat: &[FlatArg],
    ret: FlatRet,
    call: impl FnOnce(DispatchPlan, &[FlatArg], FlatRet) -> Result<FlatRetValue, Failure>,
) -> Result<FlatRetValue, Failure> {
    let kinds: Vec<FlatKind> = flat.iter().copied().map(FlatArg::kind).collect();
    let plan = plan_for(&kinds).ok_or(Failure {
        status: ERR_UNSUPPORTED_SIGNATURE,
    })?;
    call(plan, flat, ret)
}

/// Marshals ABI-0 arguments and converts the return value or out-parameter
/// according to `result`, delegating the low-level C ABI call to `call`.
#[allow(
    clippy::too_many_lines,
    reason = "covers every ABI-0 ResultShape cleanly"
)]
pub(crate) fn invoke_thunk(
    args: &[Argument],
    result: ResultShape,
    call: impl FnOnce(DispatchPlan, &[FlatArg], FlatRet) -> Result<FlatRetValue, Failure>,
) -> Result<Value, Failure> {
    let mut flat = flatten_args(args)?;
    match result {
        ResultShape::Void => {
            let _ = plan_dispatch(&flat, FlatRet::Void, call)?;
            Ok(Value::None)
        }
        ResultShape::Status | ResultShape::VoidOrError => {
            call_status(&flat, call)?;
            Ok(Value::None)
        }
        ResultShape::ErrorOrNa => {
            call_status(&flat, call)?;
            Ok(Value::NotAvailable)
        }
        ResultShape::Int32 => {
            let FlatRetValue::I32(value) = plan_dispatch(&flat, FlatRet::I32, call)? else {
                return Err(Failure {
                    status: ERR_UNSUPPORTED_SIGNATURE,
                });
            };
            Ok(Value::Int64(i64::from(value)))
        }
        ResultShape::Int64 => {
            let FlatRetValue::I64(value) = plan_dispatch(&flat, FlatRet::I64, call)? else {
                return Err(Failure {
                    status: ERR_UNSUPPORTED_SIGNATURE,
                });
            };
            Ok(Value::Int64(value))
        }
        ResultShape::Float64 => {
            let FlatRetValue::F64(value) = plan_dispatch(&flat, FlatRet::F64, call)? else {
                return Err(Failure {
                    status: ERR_UNSUPPORTED_SIGNATURE,
                });
            };
            Ok(Value::Float64(value))
        }
        ResultShape::Boolean => {
            let FlatRetValue::I32(value) = plan_dispatch(&flat, FlatRet::I32, call)? else {
                return Err(Failure {
                    status: ERR_UNSUPPORTED_SIGNATURE,
                });
            };
            Ok(Value::Boolean(value != 0))
        }
        ResultShape::String => {
            let FlatRetValue::Ptr(value) = plan_dispatch(&flat, FlatRet::Ptr, call)? else {
                return Err(Failure {
                    status: ERR_UNSUPPORTED_SIGNATURE,
                });
            };
            Ok(Value::String(value))
        }
        ResultShape::Address => {
            let FlatRetValue::Ptr(value) = plan_dispatch(&flat, FlatRet::Ptr, call)? else {
                return Err(Failure {
                    status: ERR_UNSUPPORTED_SIGNATURE,
                });
            };
            Ok(Value::Address(value))
        }
        ResultShape::Handle => {
            let FlatRetValue::U64(value) = plan_dispatch(&flat, FlatRet::U64, call)? else {
                return Err(Failure {
                    status: ERR_UNSUPPORTED_SIGNATURE,
                });
            };
            Ok(Value::Handle(value))
        }
        ResultShape::Int64OrError => {
            let mut out: i64 = 0;
            flat.push(FlatArg::U64(mut_ptr_to_u64(&raw mut out)));
            call_status(&flat, call)?;
            Ok(Value::Int64(out))
        }
        ResultShape::Float64OrError => {
            let mut out: f64 = 0.0;
            flat.push(FlatArg::U64(mut_ptr_to_u64(&raw mut out)));
            call_status(&flat, call)?;
            Ok(Value::Float64(out))
        }
        ResultShape::BooleanOrError => {
            let mut out: i32 = 0;
            flat.push(FlatArg::U64(mut_ptr_to_u64(&raw mut out)));
            call_status(&flat, call)?;
            Ok(Value::Boolean(out != 0))
        }
        ResultShape::StringOrError => {
            let mut out: *mut c_char = std::ptr::null_mut();
            flat.push(FlatArg::U64(mut_ptr_to_u64(&raw mut out)));
            call_status(&flat, call)?;
            Ok(Value::String(out))
        }
        ResultShape::AddressOrError => {
            let mut out: *mut c_char = std::ptr::null_mut();
            flat.push(FlatArg::U64(mut_ptr_to_u64(&raw mut out)));
            call_status(&flat, call)?;
            Ok(Value::Address(out))
        }
        ResultShape::HandleOrError => {
            let mut out: u64 = 0;
            flat.push(FlatArg::U64(mut_ptr_to_u64(&raw mut out)));
            call_status(&flat, call)?;
            Ok(Value::Handle(out))
        }
        ResultShape::Int64OrNaOrError => {
            let mut out: i64 = 0;
            let mut is_na: u8 = 0;
            flat.push(FlatArg::U64(mut_ptr_to_u64(&raw mut out)));
            flat.push(FlatArg::U64(mut_ptr_to_u64(&raw mut is_na)));
            call_status(&flat, call)?;
            Ok(if is_na != 0 {
                Value::NotAvailable
            } else {
                Value::Int64(out)
            })
        }
        ResultShape::Float64OrNaOrError => {
            let mut out: f64 = 0.0;
            let mut is_na: u8 = 0;
            flat.push(FlatArg::U64(mut_ptr_to_u64(&raw mut out)));
            flat.push(FlatArg::U64(mut_ptr_to_u64(&raw mut is_na)));
            call_status(&flat, call)?;
            Ok(if is_na != 0 {
                Value::NotAvailable
            } else {
                Value::Float64(out)
            })
        }
        ResultShape::BooleanOrNaOrError => {
            let mut out: i32 = 0;
            let mut is_na: u8 = 0;
            flat.push(FlatArg::U64(mut_ptr_to_u64(&raw mut out)));
            flat.push(FlatArg::U64(mut_ptr_to_u64(&raw mut is_na)));
            call_status(&flat, call)?;
            Ok(if is_na != 0 {
                Value::NotAvailable
            } else {
                Value::Boolean(out != 0)
            })
        }
        ResultShape::StringOrNaOrError => {
            let mut out: *mut c_char = std::ptr::null_mut();
            let mut is_na: u8 = 0;
            flat.push(FlatArg::U64(mut_ptr_to_u64(&raw mut out)));
            flat.push(FlatArg::U64(mut_ptr_to_u64(&raw mut is_na)));
            call_status(&flat, call)?;
            Ok(if is_na != 0 {
                Value::NotAvailable
            } else {
                Value::String(out)
            })
        }
        ResultShape::CallbackValue => {
            let mut result = bn_abi::callback::BnCallbackValue::null();
            let mut error = bn_abi::callback::BnCallbackError::empty();
            flat.push(FlatArg::U64(mut_ptr_to_u64(&raw mut result)));
            flat.push(FlatArg::U64(mut_ptr_to_u64(&raw mut error)));
            call_status(&flat, call)?;
            let (kind, bits, ptr) = result.unpack_bits();
            Ok(Value::CallbackResult { kind, bits, ptr })
        }
    }
}

fn call_status(
    flat: &[FlatArg],
    call: impl FnOnce(DispatchPlan, &[FlatArg], FlatRet) -> Result<FlatRetValue, Failure>,
) -> Result<(), Failure> {
    let FlatRetValue::I32(status) = plan_dispatch(flat, FlatRet::I32, call)? else {
        return Err(Failure {
            status: ERR_UNSUPPORTED_SIGNATURE,
        });
    };
    if status == BN_OK {
        Ok(())
    } else {
        Err(Failure { status })
    }
}

#[cfg(test)]
#[path = "dispatch_tests.rs"]
mod tests;

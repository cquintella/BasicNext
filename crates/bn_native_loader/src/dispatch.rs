// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Safe marshalling between `bn_abi::thunk` arguments/results and the flat C
//! ABI dispatcher in [`crate::os`].

use std::ffi::c_char;

use bn_abi::thunk::{Argument, Failure, ResultShape, Value};
use bn_abi::{BN_OK, bn_ctx};

use crate::os::{
    ERR_UNSUPPORTED_SIGNATURE, FlatArg, FlatRet, FlatRetValue, SymbolPtr, dispatch_flat,
};

fn ptr_to_u64<T>(ptr: *const T) -> u64 {
    u64::try_from(ptr.expose_provenance()).unwrap_or(0)
}

fn mut_ptr_to_u64<T>(ptr: *mut T) -> u64 {
    u64::try_from(ptr.expose_provenance()).unwrap_or(0)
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
            Argument::Struct(ptr) => flat.push(FlatArg::U64(ptr_to_u64(ptr))),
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
            Argument::Callback(_) => {
                return Err(Failure {
                    status: ERR_UNSUPPORTED_SIGNATURE,
                });
            }
        }
    }
    Ok(flat)
}

/// Calls a dynamically loaded ABI-0 function pointer with marshalled arguments
/// and converts its return value or out-parameter according to `result`.
///
/// # Errors
///
/// Returns `Failure` when the callee returns a non-zero error status or the
/// signature shape is unsupported.
#[allow(
    clippy::too_many_lines,
    reason = "covers every ABI-0 ResultShape cleanly"
)]
pub fn invoke_thunk(
    ptr: SymbolPtr,
    ctx: &bn_ctx,
    args: &[Argument],
    result: ResultShape,
) -> Result<Value, Failure> {
    let mut flat = flatten_args(args)?;
    let ctx_ptr = std::ptr::from_ref(ctx);
    match result {
        ResultShape::Void => {
            let _ = dispatch_flat(ptr, ctx_ptr, &flat, FlatRet::Void)?;
            Ok(Value::None)
        }
        ResultShape::Status | ResultShape::VoidOrError => {
            let FlatRetValue::I32(status) = dispatch_flat(ptr, ctx_ptr, &flat, FlatRet::I32)?
            else {
                return Err(Failure {
                    status: ERR_UNSUPPORTED_SIGNATURE,
                });
            };
            if status == BN_OK {
                Ok(Value::None)
            } else {
                Err(Failure { status })
            }
        }
        ResultShape::ErrorOrNa => {
            let FlatRetValue::I32(status) = dispatch_flat(ptr, ctx_ptr, &flat, FlatRet::I32)?
            else {
                return Err(Failure {
                    status: ERR_UNSUPPORTED_SIGNATURE,
                });
            };
            if status == BN_OK {
                Ok(Value::NotAvailable)
            } else {
                Err(Failure { status })
            }
        }
        ResultShape::Int32 => {
            let FlatRetValue::I32(value) = dispatch_flat(ptr, ctx_ptr, &flat, FlatRet::I32)? else {
                return Err(Failure {
                    status: ERR_UNSUPPORTED_SIGNATURE,
                });
            };
            Ok(Value::Int64(i64::from(value)))
        }
        ResultShape::Int64 => {
            let FlatRetValue::I64(value) = dispatch_flat(ptr, ctx_ptr, &flat, FlatRet::I64)? else {
                return Err(Failure {
                    status: ERR_UNSUPPORTED_SIGNATURE,
                });
            };
            Ok(Value::Int64(value))
        }
        ResultShape::Float64 => {
            let FlatRetValue::F64(value) = dispatch_flat(ptr, ctx_ptr, &flat, FlatRet::F64)? else {
                return Err(Failure {
                    status: ERR_UNSUPPORTED_SIGNATURE,
                });
            };
            Ok(Value::Float64(value))
        }
        ResultShape::Boolean => {
            let FlatRetValue::I32(value) = dispatch_flat(ptr, ctx_ptr, &flat, FlatRet::I32)? else {
                return Err(Failure {
                    status: ERR_UNSUPPORTED_SIGNATURE,
                });
            };
            Ok(Value::Boolean(value != 0))
        }
        ResultShape::String => {
            let FlatRetValue::Ptr(value) = dispatch_flat(ptr, ctx_ptr, &flat, FlatRet::Ptr)? else {
                return Err(Failure {
                    status: ERR_UNSUPPORTED_SIGNATURE,
                });
            };
            Ok(Value::String(value))
        }
        ResultShape::Address => {
            let FlatRetValue::Ptr(value) = dispatch_flat(ptr, ctx_ptr, &flat, FlatRet::Ptr)? else {
                return Err(Failure {
                    status: ERR_UNSUPPORTED_SIGNATURE,
                });
            };
            Ok(Value::Address(value))
        }
        ResultShape::Handle => {
            let FlatRetValue::U64(value) = dispatch_flat(ptr, ctx_ptr, &flat, FlatRet::U64)? else {
                return Err(Failure {
                    status: ERR_UNSUPPORTED_SIGNATURE,
                });
            };
            Ok(Value::Handle(value))
        }
        ResultShape::Int64OrError => {
            let mut out: i64 = 0;
            flat.push(FlatArg::U64(mut_ptr_to_u64(&raw mut out)));
            call_status(ptr, ctx_ptr, &flat)?;
            Ok(Value::Int64(out))
        }
        ResultShape::Float64OrError => {
            let mut out: f64 = 0.0;
            flat.push(FlatArg::U64(mut_ptr_to_u64(&raw mut out)));
            call_status(ptr, ctx_ptr, &flat)?;
            Ok(Value::Float64(out))
        }
        ResultShape::Float64OrNa => {
            let mut out: f64 = 0.0;
            flat.push(FlatArg::U64(mut_ptr_to_u64(&raw mut out)));
            let FlatRetValue::I32(status) = dispatch_flat(ptr, ctx_ptr, &flat, FlatRet::I32)?
            else {
                return Err(Failure {
                    status: ERR_UNSUPPORTED_SIGNATURE,
                });
            };
            if status == BN_OK {
                Ok(Value::Float64(out))
            } else {
                Ok(Value::NotAvailable)
            }
        }
        ResultShape::BooleanOrError => {
            let mut out: i32 = 0;
            flat.push(FlatArg::U64(mut_ptr_to_u64(&raw mut out)));
            call_status(ptr, ctx_ptr, &flat)?;
            Ok(Value::Boolean(out != 0))
        }
        ResultShape::StringOrError => {
            let mut out: *mut c_char = std::ptr::null_mut();
            flat.push(FlatArg::U64(mut_ptr_to_u64(&raw mut out)));
            call_status(ptr, ctx_ptr, &flat)?;
            Ok(Value::String(out))
        }
        ResultShape::AddressOrError => {
            let mut out: *mut c_char = std::ptr::null_mut();
            flat.push(FlatArg::U64(mut_ptr_to_u64(&raw mut out)));
            call_status(ptr, ctx_ptr, &flat)?;
            Ok(Value::Address(out))
        }
        ResultShape::HandleOrError => {
            let mut out: u64 = 0;
            flat.push(FlatArg::U64(mut_ptr_to_u64(&raw mut out)));
            call_status(ptr, ctx_ptr, &flat)?;
            Ok(Value::Handle(out))
        }
        ResultShape::Int64OrNaOrError => {
            let mut out: i64 = 0;
            let mut is_na: u8 = 0;
            flat.push(FlatArg::U64(mut_ptr_to_u64(&raw mut out)));
            flat.push(FlatArg::U64(mut_ptr_to_u64(&raw mut is_na)));
            call_status(ptr, ctx_ptr, &flat)?;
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
            call_status(ptr, ctx_ptr, &flat)?;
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
            call_status(ptr, ctx_ptr, &flat)?;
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
            call_status(ptr, ctx_ptr, &flat)?;
            Ok(if is_na != 0 {
                Value::NotAvailable
            } else {
                Value::String(out)
            })
        }
        ResultShape::CallbackValue => Err(Failure {
            status: ERR_UNSUPPORTED_SIGNATURE,
        }),
    }
}

fn call_status(ptr: SymbolPtr, ctx_ptr: *const bn_ctx, flat: &[FlatArg]) -> Result<(), Failure> {
    let FlatRetValue::I32(status) = dispatch_flat(ptr, ctx_ptr, flat, FlatRet::I32)? else {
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

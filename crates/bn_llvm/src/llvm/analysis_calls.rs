#![allow(clippy::wildcard_imports)]
use super::*;

#[allow(clippy::too_many_arguments, clippy::trivially_copy_pass_by_ref)]
pub(crate) fn call_instruction_supported(
    module: &Module,
    function: &Function,
    instruction: &Instruction,
    callee: &ValueId,
    arguments: &[ValueId],
    values: &HashMap<ValueId, Type>,
    functions: &HashMap<ValueId, &str>,
    strings: &[(ValueId, String)],
    module_functions: &std::collections::HashSet<&str>,
) -> Result<bool, LoweringError> {
    Ok(match functions.get(callee).copied() {
        Some(bn_ir::names::FOR_CONDITION) => for_condition_supported(arguments, values),
        Some(bn_ir::names::FOR_FITS) => for_fits_supported(arguments, values),
        Some(bn_ir::names::STOPPING | bn_ir::names::STOP_CODE) => arguments.is_empty(),
        Some(bn_ir::names::REQUIRE_LIVE) => {
            matches!(arguments, [arg] if values.get(arg) == Some(&Type::Boolean))
        }
        Some("HOST.Random.Seed") => arguments.len() == 1,
        Some("HOST.Random.Random") => arguments.is_empty(),
        Some(name) if is_bn_rt_host_call(name) => bn_rt_call_supported(name, arguments, values),
        Some(name) if native_call::native_binding(module, name).is_some() => {
            let lowered = native_call::native_binding(module, name).is_some_and(|binding| {
                native_call::call_arity_matches(name, binding, arguments.len())
                    && native_call::lowering_supported(binding)
                    && native_call::struct_arguments_supported(module, binding, arguments, values)
                    && native_call::callback_arguments_supported(binding, arguments, functions)
            });
            if !lowered {
                return Err(unsupported_instruction(
                    module,
                    function,
                    instruction,
                    &unsupported_call_detail(module, name),
                ));
            }
            true
        }
        Some("TimeZone.Parse") => {
            arguments.len() == 1
                && strings.iter().any(|(value, text)| {
                    Some(value) == arguments.first() && bn_types::text::is_timezone_id(text)
                })
        }
        Some("Date.Parse" | "Time.Parse" | "Timestamp.Parse") => {
            arguments.len() == 1 && values.get(&arguments[0]) == Some(&Type::String)
        }
        Some("Timestamp.Format") => {
            arguments.len() == 1
                && values
                    .get(&arguments[0])
                    .is_some_and(|ty| matches!(ty, Type::Integer(_) | Type::IntegerLiteral(_)))
        }
        Some("TimeZone.Offset" | "TimeZone.IsDST") => {
            arguments.len() == 2
                && values
                    .get(&arguments[0])
                    .is_some_and(|ty| matches!(ty, Type::Named(name) if name == "TIMEZONE"))
                && values
                    .get(&arguments[1])
                    .is_some_and(|ty| matches!(ty, Type::Integer(_) | Type::IntegerLiteral(_)))
        }
        Some("Timestamp.AtZone") => {
            arguments.len() == 2
                && values
                    .get(&arguments[0])
                    .is_some_and(|ty| matches!(ty, Type::Integer(_) | Type::IntegerLiteral(_)))
                && values
                    .get(&arguments[1])
                    .is_some_and(|ty| matches!(ty, Type::Named(name) if name == "TIMEZONE"))
        }
        Some("Timestamp.FromLocal") => {
            arguments.len() == 3
                && values
                    .get(&arguments[0])
                    .is_some_and(|ty| matches!(ty, Type::Named(name) if name == "DATE"))
                && values
                    .get(&arguments[1])
                    .is_some_and(|ty| matches!(ty, Type::Named(name) if name == "TIME"))
                && values
                    .get(&arguments[2])
                    .is_some_and(|ty| matches!(ty, Type::Named(name) if name == "TIMEZONE"))
        }
        Some("ASC") => arguments.len() == 1 && values.get(&arguments[0]) == Some(&Type::String),
        Some("VAL") => arguments.len() == 1 && values.get(&arguments[0]) == Some(&Type::String),
        Some("CHAR") => {
            arguments.len() == 1
                && values
                    .get(&arguments[0])
                    .is_some_and(|ty| matches!(ty, Type::Integer(_) | Type::IntegerLiteral(_)))
        }
        Some(name) if module_functions.contains(name.strip_prefix("@super:").unwrap_or(name)) => {
            arguments.iter().all(|argument| {
                values
                    .get(argument)
                    .is_some_and(|ty| llvm_type(ty).is_some() || is_void_type(ty))
            })
        }
        Some(name) if let Some(targets) = interface_call_targets(module, name) => {
            arguments.iter().all(|argument| {
                values
                    .get(argument)
                    .is_some_and(|ty| llvm_type(ty).is_some() || is_void_type(ty))
            }) && targets.iter().all(|(_, target)| match target {
                bn_ir::dispatch::DispatchTarget::Body(_) => true,
                bn_ir::dispatch::DispatchTarget::Native {
                    module: mod_id,
                    member,
                } => module
                    .library_bindings
                    .get(mod_id)
                    .and_then(|table| table.member(member))
                    .is_some_and(|binding| match binding {
                        bn_ir::binding::MemberBinding::Native(native) => {
                            crate::native_call::lowering_supported(native)
                                && crate::native_call::call_arity_matches(
                                    member,
                                    native,
                                    arguments.len(),
                                )
                                && crate::native_call::struct_arguments_supported(
                                    module, native, arguments, values,
                                )
                        }
                        bn_ir::binding::MemberBinding::Body => true,
                    }),
            })
        }
        Some(name) => {
            return Err(unsupported_instruction(
                module,
                function,
                instruction,
                &unsupported_call_detail(module, name),
            ));
        }
        None => {
            matches!(values.get(callee), Some(Type::Function { parameters, .. })
                if parameters.len() == arguments.len()
                    && arguments.iter().all(|argument| values.get(argument).and_then(llvm_type).is_some()))
        }
    })
}

/// A call to `Interface.Method`: the implementations a receiver of that
/// interface can reach, one per class (`bn_ir::dispatch::resolve_dispatch_targets`).
/// `None` when `name` is not an interface method or nothing implements it.
pub(crate) fn interface_call_targets<'a>(
    module: &'a Module,
    name: &str,
) -> Option<Vec<(&'a str, bn_ir::dispatch::DispatchTarget<'a>)>> {
    let (interface, method) = name.rsplit_once('.')?;
    if !module.interfaces.contains(interface) {
        return None;
    }
    let targets = bn_ir::dispatch::resolve_dispatch_targets(module, interface, method);
    (!targets.is_empty()).then_some(targets)
}

pub(crate) fn for_condition_supported(
    arguments: &[ValueId],
    values: &HashMap<ValueId, Type>,
) -> bool {
    if arguments.len() != 3 {
        return false;
    }
    let Some(types) = arguments
        .iter()
        .map(|argument| values.get(argument))
        .collect::<Option<Vec<_>>>()
    else {
        return false;
    };
    types.iter().all(|ty| {
        matches!(ty, Type::Integer(_) | Type::IntegerLiteral(_)) && llvm_type(ty).is_some()
    })
}

pub(crate) fn for_fits_supported(arguments: &[ValueId], values: &HashMap<ValueId, Type>) -> bool {
    if arguments.len() != 2 {
        return false;
    }
    arguments.iter().all(|argument| {
        values.get(argument).is_some_and(|ty| {
            matches!(ty, Type::Integer(_) | Type::IntegerLiteral(_)) && llvm_type(ty).is_some()
        })
    })
}

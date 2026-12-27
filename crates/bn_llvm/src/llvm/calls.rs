// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

// User function signatures, parameter spills, direct calls with argument
// coercion, and virtual method dispatch by runtime class name.
#![allow(clippy::wildcard_imports, clippy::too_many_lines)]
use super::*;
use crate::{
    ir::{
        CastOp, ICmpCond, InstSink, LlvmFunction, LlvmInst, LlvmOperand,
        LlvmType::{self, I1, I32, I64, Ptr, Void},
    },
    layout::{handle_result_ty, vector_ty},
};

/// A call argument: its LLVM type and operand.
type Argument = (LlvmType, LlvmOperand);

/// The LLVM function attribute that keeps every call a call.
const DISABLE_TAIL_CALLS: &str = "\"disable-tail-calls\"=\"true\"";

pub(crate) fn emit_user_signature(
    text: &mut crate::ir::LlvmModule,
    function: &Function,
    analysis: &LoweringAnalysis<'_>,
) {
    let ret = function_return_llvm(&function.return_type).expect("validated return type");
    let storage = super::return_storage::storage_of(analysis.module, function).map(|_| {
        (
            LlvmType::Ptr,
            super::return_storage::RETURN_STORAGE_PARAM.to_owned(),
        )
    });
    let params = storage
        .into_iter()
        .chain(
            (0..function.parameters.len())
                .zip(&function.parameters)
                .map(|(index, symbol)| {
                    (
                        parameter_type(function, *symbol, analysis),
                        format!("p{index}"),
                    )
                }),
        )
        .collect();
    let mut signature =
        LlvmFunction::new_definition(llvm_function_symbol(&function.name), ret, params);
    // Every BN call takes stack, as under `bni`: no call becomes a jump, so
    // endless recursion stops with `STACK_OVERFLOW` (0.7.md, "Recursion depth").
    signature.add_attribute(DISABLE_TAIL_CALLS);
    text.blank();
    text.begin_function(signature);
}

pub(crate) fn store_parameters(
    text: &mut crate::ir::LlvmModule,
    module: &Module,
    function: &Function,
    analysis: &LoweringAnalysis<'_>,
    symbol_names: &HashMap<SymbolId, usize>,
) {
    for (index, symbol) in function.parameters.iter().enumerate() {
        let Some(&slot) = symbol_names.get(symbol) else {
            continue;
        };
        let incoming = LlvmOperand::reg(format!("p{index}"));
        // A vector argument is a copy: the callee owns its elements.
        let storage = LlvmOperand::reg(format!("vstore{slot}"));
        let value = (analysis.symbols.get(symbol))
            .and_then(|ty| vectors::emit_vector_copy(text, module, &storage, &incoming, ty));
        text.emit(LlvmInst::store(
            parameter_type(function, *symbol, analysis),
            value.unwrap_or(incoming),
            LlvmOperand::reg(format!("s{slot}")),
        ));
    }
}

/// The LLVM type of a parameter: its symbol's type, else the type of a
/// load or store of it, else `ptr` (object and `SELF` parameters may be
/// unused in the body, e.g. `Animal.Speak`).
fn parameter_type<'a>(
    function: &'a Function,
    symbol: SymbolId,
    analysis: &'a LoweringAnalysis<'a>,
) -> crate::ir::LlvmType {
    analysis
        .symbols
        .get(&symbol)
        .and_then(llvm_type)
        .or_else(|| parameter_semantic_type(function, symbol).and_then(llvm_type))
        .unwrap_or(LlvmType::Ptr)
}

fn parameter_semantic_type(function: &Function, symbol: SymbolId) -> Option<&Type> {
    function
        .blocks
        .iter()
        .flat_map(|block| &block.instructions)
        .find_map(|instruction| match instruction {
            Instruction::Load {
                symbol: loaded, ty, ..
            } if *loaded == symbol => Some(ty),
            Instruction::Store {
                symbol: stored, ty, ..
            } if *stored == symbol => Some(ty),
            _ => None,
        })
}

/// The operand passed for `argument` to a parameter of LLVM type
/// `param_llvm`, converting the argument's representation where they differ.
#[allow(clippy::too_many_arguments)]
fn call_operand(
    text: &mut crate::ir::LlvmModule,
    destination: ValueId,
    argument: ValueId,
    arg_ty: &Type,
    param_ty: &Type,
    param_llvm: &crate::ir::LlvmType,
    analysis: &LoweringAnalysis<'_>,
    state: &mut EmissionState,
) -> LlvmOperand {
    let reg = LlvmOperand::reg;
    let arg_llvm = llvm_type(arg_ty);
    let value = value_reg(argument);
    // A union result carries the payload in field 2 and a message in field 1.
    let union_payload = |text: &mut crate::ir::LlvmModule, tag: &str| {
        text.assign(
            format!("{tag}raw"),
            LlvmInst::extract(handle_result_ty(), value_reg(argument), 2),
        );
        reg(format!("{tag}raw"))
    };
    if *param_llvm == crate::layout::vector_ty()
        && arg_llvm == Some(crate::layout::status_endpoint_ty())
    {
        let tag = state.continuation_count;
        state.continuation_count += 1;
        let endpoint = LlvmType::struct_of([I1, Ptr, I32]);
        text.assign(
            format!("call_endpoint_ptr{tag}"),
            LlvmInst::extract(endpoint.clone(), value.clone(), 1),
        );
        text.assign(
            format!("call_endpoint_port{tag}"),
            LlvmInst::extract(endpoint, value, 2),
        );
        text.assign(
            format!("call_endpoint{tag}_0"),
            LlvmInst::insert(
                vector_ty(),
                LlvmOperand::undef(),
                Ptr,
                reg(format!("call_endpoint_ptr{tag}")),
                0,
            ),
        );
        text.assign(
            format!("call_endpoint{tag}"),
            LlvmInst::insert(
                vector_ty(),
                reg(format!("call_endpoint{tag}_0")),
                I32,
                reg(format!("call_endpoint_port{tag}")),
                1,
            ),
        );
        return reg(format!("call_endpoint{tag}"));
    }
    if *param_llvm == LlvmType::I1 {
        return i1_operand(text, analysis, state, argument);
    }
    if *param_llvm == LlvmType::Ptr && arg_llvm == Some(LlvmType::Ptr) {
        return value;
    }
    if *param_llvm == LlvmType::Ptr && arg_llvm == Some(crate::layout::handle_result_ty()) {
        let tag = format!("callstr{}_{}", destination.0, argument.0);
        text.assign(
            format!("{tag}msg"),
            LlvmInst::extract(handle_result_ty(), value, 1),
        );
        let raw = union_payload(text, &tag);
        let boxed_class = crate::type_names::boxed_library_handle_class(analysis.module, param_ty)
            .or_else(|| match arg_ty {
                Type::Alternative(members) => members.iter().find_map(|member| {
                    crate::type_names::boxed_library_handle_class(analysis.module, member)
                }),
                _ => crate::type_names::boxed_library_handle_class(analysis.module, arg_ty),
            });
        if let Some(class_name) = boxed_class {
            crate::arc_ops::library_ownership::emit_box_library_handle(
                text,
                &class_name,
                raw,
                format!("{tag}payload"),
            );
        } else {
            text.assign(
                format!("{tag}payload"),
                LlvmInst::cast(CastOp::IntToPtr, I64, raw, Ptr),
            );
        }
        text.assign(
            format!("{tag}hasmsg"),
            LlvmInst::icmp(
                ICmpCond::Ne,
                Ptr,
                reg(format!("{tag}msg")),
                LlvmOperand::null(),
            ),
        );
        text.assign(
            tag.clone(),
            LlvmInst::select(
                reg(format!("{tag}hasmsg")),
                Ptr,
                reg(format!("{tag}msg")),
                reg(format!("{tag}payload")),
            ),
        );
        return reg(tag);
    }
    coerce_to_type(text, analysis.module, argument, arg_ty, param_ty)
}

/// Whether the class of the first argument, the receiver, may pick the function
/// a call of `name` runs.
pub(crate) fn is_dispatched(
    module: &Module,
    name: &str,
    arguments: &[ValueId],
    analysis: &LoweringAnalysis<'_>,
) -> bool {
    !name.starts_with("@super:")
        && !matches!(
            module.kind_of(name),
            Some(FunctionKind::Constructor | FunctionKind::FieldInit | FunctionKind::Init)
        )
        && arguments.first().is_some_and(|receiver| {
            (analysis.values.get(receiver)).is_some_and(|ty| llvm_type(ty) == Some(LlvmType::Ptr))
        })
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn lower_user_call(
    text: &mut crate::ir::LlvmModule,
    module: &Module,
    block_id: BlockId,
    destination: ValueId,
    name: &str,
    arguments: &[ValueId],
    analysis: &LoweringAnalysis<'_>,
    state: &mut EmissionState,
) {
    let mut resolved = name.strip_prefix("@super:").unwrap_or(name);
    // `Interface.Method` has no body: every receiver is one of the classes
    // that implement it, so the last implementation is the fallback of the
    // dispatch and its signature (the interface's, checked by semantics)
    // types the call. When any implementor is a bodyless native member, each
    // branch dispatches either to a BN function or inline to `lower_native_call`.
    let interface_targets = crate::analysis_calls::interface_call_targets(module, resolved);
    if let Some(targets) = interface_targets.as_ref() {
        let has_native = targets
            .iter()
            .any(|(_, target)| matches!(target, bn_ir::dispatch::DispatchTarget::Native { .. }));
        if has_native {
            emit_mixed_interface_dispatch(
                text,
                module,
                block_id,
                destination,
                targets,
                arguments,
                analysis,
                state,
            );
            return;
        }
        if let Some((_, bn_ir::dispatch::DispatchTarget::Body(last))) = targets.last() {
            resolved = last;
        }
    }
    let callee = module
        .functions
        .iter()
        .find(|function| function.name == resolved)
        .unwrap_or_else(|| panic!("validated user function {resolved}"));
    let ret = function_return_llvm(&callee.return_type).expect("validated user return type");
    let args = prepare_user_args(
        text,
        module,
        destination,
        resolved,
        callee,
        arguments,
        analysis,
        state,
    );
    let method = resolved.rsplit('.').next().unwrap_or(resolved);
    if is_dispatched(module, name, arguments, analysis) {
        let static_type = name
            .strip_prefix("@super:")
            .unwrap_or(name)
            .rsplit_once('.')
            .map_or("", |(owner, _)| owner);
        let overrides: Vec<(&str, &str)> =
            bn_ir::dispatch::dispatch_targets(module, static_type, method)
                .into_iter()
                .filter(|(_, target)| *target != resolved)
                .collect();
        if !overrides.is_empty() {
            // A class receiver reads the override from its class table; an
            // INTERFACE receiver (no table slot) compares its class.
            if let Some(slot) = super::vtables::method_slot(module, static_type, method) {
                emit_table_method_call(text, state, destination, &args, &ret, arguments[0], slot);
                return;
            }
            emit_virtual_method_call(
                text,
                state,
                destination,
                resolved,
                &overrides,
                &args,
                &ret,
                arguments[0],
            );
            return;
        }
    }
    let call = LlvmInst::call(ret.clone(), &llvm_function_symbol(resolved), args);
    if let Some(class) = lifecycle_class(module, callee) {
        emit_lifecycle_call(text, state, call, arguments[0], class);
    } else if ret == Void {
        text.emit(call);
    } else {
        // A vector result of a body that does not write caller storage
        // (`return_storage`) is copied out of it at once.
        let relocated = vectors::returned_vector(&callee.return_type).is_some()
            && super::return_storage::storage_of(module, callee).is_none();
        let raw = format!("v{}{}", if relocated { "raw" } else { "" }, destination.0);
        text.assign(raw.clone(), call);
        if relocated {
            let (buffer, out) = (
                LlvmOperand::reg(format!("vret{}", destination.0)),
                format!("%v{}", destination.0),
            );
            vectors::emit_vector_relocate(
                text,
                module,
                &LlvmOperand::reg(&raw),
                &callee.return_type,
                &buffer,
                &out,
            );
        }
    }
}

/// The class whose constructor, destructor or field initialisers `callee`
/// makes the object run as, when that may not be the class it has: an object of
/// a subclass may be the one it runs on, or the constructor changes the class
/// (`RunAs`), which its end gives back. Field initialisers run as the base.
fn lifecycle_class<'a>(module: &'a Module, callee: &'a bn_ir::Function) -> Option<&'a str> {
    let class = callee.owner.as_deref()?;
    let extended = module.class_model.is_extended(class);
    match callee.kind {
        FunctionKind::FieldInit => module
            .class_model
            .bases
            .get(class)
            .map(String::as_str)
            .or(extended.then_some(class)),
        FunctionKind::Destructor => extended.then_some(class),
        FunctionKind::Constructor => (extended || changes_class(callee)).then_some(class),
        _ => None,
    }
}

fn changes_class(constructor: &bn_ir::Function) -> bool {
    constructor
        .blocks
        .iter()
        .flat_map(|block| &block.instructions)
        .any(|instruction| matches!(instruction, Instruction::RunAs { .. }))
}

/// `RunAs`: the object's header names `class` from here.
pub(super) fn emit_run_as(text: &mut crate::ir::LlvmModule, object: ValueId, class: &str) {
    let running = LlvmOperand::global(format!(".bn_cls_{}", sanitize_symbol(class)));
    text.emit(LlvmInst::store(Ptr, running, value_reg(object)));
}

/// Calls a constructor, a destructor or the field initialisers of `class` on
/// `receiver`. The object's header names `class` while the call runs, so a
/// method called on the object, by any path, is the one of that class and not
/// an override (0.7.md, "Construction and destruction"); then it names again
/// the class it did. `bni` pins the dispatch for the same calls.
fn emit_lifecycle_call(
    text: &mut crate::ir::LlvmModule,
    state: &mut EmissionState,
    call: LlvmInst,
    receiver: ValueId,
    class: &str,
) {
    let previous = format!("lifecls{}", state.continuation_count);
    state.continuation_count += 1;
    let running = LlvmOperand::global(format!(".bn_cls_{}", sanitize_symbol(class)));
    text.assign(&previous, LlvmInst::load(Ptr, value_reg(receiver)));
    text.emit(LlvmInst::store(Ptr, running, value_reg(receiver)));
    text.emit(call);
    text.emit(LlvmInst::store(
        Ptr,
        LlvmOperand::reg(previous),
        value_reg(receiver),
    ));
}

/// Calls the method in `slot` of the receiver's class table: one indexed
/// load (`vtables`).
fn emit_table_method_call(
    text: &mut crate::ir::LlvmModule,
    state: &mut EmissionState,
    destination: ValueId,
    args: &[Argument],
    ret: &LlvmType,
    receiver: ValueId,
    slot: usize,
) {
    let reg = LlvmOperand::reg;
    let n = state.continuation_count;
    state.continuation_count += 1;
    text.assign(format!("vcls{n}"), LlvmInst::load(Ptr, value_reg(receiver)));
    text.assign(
        format!("vslot{n}"),
        LlvmInst::GetElementPtr {
            inbounds: false,
            elem_ty: LlvmType::I8,
            ptr: reg(format!("vcls{n}")),
            indices: vec![(
                LlvmType::I64,
                LlvmOperand::int(super::vtables::slot_offset(slot)),
            )],
        },
    );
    text.assign(
        format!("vfn{n}"),
        LlvmInst::load(Ptr, reg(format!("vslot{n}"))),
    );
    let call = LlvmInst::call_operand(ret.clone(), reg(format!("vfn{n}")), args.to_vec());
    if *ret == Void {
        text.emit(call);
    } else {
        text.assign(format!("v{}", destination.0), call);
    }
}

/// Calls the override whose class name matches the receiver's runtime class,
/// or `fallback` when none does.
#[allow(clippy::too_many_arguments)]
fn emit_virtual_method_call(
    text: &mut crate::ir::LlvmModule,
    state: &mut EmissionState,
    destination: ValueId,
    fallback: &str,
    overrides: &[(&str, &str)],
    args: &[Argument],
    ret: &LlvmType,
    receiver: ValueId,
) {
    let reg = LlvmOperand::reg;
    let n = state.continuation_count;
    state.continuation_count += 1;
    text.assign(format!("vcls{n}"), LlvmInst::load(Ptr, value_reg(receiver)));
    let join = format!("vjoin{n}");
    let fallback_label = format!("vfallback{n}");
    let call =
        |symbol: &str| LlvmInst::call(ret.clone(), &llvm_function_symbol(symbol), args.to_vec());
    let mut incoming = Vec::new();
    for (index, (class, target)) in overrides.iter().enumerate() {
        let label = format!("vcase{n}_{index}");
        let next = if index + 1 == overrides.len() {
            fallback_label.clone()
        } else {
            format!("vnext{n}_{index}")
        };
        let class_global = LlvmOperand::global(format!(".bn_cls_{}", sanitize_symbol(class)));
        text.assign(
            format!("vhit{n}_{index}"),
            LlvmInst::icmp(ICmpCond::Eq, Ptr, reg(format!("vcls{n}")), class_global),
        );
        text.emit(LlvmInst::CondBr {
            cond: reg(format!("vhit{n}_{index}")),
            true_dest: label.clone(),
            false_dest: next.clone(),
        });
        state.control_flow.label(text, label.clone());
        if *ret == Void {
            text.emit(call(target));
        } else {
            text.assign(format!("vtmp{n}_{index}"), call(target));
            incoming.push((reg(format!("vtmp{n}_{index}")), label));
        }
        text.emit(LlvmInst::Br { dest: join.clone() });
        if index + 1 != overrides.len() {
            state.control_flow.label(text, next);
        }
    }
    state.control_flow.label(text, fallback_label.clone());
    if *ret == Void {
        text.emit(call(fallback));
        text.emit(LlvmInst::Br { dest: join.clone() });
        state.control_flow.label(text, join);
    } else {
        text.assign(format!("vfb{n}"), call(fallback));
        incoming.push((reg(format!("vfb{n}")), fallback_label));
        text.emit(LlvmInst::Br { dest: join.clone() });
        state.control_flow.label(text, join);
        text.assign(
            format!("v{}", destination.0),
            LlvmInst::Phi {
                ty: ret.clone(),
                incoming,
            },
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn prepare_user_args(
    text: &mut crate::ir::LlvmModule,
    module: &Module,
    destination: ValueId,
    resolved: &str,
    callee: &bn_ir::Function,
    arguments: &[ValueId],
    analysis: &LoweringAnalysis<'_>,
    state: &mut EmissionState,
) -> Vec<Argument> {
    let mut args = Vec::with_capacity(arguments.len() + 1);
    // Every path that calls a BN body (direct, class table, override
    // compare, interface) prepares its arguments here, so each one passes
    // the storage of a STRUCT or vector result (`return_storage`).
    if let Some(storage) = super::return_storage::storage_of(module, callee) {
        args.push(super::return_storage::caller_storage_argument(
            text,
            module,
            destination,
            &storage,
        ));
    }
    for (index, (argument, param_symbol)) in arguments.iter().zip(&callee.parameters).enumerate() {
        let arg_ty = analysis
            .values
            .get(argument)
            .expect("validated call argument type");
        // The type the signature declares (`emit_user_signature`): a parameter
        // the callee never reads takes its declared type.
        let declared = super::analysis::declared_parameter(module, resolved, index);
        let param_ty = parameter_semantic_type(callee, *param_symbol)
            .or(declared.as_ref())
            .unwrap_or(arg_ty);
        if llvm_type(param_ty) == Some(crate::layout::optional_float_ty())
            || (llvm_type(arg_ty) == Some(crate::layout::optional_float_ty())
                && matches!(param_ty, Type::Float(_) | Type::FloatLiteral))
        {
            let temp = format!("callopt{}_{}", argument.0, text.fresh_tag());
            text.assign(
                temp.clone(),
                LlvmInst::extract(
                    LlvmType::struct_of([I1, LlvmType::Double]),
                    value_reg(*argument),
                    1,
                ),
            );
            args.push((LlvmType::Double, LlvmOperand::reg(temp)));
            continue;
        }
        let param_llvm = llvm_type(param_ty).unwrap_or(LlvmType::Ptr);
        let operand = call_operand(
            text,
            destination,
            *argument,
            arg_ty,
            param_ty,
            &param_llvm,
            analysis,
            state,
        );
        args.push((param_llvm, operand));
    }
    args
}

/// Allocates a register number above every IR `ValueId` in the function so
/// multiple native dispatch cases in one virtual call never collide.
fn next_native_dispatch_reg(analysis: &LoweringAnalysis<'_>, state: &mut EmissionState) -> u32 {
    let max_id = analysis.values.keys().map(|id| id.0).max().unwrap_or(0);
    let offset = u32::try_from(state.continuation_count).unwrap_or(u32::MAX);
    state.continuation_count += 1;
    max_id.saturating_add(1).saturating_add(offset)
}

fn native_target_binding<'a>(
    module: &'a Module,
    mod_id: bn_ir::ModuleId,
    member: &str,
) -> &'a bn_ir::binding::NativeBinding {
    let Some(bn_ir::binding::MemberBinding::Native(binding)) = module
        .library_bindings
        .get(&mod_id)
        .and_then(|table| table.member(member))
    else {
        panic!("validated native dispatch target #{}.{member}", mod_id.0);
    };
    binding
}

/// Emits one branch (either a BN function body or an inline native C ABI call)
/// inside a mixed interface dispatch, returning its result operand when
/// `ret != Void`.
#[allow(clippy::too_many_arguments)]
fn emit_mixed_dispatch_branch(
    text: &mut crate::ir::LlvmModule,
    module: &Module,
    block_id: BlockId,
    destination: ValueId,
    target: &bn_ir::dispatch::DispatchTarget<'_>,
    arguments: &[ValueId],
    ret: &LlvmType,
    case_reg: String,
    analysis: &LoweringAnalysis<'_>,
    state: &mut EmissionState,
) -> Option<LlvmOperand> {
    match target {
        bn_ir::dispatch::DispatchTarget::Body(symbol) => {
            let callee = module
                .functions
                .iter()
                .find(|function| function.name == *symbol)
                .unwrap_or_else(|| panic!("validated user function {symbol}"));
            let args = prepare_user_args(
                text,
                module,
                destination,
                symbol,
                callee,
                arguments,
                analysis,
                state,
            );
            let call = LlvmInst::call(ret.clone(), &llvm_function_symbol(symbol), args);
            if *ret == Void {
                text.emit(call);
                None
            } else {
                text.assign(case_reg.clone(), call);
                Some(LlvmOperand::reg(case_reg))
            }
        }
        bn_ir::dispatch::DispatchTarget::Native {
            module: mod_id,
            member,
        } => {
            let binding = native_target_binding(module, *mod_id, member);
            let reg_id = next_native_dispatch_reg(analysis, state);
            let mut site = crate::native_args::CallSite { block_id, state };
            crate::native_call::lower_native_call_into(
                text,
                &mut site,
                destination,
                reg_id,
                binding,
                arguments,
                analysis,
            );
            (*ret != Void).then(|| LlvmOperand::reg(format!("v{reg_id}")))
        }
    }
}

/// Dispatches an `INTERFACE` call when one or more implementing classes use
/// bodyless native members (`HOST.NativeHandle`). Each receiver carries its
/// `@.bn_cls_*` pointer at `+0`, matching ordinary BN `CLASS` instances.
#[allow(clippy::too_many_arguments)]
fn emit_mixed_interface_dispatch(
    text: &mut crate::ir::LlvmModule,
    module: &Module,
    block_id: BlockId,
    destination: ValueId,
    targets: &[(&str, bn_ir::dispatch::DispatchTarget<'_>)],
    arguments: &[ValueId],
    analysis: &LoweringAnalysis<'_>,
    state: &mut EmissionState,
) {
    if let [
        (
            _,
            bn_ir::dispatch::DispatchTarget::Native {
                module: mod_id,
                member,
            },
        ),
    ] = targets
    {
        let binding = native_target_binding(module, *mod_id, member);
        let mut site = crate::native_args::CallSite { block_id, state };
        crate::native_call::lower_native_call(
            text,
            &mut site,
            destination,
            binding,
            arguments,
            analysis,
        );
        return;
    }
    let ret = analysis
        .values
        .get(&destination)
        .and_then(function_return_llvm)
        .unwrap_or(Void);
    let receiver = arguments[0];
    let reg = LlvmOperand::reg;
    let n = state.continuation_count;
    state.continuation_count += 1;
    text.assign(format!("vcls{n}"), LlvmInst::load(Ptr, value_reg(receiver)));
    let join = format!("vjoin{n}");
    let fallback_label = format!("vfallback{n}");
    let (overrides, fallback) = targets.split_at(targets.len() - 1);
    let (_, fallback_target) = &fallback[0];
    let mut incoming = Vec::new();
    for (index, (class, target)) in overrides.iter().enumerate() {
        let label = format!("vcase{n}_{index}");
        let next = if index + 1 == overrides.len() {
            fallback_label.clone()
        } else {
            format!("vnext{n}_{index}")
        };
        let class_global = LlvmOperand::global(format!(".bn_cls_{}", sanitize_symbol(class)));
        text.assign(
            format!("vhit{n}_{index}"),
            LlvmInst::icmp(ICmpCond::Eq, Ptr, reg(format!("vcls{n}")), class_global),
        );
        text.emit(LlvmInst::CondBr {
            cond: reg(format!("vhit{n}_{index}")),
            true_dest: label.clone(),
            false_dest: next.clone(),
        });
        state.control_flow.label(text, label);
        if let Some(value) = emit_mixed_dispatch_branch(
            text,
            module,
            block_id,
            destination,
            target,
            arguments,
            &ret,
            format!("vtmp{n}_{index}"),
            analysis,
            state,
        ) {
            incoming.push((value, state.control_flow.current_label().to_owned()));
        }
        text.emit(LlvmInst::Br { dest: join.clone() });
        if index + 1 != overrides.len() {
            state.control_flow.label(text, next);
        }
    }
    state.control_flow.label(text, fallback_label);
    if let Some(value) = emit_mixed_dispatch_branch(
        text,
        module,
        block_id,
        destination,
        fallback_target,
        arguments,
        &ret,
        format!("vfb{n}"),
        analysis,
        state,
    ) {
        incoming.push((value, state.control_flow.current_label().to_owned()));
    }
    text.emit(LlvmInst::Br { dest: join.clone() });
    state.control_flow.label(text, join);
    if ret != Void {
        text.assign(
            format!("v{}", destination.0),
            LlvmInst::Phi { ty: ret, incoming },
        );
    }
}

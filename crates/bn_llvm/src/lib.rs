// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Dependency-free LLVM backend and typed IR builder. Unsupported IR is rejected explicitly.

#![allow(
    clippy::match_same_arms,
    clippy::too_many_lines,
    reason = "compiler internals"
)]
#![allow(
    unreachable_pub,
    clippy::allow_attributes_without_reason,
    clippy::let_underscore_must_use,
    clippy::string_slice,
    clippy::expect_used,
    clippy::panic,
    reason = "DEC-55: native"
)]

use std::{
    collections::{BTreeSet, HashMap, HashSet},
    fmt::Write as _,
};

use bn_diag::{DiagId, Diagnostic, Label, LabelStyle};
use bn_ir::{
    BlockId, Constant, Function, FunctionKind, Instruction, Module, SymbolId, Terminator,
    ValidatedModule, ValueId, validate_module,
};
use bn_source::{Position, Span};
use bn_types::{FloatType, IntegerType, Type};

pub mod ir;

/// Runtime ABI symbol enforcing filesystem roots during compiled `Start` policy setup.
pub const POLICY_FILESYSTEM_ROOT_SYMBOL: &str = runtime_abi::POLICY_FILESYSTEM_ROOT.name;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Target {
    Native,
}

/// Execution-policy materialized into a compiled artifact.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct CompiledPolicy {
    pub sandboxed: bool,
    pub read_roots: Vec<String>,
    pub write_roots: Vec<String>,
    pub dynamic_libraries: bool,
}

impl CompiledPolicy {
    #[must_use]
    pub fn unrestricted() -> Self {
        Self::default()
    }
}

mod display_type;
use display_type::display_type;

use bn_capability::{Capability, CapabilitySet};

#[derive(Clone, Debug)]
enum ConstantValue {
    Integer(i128, IntegerType),
    Float(f64),
    Boolean(bool),
    String(String),
}

#[allow(clippy::struct_excessive_bools)]
pub(crate) struct LoweringAnalysis<'a> {
    pub(crate) module: &'a Module,
    values: HashMap<ValueId, Type>,
    symbols: HashMap<SymbolId, Type>,
    functions: HashMap<ValueId, &'a str>,
    strings: Vec<(ValueId, String)>,
    input_count: usize,
    released_symbols: HashSet<SymbolId>,
    /// Calls whose STRUCT result is written into storage of this frame
    /// (`return_storage`), destroyed at the return.
    caller_struct_results: HashSet<ValueId>,
    previous_struct_storage: HashSet<ValueId>,
    previous_field_vector_storage: HashSet<ValueId>,
    dynamic_vector_defaults: HashSet<ValueId>,
    consumable_string_concats: HashSet<ValueId>,
    uses_string_concat: bool,
    uses_bn_rt: bool,
    /// The function counts references through the ARC core (`arc_runtime`).
    uses_arc: bool,
    uses_temporal: bool,
    uses_float_print: bool,
    uses_string_ops: bool,
    uses_temporal_print: bool,
    uses_heap: bool,
    multi_defs: HashSet<ValueId>,
    intrinsics: BTreeSet<crate::ir::Intrinsic>,
}

impl<'a> LoweringAnalysis<'a> {
    pub(crate) fn native_binding(
        &self,
        callee: ValueId,
    ) -> Option<&'a bn_ir::binding::NativeBinding> {
        let name = self.functions.get(&callee)?;
        native_call::native_binding(self.module, name)
    }
}

struct BlockState {
    constants: HashMap<ValueId, ConstantValue>,
    bindings: HashMap<SymbolId, ConstantValue>,
}

#[allow(clippy::struct_excessive_bools)]
struct EmissionState {
    /// The function is a library member written in BN: its traps are
    /// reported at the program's call (`traps::enter_library_call`).
    library_body: bool,
    print_count: usize,
    input_cleanup_count: usize,
    continuation_count: usize,
    control_flow: control_flow::EmittedControlFlow,
    md_temp: usize,
    needs_numeric_overflow_trap: bool,
    needs_bn_rt_trap: bool,
    /// The span of the instruction being lowered, for trap diagnostics.
    span: bn_source::Span,
    is_start: bool,
    synchronize_prints: bool,
    return_llvm: crate::ir::LlvmType,
    /// The next value id no instruction of this function uses: a value the
    /// lowering itself introduces (a member extracted to be printed) takes one
    /// from here, so it never collides with a real value.
    next_synthetic_value: u32,
}

impl EmissionState {
    /// Blank state for emitting a self-contained helper function (such as
    /// `bn_statics_account`) or a unit test of one emitter.
    pub(crate) fn empty() -> Self {
        Self {
            library_body: false,
            print_count: 0,
            input_cleanup_count: 0,
            continuation_count: 0,
            control_flow: control_flow::EmittedControlFlow::default(),
            md_temp: 0,
            needs_numeric_overflow_trap: false,
            needs_bn_rt_trap: false,
            span: traps::unknown_span(),
            is_start: false,
            synchronize_prints: false,
            return_llvm: crate::ir::LlvmType::Void,
            next_synthetic_value: 0,
        }
    }

    #[cfg(test)]
    fn for_tests() -> Self {
        Self::empty()
    }

    /// A value id that names no instruction of the function being lowered.
    fn fresh_value(&mut self) -> ValueId {
        let id = ValueId(self.next_synthetic_value);
        self.next_synthetic_value += 1;
        id
    }
}

/// Lower the supported typed BN IR subset to LLVM IR.
///
/// Rejection here means that the target/backend support subset is incomplete;
/// it does not mean the language IR failed `ir::validate`. The
/// `validate_for(target)` matrix check distinguishes support from language errors.
///
/// # Errors
///
/// Returns a diagnostic when the module contains unsupported IR or has no
/// executable entry point.
pub fn lower_module(module: &Module) -> Result<String, String> {
    lower_module_for_target(module)
}

/// Whether the native emitter supports the descriptor's calling convention.
#[must_use]
pub fn native_binding_is_supported(binding: &bn_ir::binding::NativeBinding) -> bool {
    native_call::lowering_supported(binding)
}

/// Lowers a module for the native LLVM target.
///
/// # Errors
///
/// Returns a diagnostic when the module has no supported entry point or
/// contains an instruction outside the target lowering contract.
pub(crate) fn lower_module_for_target(module: &Module) -> Result<String, String> {
    let validated = validate_module(module.clone())
        .map_err(|error| format!("{}: {}", error.code, error.message))?;
    lower_validated_module_for_target(&validated)
}

/// Lowers IR after the language validator has produced its proof object.
///
/// # Errors
///
/// Returns a diagnostic when the validated module is outside the target
/// support subset or has no executable entry point.
///
/// # Panics
///
/// Panics if the validated module has no `Start` entry point, which is guaranteed
/// to exist by `validate_for`.
pub fn lower_validated_module_for_target(validated: &ValidatedModule) -> Result<String, String> {
    lower_validated_module_for_target_with_policy(validated, &CompiledPolicy::default())
}

/// Lowers a validated module while materializing its execution policy.
///
/// # Errors
///
/// Returns a diagnostic when the validated module is outside target support.
///
/// # Panics
///
/// Panics if the validated module has no `Start` entry point.
pub(crate) fn lower_validated_module_for_target_with_policy(
    validated: &ValidatedModule,
    policy: &CompiledPolicy,
) -> Result<String, String> {
    lower_validated_module_with_diagnostics(
        validated,
        policy,
        &|diagnostic| {
            let rendered = diagnostic.render(&bn_source::SourceFile::new("", ""));
            rendered.lines().next().unwrap_or_default().to_owned()
        },
        None,
    )
}

/// Lowers a validated module whose runtime traps print the diagnostic
/// `render` gives: `bnc` passes the renderer `bni` uses,
/// with the program's source, so a native trap prints the same text.
///
/// # Errors
///
/// Returns a diagnostic when the validated module is outside target support.
///
/// # Panics
///
/// Panics if the validated module has no `Start` entry point.
pub fn lower_validated_module_with_diagnostics(
    validated: &ValidatedModule,
    policy: &CompiledPolicy,
    render: &dyn Fn(&bn_diag::Diagnostic) -> String,
    debug: Option<&DebugInfo>,
) -> Result<String, String> {
    lower_validated_module_with_archives(validated, policy, render, debug).map(|(llvm, _)| llvm)
}

pub use bn_ir::binding::{LinkKind, LinkRequirement, Platform};

/// Native link metadata collected from the `.binding` descriptors of
/// libraries actually referenced by the lowered LLVM module.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct NativeLinkMetadata {
    pub archives: BTreeSet<String>,
    pub links: Vec<bn_ir::binding::LinkRequirement>,
}

/// Lowers validated IR and returns the descriptor archives actually referenced
/// by emitted instructions, before the LLVM module is rendered.
///
/// # Errors
///
/// Returns a diagnostic when the validated module is outside target support.
///
/// # Panics
///
/// Panics if the validated module has no `Start` entry point.
pub fn lower_validated_module_with_archives(
    validated: &ValidatedModule,
    policy: &CompiledPolicy,
    render: &dyn Fn(&bn_diag::Diagnostic) -> String,
    debug: Option<&DebugInfo>,
) -> Result<(String, BTreeSet<String>), String> {
    lower_validated_module_with_link_metadata(validated, policy, render, debug)
        .map(|(llvm, metadata)| (llvm, metadata.archives))
}

/// Lowers validated IR and returns the archive names and OS link requirements
/// from the `.binding` descriptors actually referenced by emitted instructions.
///
/// # Errors
///
/// Returns a diagnostic when the validated module is outside target support.
///
/// # Panics
///
/// Panics if the validated module has no `Start` entry point.
pub fn lower_validated_module_with_link_metadata(
    validated: &ValidatedModule,
    policy: &CompiledPolicy,
    render: &dyn Fn(&bn_diag::Diagnostic) -> String,
    debug: Option<&DebugInfo>,
) -> Result<(String, NativeLinkMetadata), String> {
    validate_for(validated, Target::Native)
        .map_err(|error| format!("{}: {}", error.code, error.message))?;
    let module = validated.as_module();
    let start = module.entry().expect("validated entry point");
    let functions = analyze_reachable(module, start)?;
    let mut text = crate::ir::LlvmModule::new();
    emit_module_header(&mut text);
    let roots = policy.read_roots.iter().chain(&policy.write_roots);
    for (index, root) in roots.enumerate() {
        let name = format!(".bn_policy_root{index}");
        text.global(crate::ir::LlvmGlobal::text(name, root, false));
    }
    emit_preamble(&mut text, module, &functions, true, false, true);
    for (function, analysis) in &functions {
        emit_function(
            &mut text,
            module,
            function,
            analysis,
            true,
            policy,
            debug.is_some(),
        )?;
    }
    declare_error_abi(&mut text);
    define_type_name_globals(&mut text);
    define_trap_globals(&mut text, render);
    let referenced = text.referenced_globals();
    if policy.dynamic_libraries {
        dynamic_providers::emit_dynamic_providers(&mut text, module, &referenced);
    }
    let mut metadata = NativeLinkMetadata::default();
    // In module order: the link list reaches the linker in this order.
    let mut tables = module.library_bindings.iter().collect::<Vec<_>>();
    tables.sort_by_key(|(module, _)| module.0);
    for (_, table) in tables {
        let used = table.members.values().any(|member| match member {
            bn_ir::binding::MemberBinding::Native(native) => referenced.contains(&native.symbol),
            bn_ir::binding::MemberBinding::Body => false,
        });
        if used && !policy.dynamic_libraries {
            if !table.archive.is_empty() {
                metadata.archives.insert(table.archive.clone());
            }
            metadata.links.extend(table.link.iter().cloned());
        }
    }
    let llvm = match debug {
        Some(info) => attach_debug_info(&text, info),
        None => text.render(),
    };
    Ok((llvm, metadata))
}

/// Checks LLVM target support after language validation and before emission.
///
/// A successful result does not revalidate the language IR. A failure here is
/// target support, so callers can distinguish it from an ill-formed module.
///
/// # Errors
///
/// Returns a `TARGET_UNSUPPORTED_*` diagnostic when the selected target cannot
/// lower the already validated module.
pub fn validate_for(validated: &ValidatedModule, target: Target) -> Result<(), Diagnostic> {
    let module = validated.as_module();
    let Some(start) = module.entry() else {
        return Err(support_fact(
            DiagId::TARGET_UNSUPPORTED_ENTRYPOINT,
            target,
            "LLVM target requires an executable Start function",
            default_span(),
        ));
    };
    if !start.parameters.is_empty() {
        return Err(support_fact(
            DiagId::TARGET_UNSUPPORTED_ENTRYPOINT,
            target,
            &format!(
                "LLVM entry point requires FUNCTION Start(), found {} parameter(s)",
                start.parameters.len()
            ),
            start.span,
        ));
    }
    if !matches!(&start.return_type, Type::Named(name) if name == "VOID")
        && !matches!(&start.return_type, Type::Integer(_))
        && !matches!(&start.return_type, Type::Alternative(alternatives) if void_or_error(alternatives))
    {
        return Err(support_fact(
            DiagId::TARGET_UNSUPPORTED_ENTRYPOINT,
            target,
            &format!(
                "Start return type '{}' is unsupported; LLVM entry point supports VOID, VOID OR Error, or INTEGER",
                render_start_type(&start.return_type)
            ),
            start.span,
        ));
    }
    analyze_reachable(module, start).map_err(|error| {
        let span = error.span().unwrap_or(start.span);
        support_fact(error.id(), target, error.detail(), span)
    })?;
    Ok(())
}

fn support_fact(id: DiagId, target: Target, detail: &str, span: Span) -> Diagnostic {
    Diagnostic::structured(
        id,
        vec![
            ("target".into(), target_name(target).into()),
            ("detail".into(), detail.to_string().into()),
        ],
        vec![Label {
            span,
            style: LabelStyle::Primary,
            text: None,
        }],
    )
    .expect("target support diagnostic schema is registered")
}

fn target_name(target: Target) -> &'static str {
    match target {
        Target::Native => "native",
    }
}

/// The capabilities the program requires (host-traits.md): those it imports
/// and those it uses unqualified (`HOST.Console.Beep()`, `HOST.Clock.Now()`).
pub(crate) fn policy_ceiling(module: &Module) -> CapabilitySet {
    let mut ceiling = CapabilitySet::EMPTY;
    for instruction in module
        .functions
        .iter()
        .flat_map(|function| &function.blocks)
        .flat_map(|block| &block.instructions)
    {
        match instruction {
            Instruction::Constant {
                value: bn_ir::Constant::HostConsole,
                ..
            } => ceiling = ceiling.with(Capability::Console),
            Instruction::Constant {
                value: bn_ir::Constant::Type(name),
                ..
            } if name == Capability::Clock.name() => ceiling = ceiling.with(Capability::Clock),
            Instruction::Constant {
                value: bn_ir::Constant::Function(name),
                ..
            } if name == bn_types::HOST_CONFIG_SET => {
                ceiling = ceiling.with(Capability::FileSystem);
            }
            _ => {}
        }
    }
    // The capabilities the program uses directly, through optional `IMPORT`
    // aliases, or through imported native libraries whose `.binding` declares
    // `uses <Capability>`. Runtime `bnconfig.toml` still narrows or denies
    // these capabilities at startup.
    let uses = &module.host_uses;
    for (used, capability) in [
        (uses.clock, Capability::Clock),
        (uses.random, Capability::Random),
        (uses.exec, Capability::Exec),
        (uses.env, Capability::Env),
        (uses.console.or(module.console_import), Capability::Console),
        (uses.keyboard, Capability::Keyboard),
        (
            uses.filesystem.or(module.filesystem_import),
            Capability::FileSystem,
        ),
        (uses.net, Capability::Net),
    ] {
        if used.is_some() {
            ceiling = ceiling.with(capability);
        }
    }
    let mut tables = module.library_bindings.iter().collect::<Vec<_>>();
    tables.sort_by_key(|(id, _)| id.0);
    for (_, table) in tables {
        for capability in &table.uses {
            match capability.as_str() {
                "Clock" => ceiling = ceiling.with(Capability::Clock),
                "Console" => ceiling = ceiling.with(Capability::Console),
                "Keyboard" => ceiling = ceiling.with(Capability::Keyboard),
                "FileSystem" => ceiling = ceiling.with(Capability::FileSystem),
                "Net" => ceiling = ceiling.with(Capability::Net),
                "Random" => ceiling = ceiling.with(Capability::Random),
                "Exec" => ceiling = ceiling.with(Capability::Exec),
                "Env" => ceiling = ceiling.with(Capability::Env),
                _ => {}
            }
        }
    }
    if !module.library_modules.is_empty() {
        ceiling = ceiling.with(Capability::LibraryDispatch);
    }
    ceiling
}

fn default_span() -> Span {
    Span {
        start: Position {
            source_id: Position::UNKNOWN_SOURCE,
            revision: Position::UNKNOWN_REVISION,
            offset: 0,
            line: 1,
            column: 1,
        },
        end: Position {
            source_id: Position::UNKNOWN_SOURCE,
            revision: Position::UNKNOWN_REVISION,
            offset: 0,
            line: 1,
            column: 1,
        },
    }
}

fn render_start_type(ty: &Type) -> &'static str {
    match ty {
        Type::Named(name) if name == "VOID" => "VOID",
        Type::Integer(_) => "INTEGER",
        Type::Named(_) => "named type",
        Type::Boolean => "BOOLEAN",
        Type::String => "STRING",
        Type::Float(_) | Type::FloatLiteral => "FLOAT",
        _ => "unsupported type",
    }
}

#[allow(clippy::too_many_lines)]
#[path = "llvm/analysis.rs"]
mod analysis;
use analysis::analyze_function;
#[path = "llvm/alternatives.rs"]
mod alternatives;
use alternatives::{emit_narrowed_load, emit_sentinel_is, loaded_type, narrows};
#[path = "llvm/general_alternative.rs"]
mod general_alternative;
use general_alternative::{comparable_alternative, general_alternative};
#[path = "llvm/analysis_calls.rs"]
mod analysis_calls;
#[path = "llvm/general_alternative_equality.rs"]
mod general_alternative_equality;
use analysis_calls::call_instruction_supported;
#[path = "llvm/analysis_helpers.rs"]
mod analysis_helpers;
use analysis_helpers::{instruction_destination, llvm_vector_dimension_supported};
#[path = "llvm/analysis_validate.rs"]
mod analysis_validate;
use analysis_validate::validate_instruction;

#[path = "llvm/type_names.rs"]
mod type_names;
use type_names::{
    HOST_PREFIX, Sentinel, alternative_is, boolean_or_error, dispatch_handle_name, error_or_na,
    float_or_error, float_union_payload, imported_or_error, integer_eof_or_error, integer_or_error,
    integer_union_payload, is_error_type, is_integer_handle_type, is_net_address_type,
    is_net_addresses_type, is_net_endpoint_type, is_unsigned, is_void_type, net_or_error,
    scalar_na_or_error, string_eof_or_error, string_na_or_error, string_or_error, void_or_error,
};
#[path = "llvm/control_flow.rs"]
mod control_flow;
#[path = "llvm/counted_loop.rs"]
mod counted_loop;

#[path = "llvm/arc.rs"]
mod arc;
#[path = "llvm/arc_ops.rs"]
mod arc_ops;
#[path = "llvm/arc_runtime.rs"]
mod arc_runtime;
#[path = "llvm/layout.rs"]
mod layout;
#[path = "llvm/vtables.rs"]
mod vtables;
use layout::llvm_type;
use layout::{function_return_llvm, is_native_pointer, is_native_vector, is_region_alternative};

#[allow(clippy::too_many_arguments)]
#[allow(clippy::too_many_lines)]
#[path = "llvm/emission1.rs"]
mod emission1;
use emission1::lower_scalar_instruction;
#[path = "llvm/emission2.rs"]
mod emission2;
use emission2::{
    checked_intrinsic, cleanup_owned_memory, emit_checked_integer_op, float_compare_cond,
    integer_compare_cond, lower_terminator,
};
#[path = "llvm/loop_emission.rs"]
mod loop_emission;
use loop_emission::{lower_for_condition, lower_for_fits};
#[path = "llvm/indirect_call.rs"]
mod indirect_call;
#[path = "llvm/return_storage.rs"]
mod return_storage;
use indirect_call::lower_indirect_call;
#[path = "llvm/call_emission.rs"]
mod call_emission;
#[path = "llvm/native_args.rs"]
mod native_args;
#[path = "llvm/native_call.rs"]
mod native_call;
#[path = "llvm/native_stop.rs"]
mod native_stop;
use call_emission::lower_call_instruction;
#[path = "llvm/dispatch_emission.rs"]
mod dispatch_emission;
use dispatch_emission::lower_dispatch_emission;
#[path = "llvm/value_emission.rs"]
mod value_emission;
use value_emission::lower_value_emission;
#[path = "llvm/ownership_emission.rs"]
mod ownership_emission;
use ownership_emission::lower_ownership_emission;
#[path = "llvm/access_emission.rs"]
mod access_emission;
use access_emission::lower_access_emission;
#[path = "llvm/print_emission.rs"]
mod print_emission;
use print_emission::{define_type_name_globals, lower_print_emission};
#[path = "llvm/casts.rs"]
mod casts;
use casts::{cast_supported, i128_bounds, is_text_cast, lower_cast};
#[path = "llvm/euclidean.rs"]
mod euclidean;
use euclidean::emit_euclidean_integer_op;
#[path = "llvm/power_shift.rs"]
mod power_shift;
use power_shift::{
    emit_float_power, emit_integer_not, emit_integer_power, emit_shift, emit_string_concat,
    pow_intrinsic,
};
#[path = "llvm/binary.rs"]
mod binary;
use binary::emit_runtime_binary;
#[path = "llvm/runtime.rs"]
mod runtime;
use runtime::{bn_rt_call_supported, is_bn_rt_host_call, lower_bn_rt_call};
#[path = "llvm/checked_status.rs"]
mod checked_status;
use checked_status::{emit_checked_i32, emit_checked_i32_eq_zero};
#[path = "llvm/names.rs"]
mod names;
#[path = "llvm/weak_ref.rs"]
mod weak_ref;
use names::{
    fresh, live_flag, live_flag_name, llvm_function_symbol, sanitize_symbol, string_global,
    take_continuation, value_reg,
};
#[path = "llvm/runtime_abi.rs"]
mod runtime_abi;
#[path = "llvm/runtime_net.rs"]
mod runtime_net;
use runtime_net::lower_net_call;
#[path = "llvm/runtime_process.rs"]
mod runtime_process;
use runtime_process::lower_process_call;
#[path = "llvm/fs_emission.rs"]
mod fs_emission;
use fs_emission::{DirectoryCall, FS_CALLS, fs_call_supported, lower_fs_call};
#[path = "llvm/debug_info.rs"]
mod debug_info;
#[path = "llvm/dynamic_providers.rs"]
mod dynamic_providers;
pub use debug_info::DebugInfo;
use debug_info::{attach_debug_info, mark_function, mark_location};
#[path = "llvm/traps.rs"]
mod traps;
use traps::{
    Fact, define_trap_globals, emit_failure_trap, emit_overflow_trap, emit_trap, trap_symbol,
};
#[path = "llvm/index_bounds.rs"]
mod index_bounds;
use index_bounds::{LoweredIndex, emit_index_check, emit_null_region_check, lower_index};
#[path = "llvm/host_results.rs"]
mod host_results;
use host_results::{
    declare_error_abi, emit_buffer_bound, emit_endpoint_result, emit_handle_result,
    emit_status_result, emit_void_call_result,
};
#[path = "llvm/vectors.rs"]
mod vectors;
use vectors::{
    emit_allocate, emit_free_vector_buffer, emit_is, emit_member, emit_optional_float_default,
    emit_set_member, emit_store_object_class, emit_vector, emit_vector_index, emit_vector_length,
    extract_optional_float,
};
#[path = "llvm/indexed_store.rs"]
mod indexed_store;
use indexed_store::{emit_field_set_index, emit_pointer_set_index, emit_vector_set_indices};
#[path = "llvm/calls.rs"]
mod calls;
use calls::{emit_user_signature, lower_user_call, store_parameters};
#[path = "llvm/functions.rs"]
mod functions;
use functions::{analyze_reachable, dispatch_trampoline_symbol, emit_function};
#[path = "llvm/preamble.rs"]
mod preamble;
#[path = "llvm/statics.rs"]
mod statics;
use preamble::{emit_module_header, emit_preamble};
#[path = "llvm/emission3.rs"]
mod emission3;
use emission3::{
    define_boolean, define_boolean_from, emit_constant_assignment, emit_constant_value,
    emit_constant_value_analyzed, i1_operand,
};

#[path = "llvm/load_emission.rs"]
mod load_emission;
use load_emission::lower_load;
#[path = "llvm/constant_fold.rs"]
mod constant_fold;
use constant_fold::{fold_binary, fold_cast, fold_unary, typed_constant};
#[path = "llvm/lowering_error.rs"]
mod lowering_error;
use lowering_error::LoweringError;
#[path = "llvm/helpers.rs"]
mod helpers;
#[path = "llvm/platform_stdio.rs"]
mod platform_stdio;
use arc::{REGION_HEADER_BYTES, is_class_type, is_region_type};
use helpers::{
    class_init_flag, coerce_return_operand, coerce_to_type, emit_input_runtime, extend_to_i64,
    float_additive_identity, float_constant, instruction_name, integer_constant, integer_kind,
    parse_float_constant, parse_integer, static_global_name, unsupported_call_detail,
    unsupported_instruction, unsupported_instruction_detail,
};
use layout::{
    OBJECT_HEADER_BYTES, class_instance_bytes, class_layout_fields, extend_to_i32,
    field_byte_offset, field_type, is_struct_type, llvm_storage_layout, struct_copy_supported,
    struct_owner,
};

#[cfg(test)]
#[path = "llvm/emitted_ir_tests.rs"]
mod emitted_ir_tests;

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
use ir::LlvmType;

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
}

impl CompiledPolicy {
    #[must_use]
    pub fn unrestricted() -> Self {
        Self::default()
    }
}

fn display_type(ty: &Type) -> String {
    match ty {
        Type::Named(name) | Type::TypeName(name) => name.clone(),
        Type::ImportedNamed { module, name } | Type::ImportedTypeName { module, name } => {
            format!("MODULE#{}.{}", module.0, name)
        }
        Type::Boolean => "BOOLEAN".into(),
        Type::Integer(kind) => bn_types::integer_type_name(*kind).into(),
        Type::IntegerLiteral(_) => "INT32".into(),
        Type::Float(FloatType::Float32) => "FLOAT32".into(),
        Type::Float(FloatType::Float64) | Type::FloatLiteral => "FLOAT64".into(),
        Type::String => "STRING".into(),
        Type::Null => "NULL".into(),
        Type::NotAvailable => "NA".into(),
        Type::EndOfFile => "EOF".into(),
        Type::HostArgs => bn_catalog::text("llvm", "msg.host_args").into(),
        Type::HostEnv => bn_catalog::text("llvm", "msg.host_env").into(),
        Type::Unknown => "UNKNOWN".into(),
        Type::HostClock => "HOST.Clock".into(),
        Type::HostRandom => "HOST.Random".into(),
        Type::HostConsole => "HOST.Console".into(),
        Type::HostFileSystem => "HOST.FileSystem".into(),
        Type::HostNet => "HOST.Net".into(),
        Type::Module(id) => format!("MODULE {}", id.0),
        Type::Alternative(alternatives) => alternatives
            .iter()
            .map(display_type)
            .collect::<Vec<_>>()
            .join(" OR "),
        Type::Function {
            parameters,
            return_type,
        } => format!(
            "FUNCTION({}) AS {}",
            parameters
                .iter()
                .map(display_type)
                .collect::<Vec<_>>()
                .join(", "),
            display_type(return_type)
        ),
        Type::Vector {
            element,
            dimensions,
        } => format!(
            "{}{}",
            display_type(element),
            dimensions
                .iter()
                .fold(String::new(), |mut name, dimension| {
                    use std::fmt::Write as _;
                    if *dimension == u64::MAX {
                        name.push_str("[]");
                    } else {
                        let _ = write!(name, "[{dimension}]");
                    }
                    name
                })
        ),
        Type::Pointer { element, length } => match length {
            bn_types::PointerLength::One => format!("POINTER TO {}", display_type(element)),
            bn_types::PointerLength::Fixed(length) => {
                format!("POINTER TO {}[{length}]", display_type(element))
            }
            bn_types::PointerLength::Dynamic => format!("POINTER TO {}[]", display_type(element)),
        },
        other => format!("{other:?}").to_uppercase(),
    }
}

pub(crate) fn is_bndata_dataframe_type(module: &Module, ty: &Type) -> bool {
    matches!(
        ty,
        Type::ImportedNamed {
            module: module_id,
            name
        } if name == "DataFrame"
            && module
                .bndata_providers
                .contains(&bn_ir::ModuleId::from(*module_id))
    )
}

const POLICY_CLOCK: u64 = 1;
const POLICY_EXEC: u64 = 1 << 6;
const POLICY_ENV: u64 = 1 << 7;
const POLICY_CONSOLE: u64 = 1 << 1;
const POLICY_FILESYSTEM: u64 = 1 << 2;
const POLICY_NET: u64 = 1 << 3;
const POLICY_DISPATCH: u64 = 1 << 4;
const POLICY_RANDOM: u64 = 1 << 5;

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
    owned_struct_results: HashSet<ValueId>,
    uses_string_concat: bool,
    uses_bn_rt: bool,
    /// The function counts references through the ARC core (`arc_runtime`).
    uses_arc: bool,
    uses_bn_rt_math: bool,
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
    emit_preamble(
        &mut text,
        module,
        &functions,
        true,
        !module.bndata_providers.is_empty(),
        true,
    );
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
    let archives = module
        .library_bindings
        .values()
        .filter(|table| {
            table.members.values().any(|member| match member {
                bn_ir::binding::MemberBinding::Native(native) => {
                    referenced.contains(&native.symbol)
                }
                bn_ir::binding::MemberBinding::Body => false,
            }) || table.handles.values().any(|handle| {
                referenced.contains(&handle.retain) || referenced.contains(&handle.release)
            })
        })
        .map(|table| table.archive.clone())
        .collect();
    let llvm = match debug {
        Some(info) => attach_debug_info(&text, info),
        None => text.render(),
    };
    Ok((llvm, archives))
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
        let (code, message) = support_diagnostic(error.message());
        let id = DiagId::from_code(code).unwrap_or(DiagId::TARGET_UNSUPPORTED_LLVM);
        let span = error.span().unwrap_or(start.span);
        support_fact(id, target, message, span)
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

fn support_diagnostic(message: &str) -> (&'static str, &str) {
    for code in [
        "TARGET_UNSUPPORTED_HOST",
        "TARGET_UNSUPPORTED_TYPE",
        "TARGET_UNSUPPORTED_OP",
        "TARGET_UNSUPPORTED_LLVM",
    ] {
        if let Some(rest) = message
            .strip_prefix(code)
            .and_then(|rest| rest.strip_prefix(": "))
        {
            return (code, rest);
        }
    }
    ("TARGET_UNSUPPORTED_LLVM", message)
}

/// The capabilities the program requires (host-traits.md): those it imports
/// and those it uses unqualified (`HOST.Console.Beep()`, `HOST.Clock.Now()`).
pub(crate) fn policy_ceiling(module: &Module) -> u64 {
    let mut ceiling = 0;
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
            } => ceiling |= POLICY_CONSOLE,
            Instruction::Constant {
                value: bn_ir::Constant::Type(name),
                ..
            } if name == "HOST.Clock" => ceiling |= POLICY_CLOCK,
            _ => {}
        }
    }
    if module.clock_import.is_some() {
        ceiling |= POLICY_CLOCK;
    }
    if module.random_import.is_some() {
        ceiling |= POLICY_RANDOM;
    }
    if module.exec_import.is_some() {
        ceiling |= POLICY_EXEC;
    }
    if module.env_import.is_some() {
        ceiling |= POLICY_ENV;
    }
    if module.console_import.is_some() {
        ceiling |= POLICY_CONSOLE;
    }
    if module.filesystem_import.is_some() {
        ceiling |= POLICY_FILESYSTEM;
    }
    if module.network_import.is_some() {
        ceiling |= POLICY_NET;
    }
    if !module.bndispatch_providers.is_empty() {
        ceiling |= POLICY_DISPATCH;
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
use alternatives::{
    Sentinel, alternative_is, emit_narrowed_load, emit_sentinel_is, imported_or_error, loaded_type,
    narrows, opaque_or_error, string_eof_or_error,
};
#[path = "llvm/general_alternative.rs"]
mod general_alternative;
use general_alternative::{comparable_alternative, general_alternative, general_members};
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
use analysis_validate::{for_condition_supported, for_fits_supported, validate_instruction};

fn is_error_type(ty: &Type) -> bool {
    matches!(ty, Type::Named(name) if name == "Error")
        || matches!(ty, Type::ImportedNamed { name, .. } if name == "Error")
}

fn is_net_address_type(ty: &Type) -> bool {
    matches!(ty, Type::Named(name) if name == "HOST.Net.Address" || name == "Address")
        || matches!(ty, Type::ImportedNamed { name, .. } if name == "Address")
}

fn is_net_ping_reply_type(ty: &Type) -> bool {
    matches!(ty, Type::Named(name) if name == "HOST.Net.PingReply" || name == "PingReply")
        || matches!(ty, Type::ImportedNamed { name, .. } if name == "PingReply")
}

fn is_net_addresses_type(ty: &Type) -> bool {
    matches!(ty, Type::Named(name) if name == "HOST.Net.Addresses" || name == "Addresses")
        || matches!(ty, Type::ImportedNamed { name, .. } if name == "Addresses")
}

fn is_net_endpoint_type(ty: &Type) -> bool {
    matches!(ty, Type::Named(name) if name == "HOST.Net.Endpoint" || name == "Endpoint")
        || matches!(ty, Type::ImportedNamed { name, .. } if name == "Endpoint")
}

fn is_net_handle_type(ty: &Type) -> bool {
    matches!(ty, Type::Named(name) if matches!(name.as_str(), "HOST.Net.TCPStream" | "HOST.Net.TCPListener" | "HOST.Net.UDPSocket" | "HOST.Net.UDPPacket"))
        || matches!(ty, Type::ImportedNamed { name, .. } if matches!(name.as_str(), "TCPStream" | "TCPListener" | "UDPSocket" | "UDPPacket"))
}

fn net_or_error(alternatives: &[Type]) -> bool {
    alternatives.len() == 2
        && alternatives.iter().any(is_error_type)
        && alternatives.iter().any(|ty| {
            is_net_address_type(ty)
                || is_net_cidr_type(ty)
                || is_net_ping_reply_type(ty)
                || is_net_addresses_type(ty)
                || is_net_endpoint_type(ty)
                || is_net_handle_type(ty)
                || matches!(ty, Type::String)
        })
}

fn void_or_error(alternatives: &[Type]) -> bool {
    alternatives.len() == 2
        && alternatives
            .iter()
            .any(|ty| matches!(ty, Type::Named(name) if name == "VOID"))
        && alternatives.iter().any(is_error_type)
}

fn integer_or_error(alternatives: &[Type]) -> bool {
    alternatives.len() == 2
        && alternatives.iter().any(|ty| matches!(ty, Type::Integer(_)))
        && alternatives.iter().any(is_error_type)
}

fn boolean_or_error(alternatives: &[Type]) -> bool {
    alternatives.len() == 2
        && alternatives.iter().any(|ty| matches!(ty, Type::Boolean))
        && alternatives.iter().any(is_error_type)
}

fn integer_union_payload(ty: &Type) -> Option<&Type> {
    let Type::Alternative(alternatives) = ty else {
        return None;
    };
    if !(integer_or_error(alternatives) || integer_eof_or_error(alternatives)) {
        return None;
    }
    alternatives
        .iter()
        .find(|alternative| matches!(alternative, Type::Integer(_)))
}

fn float_union_payload(ty: &Type) -> Option<&Type> {
    let Type::Alternative(alternatives) = ty else {
        return None;
    };
    if !float_or_error(alternatives) {
        return None;
    }
    alternatives
        .iter()
        .find(|alternative| matches!(alternative, Type::Float(_)))
}

fn string_or_error(alternatives: &[Type]) -> bool {
    alternatives.len() == 2
        && alternatives.iter().any(|ty| matches!(ty, Type::String))
        && alternatives.iter().any(is_error_type)
}

fn string_na_or_error(alternatives: &[Type]) -> bool {
    alternatives.len() == 3
        && alternatives.iter().any(|ty| matches!(ty, Type::String))
        && alternatives
            .iter()
            .any(|ty| matches!(ty, Type::NotAvailable))
        && alternatives.iter().any(is_error_type)
}

fn scalar_na_or_error(alternatives: &[Type]) -> bool {
    alternatives.len() == 3
        && alternatives
            .iter()
            .any(|ty| matches!(ty, Type::Integer(_) | Type::Float(_) | Type::Boolean))
        && alternatives
            .iter()
            .any(|ty| matches!(ty, Type::NotAvailable))
        && alternatives.iter().any(is_error_type)
}

pub(crate) fn error_or_na(alternatives: &[Type]) -> bool {
    alternatives.len() == 2
        && alternatives.iter().any(is_error_type)
        && alternatives
            .iter()
            .any(|ty| matches!(ty, Type::NotAvailable))
}

fn float_or_error(alternatives: &[Type]) -> bool {
    alternatives.len() == 2
        && alternatives.iter().any(|ty| matches!(ty, Type::Float(_)))
        && alternatives.iter().any(is_error_type)
}

fn integer_eof_or_error(alternatives: &[Type]) -> bool {
    alternatives.len() == 3
        && alternatives.iter().any(|ty| matches!(ty, Type::Integer(_)))
        && alternatives.iter().any(|ty| matches!(ty, Type::EndOfFile))
        && alternatives.iter().any(is_error_type)
}

pub(crate) fn dispatch_handle_name(name: &str) -> bool {
    matches!(
        name,
        "Queue" | "Ticket" | "Group" | "Barrier" | "Semaphore" | "Mutex"
    )
}

fn is_native_vector(ty: &Type) -> bool {
    matches!(
        ty,
        Type::Vector { element, dimensions }
            if !dimensions.is_empty()
                && (dimensions.iter().all(|dimension| *dimension != u64::MAX) || dimensions.len() == 1)
                && llvm_type(element).is_some()
    )
}

fn is_int_vector(ty: &Type) -> bool {
    matches!(
        ty,
        Type::Vector { element, dimensions }
            if dimensions.len() == 1
                && matches!(element.as_ref(), Type::Integer(IntegerType::Int32) | Type::IntegerLiteral(_))
    )
}

fn is_native_pointer(ty: &Type) -> bool {
    matches!(
        ty,
        Type::Pointer { element, .. }
            if llvm_type(element).is_some()
                || matches!(element.as_ref(), Type::Vector { dimensions, .. } if dimensions.len() == 1)
    ) || matches!(ty, Type::Named(name) if name == "POINTER")
}

/// `POINTER TO T OR NULL`: the region fat pointer, null when the alternative
/// holds `NULL`. Indexing it is a region index; a definite `Type::Null`
/// value is not this type.
fn is_region_alternative(ty: &Type) -> bool {
    matches!(
        ty,
        Type::Alternative(members)
            if layout::AlternativeLayout::of(members) == Some(layout::AlternativeLayout::Region)
    )
}

fn printable_type(ty: &Type) -> bool {
    (matches!(
        ty,
        Type::Boolean
            | Type::String
            | Type::Integer(_)
            | Type::IntegerLiteral(_)
            | Type::Float(_)
            | Type::FloatLiteral
            | Type::Named(_)
            | Type::ImportedNamed { .. }
            | Type::NotAvailable
            | Type::EndOfFile
            | Type::Null
            | Type::Alternative(_)
    ) && llvm_type(ty).is_some())
        || matches!(
            ty,
            Type::Vector { element, dimensions }
                if dimensions.len() == 1
                    && matches!(element.as_ref(), Type::Integer(IntegerType::Int32))
        )
}

fn unary_supported(operator: &str, operand: Option<&Type>, ty: &Type) -> bool {
    let Some(operand) = operand else {
        return false;
    };
    matches!(
        (operator, llvm_type(operand), llvm_type(ty)),
        (
            "Plus" | "Minus" | "NOT",
            Some(LlvmType::I8 | LlvmType::I16 | LlvmType::I32 | LlvmType::I64),
            Some(LlvmType::I8 | LlvmType::I16 | LlvmType::I32 | LlvmType::I64)
        ) | (
            "Plus" | "Minus",
            Some(LlvmType::Float),
            Some(LlvmType::Float)
        ) | (
            "Plus" | "Minus",
            Some(LlvmType::Double),
            Some(LlvmType::Double)
        ) | ("NOT", Some(LlvmType::I1), Some(LlvmType::I1))
    )
}

fn binary_supported(operator: &str, left: &Type, right: &Type, result: &Type) -> bool {
    let Some(left_llvm) = llvm_type(left) else {
        return false;
    };
    let Some(right_llvm) = llvm_type(right) else {
        return false;
    };
    let Some(result_llvm) = llvm_type(result) else {
        return false;
    };
    // `=` / `<>` between a general alternative and a value of one of its
    // members; two alternatives are not compared here.
    if matches!(operator, "Assign" | "NotEqual")
        && (comparable_alternative(left).is_some() != comparable_alternative(right).is_some())
    {
        return !matches!((left, right), (Type::Alternative(_), Type::Alternative(_)));
    }
    match operator {
        "Plus" | "Minus" | "Star" | "Multiply" => {
            left_llvm.is_integer() && right_llvm.is_integer() && result_llvm.is_integer()
                || left_llvm.is_floating() && right_llvm.is_floating() && result_llvm.is_floating()
                || integer_union_payload(left).is_some()
                    && integer_union_payload(right).is_some()
                    && result_llvm.is_integer()
                || (integer_union_payload(left).is_some() && right_llvm.is_integer()
                    || integer_union_payload(right).is_some() && left_llvm.is_integer())
                    && result_llvm.is_integer()
                || (float_union_payload(left).is_some() && right_llvm.is_floating()
                    || float_union_payload(right).is_some() && left_llvm.is_floating())
                    && result_llvm.is_floating()
                || float_union_payload(left).is_some()
                    && float_union_payload(right).is_some()
                    && result_llvm.is_floating()
                || operator == "Plus"
                    && left_llvm == LlvmType::Ptr
                    && right_llvm == LlvmType::Ptr
                    && result_llvm == LlvmType::Ptr
        }
        "Slash" | "Divide" => {
            left_llvm.is_floating() && right_llvm.is_floating() && result_llvm.is_floating()
                || left_llvm.is_integer() && right_llvm.is_integer() && result_llvm.is_floating()
                || integer_union_payload(left).is_some()
                    && integer_union_payload(right).is_some()
                    && result_llvm.is_floating()
                || (integer_union_payload(left).is_some() && right_llvm.is_integer()
                    || integer_union_payload(right).is_some() && left_llvm.is_integer())
                    && result_llvm.is_floating()
                || (float_union_payload(left).is_some() && right_llvm.is_floating()
                    || float_union_payload(right).is_some() && left_llvm.is_floating())
                    && result_llvm.is_floating()
                || float_union_payload(left).is_some()
                    && float_union_payload(right).is_some()
                    && result_llvm.is_floating()
        }
        // IntegerLiteral is i64; expression results may be narrower INTEGER/BYTE/….
        // Emission coerces operands to the result width.
        "DIV" | "Percent" | "SHL" | "SHR" | "Power" => {
            left_llvm.is_integer() && right_llvm.is_integer() && result_llvm.is_integer()
                || operator == "Power"
                    && left_llvm.is_floating()
                    && right_llvm.is_floating()
                    && result_llvm.is_floating()
                || operator == "Power"
                    && left_llvm.is_integer()
                    && right_llvm.is_integer()
                    && result_llvm.is_floating()
        }
        "AND" | "OR" | "XOR" => {
            left_llvm.is_integer() && right_llvm.is_integer() && result_llvm.is_integer()
                || left_llvm == LlvmType::I1
                    && right_llvm == LlvmType::I1
                    && result_llvm == LlvmType::I1
        }
        "Less" | "LessEqual" | "Greater" | "GreaterEqual" | "Equal" | "Assign" | "NotEqual" => {
            result_llvm == LlvmType::I1
                && (left_llvm == right_llvm
                    || left_llvm.is_integer() && right_llvm.is_integer()
                    || left_llvm.is_floating() && right_llvm.is_floating())
                || result_llvm == LlvmType::I1
                    && (integer_union_payload(left).is_some() && right_llvm.is_integer()
                        || integer_union_payload(right).is_some() && left_llvm.is_integer())
        }
        _ => false,
    }
}

#[path = "llvm/control_flow.rs"]
mod control_flow;

#[path = "llvm/arc.rs"]
mod arc;
#[path = "llvm/arc_ops.rs"]
mod arc_ops;
#[path = "llvm/arc_runtime.rs"]
mod arc_runtime;
#[path = "llvm/layout.rs"]
mod layout;
use layout::llvm_type;

#[allow(clippy::too_many_arguments)]
#[allow(clippy::too_many_lines)]
#[path = "llvm/emission1.rs"]
mod emission1;
use emission1::lower_scalar_instruction;
#[path = "llvm/emission2.rs"]
mod emission2;
use emission2::{
    checked_intrinsic, cleanup_owned_memory, emit_checked_integer_op, float_compare_cond,
    integer_compare_cond, lower_print_value, lower_terminator,
};
#[path = "llvm/loop_emission.rs"]
mod loop_emission;
use loop_emission::{lower_for_condition, lower_for_fits};
#[path = "llvm/bndata_columns.rs"]
mod bndata_columns;
use bndata_columns::{
    lower_bndata_add_integer_column, lower_bndata_add_simple_column, lower_bndata_column_name,
    lower_bndata_count, lower_bndata_status_call,
};
#[path = "llvm/bndata_ops.rs"]
mod bndata_ops;
use bndata_ops::{
    lower_bndata_binary_transform, lower_bndata_copy, lower_bndata_join, lower_bndata_reduce,
    lower_bndata_select, lower_bndata_set_label, lower_bndata_transform, lower_bndata_zscore,
};
#[path = "llvm/bndata_convert.rs"]
mod bndata_convert;
use bndata_convert::{
    lower_bndata_convert, lower_bndata_count_na, lower_bndata_fill_na, lower_bndata_slice,
};
#[cfg(feature = "sqlite")]
#[path = "llvm/sqlite_ops.rs"]
mod sqlite_ops;
#[cfg(feature = "sqlite")]
use sqlite_ops::{lower_sqlite_call, sqlite_call_supported};
#[path = "llvm/indirect_call.rs"]
mod indirect_call;
use indirect_call::lower_indirect_call;
#[path = "llvm/ffi_calls.rs"]
mod ffi_calls;
use ffi_calls::{bnffi_method, bnffi_type_code, is_bnffi_type, lower_bnffi_call};
#[path = "llvm/call_emission.rs"]
mod call_emission;
#[path = "llvm/native_args.rs"]
mod native_args;
#[path = "llvm/native_call.rs"]
mod native_call;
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
use print_emission::{
    define_type_name_globals, lower_print_emission, lower_print_handle_error_union,
    lower_print_language_error_union,
};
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
use runtime::{
    bn_rt_call_supported, bndata_dataframe_method, emit_checked_i32, emit_checked_i32_eq_zero,
    extend_to_i32, is_bn_rt_host_call, is_bndata_dataframe_call, lower_bn_rt_call,
    take_continuation, value_reg,
};
#[path = "llvm/runtime_abi.rs"]
mod runtime_abi;
#[path = "llvm/runtime_net.rs"]
mod runtime_net;
use runtime_net::{is_net_cidr_type, lower_net_call};
#[path = "llvm/runtime_process.rs"]
mod runtime_process;
use runtime_process::lower_process_call;
#[path = "llvm/runtime_dispatch.rs"]
mod runtime_dispatch;
use runtime_dispatch::lower_bn_dispatch_call;
#[path = "llvm/fs_emission.rs"]
mod fs_emission;
use fs_emission::{DirectoryCall, FS_CALLS, fs_call_supported, lower_fs_call};
#[path = "llvm/debug_info.rs"]
mod debug_info;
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
    emit_status_result, emit_void_call_result, emit_void_result,
};
#[path = "llvm/math.rs"]
mod math;
use math::{bnmath_call_supported, bnmath_method, lower_bnmath_call};
#[path = "llvm/vectors.rs"]
mod vectors;
use vectors::{
    emit_allocate, emit_delete, emit_is, emit_member, emit_optional_float_default, emit_set_member,
    emit_store_object_class, emit_vector, emit_vector_index, emit_vector_length,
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
use functions::{
    analyze_reachable, dispatch_trampoline_symbol, emit_function, function_return_llvm,
    is_void_type, live_flag, llvm_function_symbol, string_global,
};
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
use arc::{REGION_HEADER_BYTES, held_object, is_class_type, is_region_type, object_class};
use helpers::{
    CryptoAlternativeRelease, bncompress_method, bncrypto_alternative_release,
    bncrypto_handle_release, bncrypto_method, carries_bncompress_bytes, carries_bncompress_zip,
    carries_bncrypto_bytes, carries_bncrypto_key, carries_bncrypto_private_key,
    carries_bncrypto_public_key, carries_bncrypto_secret, carries_bncrypto_secret_key,
    class_init_flag, coerce_return_operand, coerce_to_type, emit_input_runtime, extend_to_i64,
    float_additive_identity, float_constant, instruction_name, integer_constant, integer_kind,
    is_bncompress_bytes_type, is_bncompress_zip_type, is_bncrypto_bytes_type, is_bncrypto_key_type,
    is_bncrypto_secret_key_type, is_bncrypto_secret_type, is_unsigned, parse_float_constant,
    parse_integer, sanitize_symbol, static_global_name, unsupported_call_detail,
    unsupported_instruction, unsupported_instruction_detail,
};
#[cfg(feature = "json")]
use helpers::{bnjson_member, carries_bnjson};
#[cfg(feature = "sqlite")]
use helpers::{bnsqlite_method, carries_bnsqlite_connection, is_bnsqlite_connection_type};
use layout::{
    OBJECT_HEADER_BYTES, class_instance_bytes, class_layout_fields, field_byte_offset, field_type,
    is_struct_type, struct_copy_supported, struct_owner, vector_field_offsets,
};

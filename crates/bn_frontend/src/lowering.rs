// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use crate::{
    ast::{
        Block as AstBlock, DeclarationKind, DestructuringBinding, Expression, ExpressionKind,
        ForHeader, FunctionSignature, Item, Literal, Program, Statement, TypeAtom, TypeReference,
        compound_binary_operator,
    },
    diagnostic::Diagnostic,
    module_graph::{ModuleGraph, ModuleId as FrontendModuleId},
    semantic::{SemanticModel, SymbolId as FrontendSymbolId, static_len},
    source::Span,
};

pub use crate::types::{FloatType, IntegerType, PointerLength, Type};

#[path = "lowering/method_index.rs"]
mod method_index;
use method_index::MethodIndex;
#[path = "lowering/builder.rs"]
mod builder;
#[path = "lowering/field_layouts.rs"]
mod field_layouts;
#[path = "lowering/qualify.rs"]
mod qualify;
pub use bn_ir::{
    BasicBlock, BlockId, ClassModel, Constant, FieldId, FieldLayout, FieldLayoutEntry, FieldRef,
    FieldSlot, Function, FunctionKind, Instruction, Module, ModuleId, SymbolId, Terminator,
    ValidatedModule, ValueId, validate, validate_module,
};
use builder::ExpressionLowering;
use field_layouts::{lower_field_layout, record_owner, resolve_member_fields};
use qualify::{
    class_ir_name, class_method_name, destructor_name, is_host_or_builtin_owner,
    is_user_class_name, namespace_function, qualified_class_name, static_class_name,
    user_class_name,
};

pub(crate) fn ir_symbol_id(value: FrontendSymbolId) -> SymbolId {
    SymbolId::from_raw(value.value())
}

fn ir_module_id(value: FrontendModuleId) -> ModuleId {
    ModuleId(value.0)
}

/// The fully qualified names of the interfaces `program` declares.
fn lowered_interfaces(program: &Program, prefix: &str) -> BTreeSet<String> {
    program
        .items
        .iter()
        .filter_map(|item| match item {
            Item::Declaration {
                kind: DeclarationKind::Interface,
                name,
                ..
            } => Some(qualified_class_name(prefix, name)),
            _ => None,
        })
        .collect()
}

/// The module's class relation from semantic analysis, with the names
/// `bn_ir` compares: local classes and interfaces get `prefix`; imported
/// ones are already `#<module>.Name`.
fn lowered_class_model(model: &SemanticModel, prefix: &str) -> ClassModel {
    let mut class_model = ClassModel::new();
    for (class, base) in &model.class_model.bases {
        class_model.add_base(
            qualified_class_name(prefix, class),
            qualified_class_name(prefix, base),
        );
    }
    for (class, interfaces) in &model.class_model.interfaces {
        for interface in interfaces {
            class_model.add_interface(
                qualified_class_name(prefix, class),
                qualified_class_name(prefix, interface),
            );
        }
    }
    class_model
}

#[derive(Clone)]
struct PendingField {
    name: String,
    ty: Type,
    weak: bool,
    span: Span,
}

#[derive(Clone)]
struct PendingLayout {
    owner: String,
    span: Span,
    fields: Vec<PendingField>,
}

/// The declarations of a user module whose fields have a layout.
const USER_LAYOUT_KINDS: &[DeclarationKind] = &[DeclarationKind::Class, DeclarationKind::Struct];

/// The field layouts of the declarations of `program` whose kind is in `kinds`.
fn collect_layouts(
    program: &Program,
    model: &SemanticModel,
    prefix: &str,
    kinds: &[DeclarationKind],
    layouts: &mut HashMap<String, PendingLayout>,
) {
    for item in &program.items {
        let Item::Declaration {
            kind,
            name,
            statements,
            span,
            ..
        } = item
        else {
            continue;
        };
        if !kinds.contains(kind) {
            continue;
        }
        let owner = qualified_class_name(prefix, name);
        let mut fields: Vec<PendingField> = statements
            .iter()
            .filter_map(|statement| {
                let Statement::Binding {
                    name,
                    type_ref,
                    is_static: false,
                    span,
                    ..
                } = statement
                else {
                    return None;
                };
                Some(PendingField {
                    name: name.clone(),
                    ty: type_at(model, *span).unwrap_or_else(|_| named_or_void(type_ref)),
                    weak: type_ref
                        .alternatives
                        .first()
                        .is_some_and(|atom| atom.name == "WEAK"),
                    span: *span,
                })
            })
            .collect();
        if *kind == DeclarationKind::Class && model.destructor_classes.contains(name) {
            fields.push(PendingField {
                name: bn_ir::names::built_field(&owner),
                ty: Type::Boolean,
                weak: false,
                span: *span,
            });
        }
        layouts.insert(
            owner.clone(),
            PendingLayout {
                owner,
                span: *span,
                fields,
            },
        );
    }
}

fn collect_semantic_record_layouts(
    model: &SemanticModel,
    prefix: &str,
    layouts: &mut HashMap<String, PendingLayout>,
) {
    #[expect(
        clippy::iter_over_hash_type,
        reason = "each owner fills its own layout entry: the order changes nothing"
    )]
    for (owner, members) in &model.record_members {
        let owner = qualified_class_name(prefix, owner);
        layouts
            .entry(owner.clone())
            .or_insert_with(|| PendingLayout {
                owner,
                span: Span::unknown(),
                fields: members
                    .iter()
                    .map(|member| PendingField {
                        name: member.name.clone(),
                        ty: member.ty.clone(),
                        weak: false,
                        span: member.span,
                    })
                    .collect(),
            });
    }
}

fn lowered_field_metadata(
    pending: &HashMap<String, PendingLayout>,
    class_bases: &BTreeMap<String, String>,
) -> Result<(Vec<String>, BTreeMap<String, FieldLayout>), Diagnostic> {
    let mut names = Vec::new();
    let mut ids = HashMap::new();
    let mut layouts = BTreeMap::new();
    let mut visiting = HashSet::new();
    let mut owners = pending.keys().cloned().collect::<Vec<_>>();
    owners.sort();
    for owner in owners {
        lower_field_layout(
            &owner,
            pending,
            class_bases,
            &mut names,
            &mut ids,
            &mut layouts,
            &mut visiting,
        )?;
    }
    Ok((names, layouts))
}

struct OpenBlock {
    instructions: Vec<Instruction>,
    terminator: Option<Terminator>,
}

struct LoopTargets {
    kind: &'static str,
    exit: BlockId,
    continue_at: BlockId,
    /// Open scopes outside the loop body: `EXIT` and `CONTINUE` release the
    /// ones from here inward.
    scope_depth: usize,
    /// Held `FOR EACH` collections live at this loop: jumping out of an inner
    /// `FOR EACH` releases the ones from here inward without touching outer ones.
    held_depth: usize,
}

enum AssignPlace {
    Binding {
        symbol: SymbolId,
        indices: Vec<ValueId>,
    },
    Member {
        object: ValueId,
        name: String,
        owner: String,
    },
    MemberIndex {
        object: ValueId,
        name: String,
        owner: String,
        indices: Vec<ValueId>,
    },
    FieldIndex {
        symbol: SymbolId,
        root_owner: String,
        path: Vec<String>,
        indices: Vec<ValueId>,
    },
    Field {
        symbol: SymbolId,
        root_owner: String,
        path: Vec<String>,
    },
    Static {
        class: String,
        field: String,
    },
    StaticIndex {
        class: String,
        field: String,
        indices: Vec<ValueId>,
    },
}

/// A local that owns a reference.
type Owner = (SymbolId, Type, Span);

struct Builder<'a> {
    model: &'a SemanticModel,
    methods: &'a MethodIndex,
    prefix: String,
    module_id: FrontendModuleId,
    blocks: Vec<OpenBlock>,
    current: BlockId,
    next_value: u32,
    loops: Vec<LoopTargets>,
    receiver: Option<(SymbolId, Type)>,
    in_destructor: bool,
    /// Post-body epilogue block of a `DESTRUCTOR` (runs base destructor before returning).
    destructor_exit: Option<BlockId>,
    derived_fields: Option<String>,
    /// The class whose constructor this is, while a field waits for its first
    /// value there.
    building: Option<builder::construction::Building>,
    // Ownership (proposal `arc-shared-core-0.6.5`), decided here only.
    /// The ARC locals of each open block, in declaration order.
    scopes: Vec<Vec<Owner>>,
    /// The names `IS T AS name` stored since the last condition or statement
    /// ended; the innermost scope owns them until then.
    tested: Vec<Owner>,
    /// Every such name: the only owners an interactive session does not keep.
    tested_symbols: HashSet<SymbolId>,
    /// The function is an interactive session's entry: its outer scope belongs
    /// to the session, which keeps those locals for later turns, so the turn
    /// never releases it (ide-tooling.md, "Interactive sessions").
    session_owned_scope: bool,
    /// Owned values nothing has consumed yet, with the span that made them.
    owned: Vec<(ValueId, Span)>,
    /// Owned values a loop still uses after the jump that would release a
    /// temporary. Released on `RETURN`/`STOP`, or by the loop when it ends.
    held: Vec<(ValueId, Span)>,
    /// Whether a release that may run a `DESTRUCTOR` is followed by the check
    /// for a `STOP` (see `stop_check`).
    checks_releases: bool,
    /// The type of every value emitted so far.
    value_types: HashMap<ValueId, Type>,
    /// `AS WEAK` locals: never retained, never released.
    weak_locals: HashSet<SymbolId>,
    /// The function's parameters: borrowed, so `RELEASE` only ends them.
    parameters: HashSet<SymbolId>,
    /// The function named by each function constant emitted so far.
    function_names: HashMap<ValueId, String>,
    /// Source names of local bindings and parameters by `SymbolId`.
    symbol_names: HashMap<SymbolId, String>,
    /// The vectors of computed dimensions that each alternative local declares.
    declared_dimensions: HashMap<SymbolId, Vec<builder::DeclaredVector>>,
    /// The statements that lower to no instruction, for the debugger.
    jumps: HashMap<BlockId, bn_ir::Jump>,
    /// The next hidden local (`builder/places.rs`), counted down from below
    /// the synthetic `SELF`.
    next_hidden_local: u32,
}

/// Returns a source-spanned diagnostic if the AST contains a construct that
/// is not part of the core IR yet or if semantic resolution data is missing.
///
/// # Errors
///
/// Returns a diagnostic when semantic information is missing or lowering encounters an unsupported construct.
fn lower_unvalidated(program: &Program, model: &SemanticModel) -> Result<Module, Diagnostic> {
    let functions = lower_program(
        program,
        model,
        FrontendModuleId(0),
        "",
        &MethodIndex::new(collect_methods(program, "")),
    )?;
    let class_model = lowered_class_model(model, "");
    let mut pending_layouts = HashMap::new();
    collect_layouts(program, model, "", USER_LAYOUT_KINDS, &mut pending_layouts);
    collect_semantic_record_layouts(model, "", &mut pending_layouts);
    let (field_names, field_layouts) =
        lowered_field_metadata(&pending_layouts, &class_model.bases)?;
    let mut module = Module {
        source_name: program.source_name.clone(),
        functions,
        field_names,
        field_layouts,
        weak_statics: collect_weak_statics(program, ""),
        class_model,
        interfaces: lowered_interfaces(program, ""),
        library_modules: HashMap::new(),
        library_bindings: HashMap::new(),
        host_uses: host_uses(model),
        filesystem_import: filesystem_import_span(program),
        console_import: console_import_span(program),
        native_without_library: native_without_library(program, model, None),
    };
    resolve_member_fields(&mut module)?;
    Ok(module)
}

/// The first native member `program` declares, when no descriptor binds it to a
/// library. `module` is the name of an imported module.
fn native_without_library(
    program: &Program,
    model: &SemanticModel,
    module: Option<&str>,
) -> Option<bn_ir::NativeWithoutLibrary> {
    program.items.iter().find_map(|item| {
        let Item::Declaration {
            kind: DeclarationKind::Class,
            name: class,
            statements,
            ..
        } = item
        else {
            return None;
        };
        statements.iter().find_map(|statement| match statement {
            Statement::MemberFunction {
                name,
                body: Some(body),
                span,
                ..
            } if is_native_member(model, class, name, &body.statements) => {
                let module = module
                    .map(|module| format!("{module}."))
                    .unwrap_or_default();
                Some(bn_ir::NativeWithoutLibrary {
                    member: format!("{module}{class}.{name}"),
                    span: *span,
                })
            }
            _ => None,
        })
    })
}

/// Whether the member `name` of `class`, with `body`, is a native declaration:
/// an empty body in a class that `EXTENDS HOST.NativeHandle`.
fn is_native_member(model: &SemanticModel, class: &str, name: &str, body: &[Statement]) -> bool {
    body.is_empty() && name != "DESTRUCTOR" && model.native_handle_classes.contains(class)
}

/// Lowers and validates one program for a backend handoff.
///
/// This is the language-level gate only. Target capability checks (for example
/// whether LLVM can emit a valid BN operation) belong to a separate
/// `validate_for(target)` stage and must report support diagnostics rather than
/// turning a valid BN program into invalid IR.
///
/// # Errors
///
/// Returns a source-spanned diagnostic when lowering or language validation
/// fails.
pub fn lower_validated(
    program: &Program,
    model: &SemanticModel,
) -> Result<ValidatedModule, Diagnostic> {
    validate_module(lower_unvalidated(program, model)?)
}

/// Lowers one program, retaining the historical unchecked-module API.
///
/// New backend handoffs must use [`lower_validated`].
///
/// # Errors
///
/// Returns a source-spanned diagnostic when lowering or language validation
/// fails.
pub fn lower(program: &Program, model: &SemanticModel) -> Result<Module, Diagnostic> {
    lower_validated(program, model).map(ValidatedModule::into_module)
}

#[derive(Debug, Default)]
pub(crate) struct EditorLoweringCache {
    methods: Option<MethodIndex>,
    functions: HashMap<u64, Vec<Function>>,
    pub(crate) misses: usize,
}

impl EditorLoweringCache {
    pub(crate) fn clear(&mut self) {
        self.functions.clear();
    }

    fn configure(&mut self, methods: &MethodIndex, revisions: &[u64]) {
        if self.methods.as_ref() != Some(methods) {
            self.functions.clear();
            self.methods = Some(methods.clone());
        }
        let live: HashSet<_> = revisions.iter().copied().collect();
        self.functions.retain(|revision, _| live.contains(revision));
    }
}

pub(crate) fn lower_editor_graph(
    graph: &ModuleGraph,
    models: &[SemanticModel],
    revisions: &[u64],
    cache: &mut EditorLoweringCache,
) -> Result<ValidatedModule, Diagnostic> {
    validate_module(lower_graph_unvalidated(
        graph,
        models,
        Some((revisions, cache)),
    )?)
}

fn editor_functions(
    cache: &mut Option<(&[u64], &mut EditorLoweringCache)>,
    index: usize,
    lower: impl FnOnce() -> Result<Vec<Function>, Diagnostic>,
) -> Result<Vec<Function>, Diagnostic> {
    let Some((revisions, cache)) = cache else {
        return lower();
    };
    let key = revisions[index];
    if let Some(functions) = cache.functions.get(&key) {
        return Ok(functions.clone());
    }
    let functions = lower()?;
    cache.functions.insert(key, functions.clone());
    cache.misses += 1;
    Ok(functions)
}

/// Lowers every module in an acyclic graph into one IR module.
///
/// Imported functions are named `#id.name` so two modules may export `Soma`.
///
/// # Errors
///
/// Returns a source-spanned diagnostic if any module cannot be lowered.
#[allow(clippy::too_many_lines)] // Module graph lowering preserves one deterministic construction path.
fn lower_graph_unvalidated(
    graph: &ModuleGraph,
    models: &[SemanticModel],
    mut cache: Option<(&[u64], &mut EditorLoweringCache)>,
) -> Result<Module, Diagnostic> {
    let mut methods = MethodIndex::default();
    for loaded in &graph.modules {
        let prefix = module_prefix(ir_module_id(graph.root), ir_module_id(loaded.id));
        methods.extend(collect_methods(&loaded.program, &prefix));
    }
    if let Some((revisions, cache)) = cache.as_mut() {
        cache.configure(&methods, revisions);
    }
    let mut functions = Vec::new();
    let mut class_model = ClassModel::new();
    let mut interfaces = BTreeSet::new();
    let mut pending_layouts = HashMap::new();
    for loaded in &graph.modules {
        let index = usize::try_from(loaded.id.0)
            .map_err(|_| ir_error("module index does not fit", Span::unknown()))?;
        let model = models
            .get(index)
            .ok_or_else(|| ir_error("missing semantic model for module", Span::unknown()))?;
        let prefix = module_prefix(ir_module_id(graph.root), ir_module_id(loaded.id));
        // Standard modules contribute their class declarations (names only)
        // so a user class may implement a standard interface; their bodies
        // are bound natively and are not lowered; their STATIC initializers are.
        let loaded_model = lowered_class_model(model, &prefix);
        for (sub, base) in loaded_model.bases {
            class_model.add_base(sub, base);
        }
        for (sub, ifaces) in loaded_model.interfaces {
            for iface in ifaces {
                class_model.add_interface(&sub, iface);
            }
        }
        // Every module's interfaces, a library's included: a call through
        // one dispatches on the receiver's runtime class.
        interfaces.extend(lowered_interfaces(&loaded.program, &prefix));
        if let Some(binding) = loaded.binding.as_ref() {
            // Bound modules may declare STRUCT values and regular BN classes
            // (such as wrapper classes with fields/destructors alongside
            // `HOST.NativeHandle` classes); collect layouts for both.
            collect_layouts(
                &loaded.program,
                model,
                &prefix,
                USER_LAYOUT_KINDS,
                &mut pending_layouts,
            );
            let declared = qualify::declared_type_names(&loaded.program);
            qualify::qualify_layouts(&mut pending_layouts, &prefix, &declared);
            // Standard modules exporting `Limits` fold their range constants
            // where they are read (`is_limits_constant_owner`): no storage.
            let skip_static = loaded.program.items.iter().any(|item| {
                matches!(
                    item,
                    Item::Declaration {
                        kind: DeclarationKind::Class,
                        name,
                        ..
                    } if name == constants::LIMITS_CLASS
                )
            });
            functions.extend(editor_functions(&mut cache, index, || {
                let mut data = lower_standard_module_data(
                    &loaded.program,
                    model,
                    loaded.id,
                    &prefix,
                    &methods,
                    binding,
                    skip_static,
                )?;
                qualify::qualify_functions(&mut data, &prefix, &declared);
                Ok(data)
            })?);
            continue;
        }
        let declared = qualify::declared_type_names(&loaded.program);
        collect_layouts(
            &loaded.program,
            model,
            &prefix,
            USER_LAYOUT_KINDS,
            &mut pending_layouts,
        );
        collect_semantic_record_layouts(model, &prefix, &mut pending_layouts);
        qualify::qualify_layouts(&mut pending_layouts, &prefix, &declared);
        functions.extend(editor_functions(&mut cache, index, || {
            let mut lowered = lower_program(&loaded.program, model, loaded.id, &prefix, &methods)?;
            qualify::qualify_functions(&mut lowered, &prefix, &declared);
            Ok(lowered)
        })?);
    }
    let root = graph.modules.iter().find(|module| module.id == graph.root);
    let source_name = root.and_then(|module| module.program.source_name.clone());
    let filesystem_import = graph
        .modules
        .iter()
        .find_map(|module| filesystem_import_span(&module.program));
    let host_uses = models
        .iter()
        .map(host_uses)
        .fold(bn_ir::HostUses::default(), |first, other| {
            merged_uses(&first, &other)
        });
    let console_import = graph
        .modules
        .iter()
        .find_map(|module| console_import_span(&module.program));
    let source_prefixes = graph
        .modules
        .iter()
        .filter(|loaded| loaded.binding.is_none())
        .map(|loaded| {
            let id = ir_module_id(loaded.id);
            (id, module_prefix(ir_module_id(graph.root), id))
        })
        .collect();
    qualify::canonicalize_layouts(&mut pending_layouts, &source_prefixes);
    let (field_names, field_layouts) =
        lowered_field_metadata(&pending_layouts, &class_model.bases)?;
    let mut module = Module {
        source_name,
        functions,
        field_names,
        field_layouts,
        weak_statics: graph
            .modules
            .iter()
            .flat_map(|loaded| {
                let prefix = module_prefix(ir_module_id(graph.root), ir_module_id(loaded.id));
                collect_weak_statics(&loaded.program, &prefix)
            })
            .collect(),
        class_model,
        interfaces,
        library_modules: graph
            .modules
            .iter()
            .filter(|loaded| loaded.binding.is_some())
            .filter_map(|loaded| {
                let name = loaded.path.file_stem()?.to_str()?;
                Some((ir_module_id(loaded.id), name.to_owned()))
            })
            .collect(),
        library_bindings: graph
            .modules
            .iter()
            .filter_map(|loaded| {
                let table = loaded.binding.as_ref()?;
                Some((ir_module_id(loaded.id), std::sync::Arc::clone(table)))
            })
            .collect(),
        host_uses,
        filesystem_import,
        console_import,
        native_without_library: graph
            .modules
            .iter()
            .zip(models)
            .find_map(|(loaded, model)| {
                if loaded.binding.is_some() {
                    return None;
                }
                let module = (loaded.id != graph.root)
                    .then(|| loaded.path.file_stem()?.to_str())
                    .flatten();
                native_without_library(&loaded.program, model, module)
            }),
    };
    qualify::canonicalize_imports(&mut module, &source_prefixes);
    resolve_member_fields(&mut module)?;
    Ok(module)
}

/// Lowers and validates a complete module graph for a backend handoff.
///
/// # Errors
///
/// Returns a source-spanned diagnostic when lowering or language validation
/// fails.
pub fn lower_graph_validated(
    graph: &ModuleGraph,
    models: &[SemanticModel],
) -> Result<ValidatedModule, Diagnostic> {
    validate_module(lower_graph_unvalidated(graph, models, None)?)
}

/// Lowers a complete graph, retaining the historical module-returning API.
///
/// New backend handoffs must use [`lower_graph_validated`].
///
/// # Errors
///
/// Returns a source-spanned diagnostic when lowering or language validation
/// fails.
pub fn lower_graph(graph: &ModuleGraph, models: &[SemanticModel]) -> Result<Module, Diagnostic> {
    lower_graph_validated(graph, models).map(ValidatedModule::into_module)
}

#[path = "lowering/lowering.rs"]
mod program_lowering;
use method_index::{collect_methods, collect_weak_statics};
use program_lowering::{lower_program, lower_standard_module_data, module_prefix};

#[path = "lowering/constants.rs"]
pub(crate) mod constants;
#[path = "lowering/host_uses.rs"]
mod host_uses;
#[path = "lowering/ir_error.rs"]
mod ir_error;
#[path = "lowering/types.rs"]
mod types;
pub(crate) use constants::module_constant;
use constants::{
    capability_constant, folded_constant, host_capability_constant, is_limits_constant_owner,
    math_constant, typed_literal_constant,
};
use host_uses::{console_import_span, filesystem_import_span, host_uses, merged_uses};
use ir_error::{ir_error, unknown_operator};
use types::{
    display_type, expression_type, is_namespace_type, is_numeric_type_name, named_or_void,
    pointer_test_with_identity, type_at, type_test_name,
};

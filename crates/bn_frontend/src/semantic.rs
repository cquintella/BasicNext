// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use bn_types::class_model::ClassModel;

use crate::{
    ast::{
        Block, DeclarationKind, DestructuringBinding, ExprId, Expression, ExpressionKind,
        ForHeader, FunctionSignature, Item, Literal, Program, Statement, TypeReference,
    },
    diagnostic::{DiagId, Diagnostic, DiagnosticValue, Label, LabelStyle},
    module_graph::{ModuleGraph, ModuleId},
    source::Span,
};

pub use crate::types::{FloatType, IntegerType, PointerLength, Type};

#[path = "semantic/const_eval.rs"]
mod const_eval;
#[path = "semantic/diagnostics.rs"]
mod diagnostics;
#[path = "semantic/entry_point.rs"]
mod entry_point;
#[path = "semantic/integer_literals.rs"]
mod integer_literals;
#[path = "semantic/member_targets.rs"]
mod member_targets;
#[path = "semantic/returns.rs"]
mod returns;
#[path = "semantic/self_super.rs"]
mod self_super;
#[path = "semantic/type_kinds.rs"]
mod type_kinds;
#[path = "semantic/vector_shapes.rs"]
mod vector_shapes;
#[path = "semantic/written_bindings.rs"]
mod written_bindings;
pub(crate) use diagnostics::*;
#[allow(clippy::wildcard_imports)]
use integer_literals::*;
pub(crate) use integer_literals::{constant_integer, literal_type};
pub(crate) use member_targets::*;
pub(crate) use returns::*;
pub(crate) use self_super::*;
pub use type_kinds::display;
#[allow(clippy::wildcard_imports)]
use type_kinds::*;
pub(crate) use type_kinds::{is_core_task_type, is_dispatch_class, typeof_name};
pub(crate) use vector_shapes::static_len;
#[allow(clippy::wildcard_imports)]
use vector_shapes::*;
pub(crate) use written_bindings::*;

#[must_use]
pub(crate) fn static_size_of(ty: &Type) -> Option<u64> {
    crate::types::static_size_of(ty)
}

#[must_use]
pub fn integer_byte_size(kind: IntegerType) -> u64 {
    crate::types::integer_byte_size(kind)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub struct SymbolId(u32);
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub struct TypeId(u32);

impl SymbolId {
    #[must_use]
    pub fn value(self) -> u32 {
        self.0
    }

    #[must_use]
    pub const fn from_raw(id: u32) -> Self {
        Self(id)
    }
}

impl SemanticModel {
    #[must_use]
    pub fn expression(&self, id: ExprId) -> Option<&ResolvedExpression> {
        self.expression_index
            .get(&id)
            .and_then(|&index| self.expressions.get(index))
    }

    /// The resolved type of the function return type reference at `span`.
    #[must_use]
    pub(crate) fn return_type(&self, span: Span) -> Option<&Type> {
        self.return_types.get(&span)
    }

    #[must_use]
    pub(crate) fn symbol_at(&self, span: Span) -> Option<&ResolvedSymbol> {
        self.symbols.iter().find(|symbol| symbol.span == span)
    }
}

#[derive(Clone, Debug)]
pub struct ResolvedSymbol {
    pub id: SymbolId,
    pub type_id: TypeId,
    pub name: String,
    pub type_name: String,
    pub ty: Type,
    pub constant: bool,
    /// Declared by the module (`CONST`, `FUNCTION`, `CLASS`, an import), not by
    /// a function: only then may its name be looked up among the module's.
    pub module_level: bool,
    pub span: Span,
}

#[derive(Clone, Debug, Default)]
pub struct SemanticModel {
    pub symbols: Vec<ResolvedSymbol>,
    pub expressions: Vec<ResolvedExpression>,
    /// The position of each entry of `expressions`, by node id: a lookup per
    /// node stays O(1) on a long expression.
    expression_index: HashMap<ExprId, usize>,
    /// The resolved type of each function return type reference, by its span
    /// (a type reference is source text, never desugared).
    return_types: HashMap<Span, Type>,
    pub layouts: HashMap<String, u64>,
    /// The class relation, with interfaces resolved to `#<module>.Name`.
    pub class_model: ClassModel,
    /// The classes in this module that `EXTENDS HOST.NativeHandle`.
    pub native_handle_classes: HashSet<String>,
    /// The classes a library module served through its binding descriptor
    /// counts (its `handle` records): a copy retains one, the end of the
    /// last binding releases it.
    pub counted_library_classes: HashSet<(ModuleId, String)>,
    /// The `HOST` capabilities each such library writes through, by the
    /// module name a program imports (its `uses` records).
    pub library_capabilities: HashMap<String, Vec<String>>,
    /// The standard (`modules/bn/`) modules this module imports.
    pub standard_modules: HashSet<ModuleId>,
    pub module_constants: Arc<HashMap<(ModuleId, String), ConstantValue>>,
    /// Instance data members known to semantic analysis for imported and HOST
    /// record-like types. Lowering projects these into IR layouts without
    /// leaking semantic identities into `bn_ir`.
    pub record_members: HashMap<String, Vec<RecordMember>>,
    /// Data fields of each `STRUCT`, in declaration order. The key is the
    /// local name, or `#<module>.Name` for an imported struct. A positional
    /// literal reads this order. `record_members` is sorted by name and is
    /// not this list.
    pub struct_fields: HashMap<String, Vec<RecordMember>>,
    pub host_aliases: HashMap<String, String>,
    /// `STRUCT` fields a destructuring `LET` reads. The read has no member
    /// expression of its own, so the unused-field check consults this list.
    pub destructured_fields: Vec<MemberTarget>,
    /// The locals that `IS T AS name` declares.
    pub tested_names: HashSet<SymbolId>,
    /// The fields the `CONSTRUCTOR` of their class gives their first value, by
    /// the span of their declaration (0.7.md, "First value in the constructor").
    pub(crate) constructor_fields: HashSet<Span>,
    /// The targets of the assignments after which no such field is missing.
    pub(crate) completing_targets: HashSet<ExprId>,
    /// The classes with a field in `constructor_fields`.
    pub(crate) waiting_classes: HashSet<String>,
    /// The classes that declare a `DESTRUCTOR` in Basic Next.
    pub(crate) destructor_classes: HashSet<String>,
    /// The typed library member that serves a polymorphic call, by the
    /// span of its callee (`Math.ABS` of an `INT64` → `ABS_INT64`).
    pub typed_calls: HashMap<Span, TypedCall>,
}

/// A call to a polymorphic library form, served by a typed member.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TypedCall {
    /// The module that declares the member.
    pub module: ModuleId,
    /// The typed member (`MIN_INT64`, `MAX_FLOAT32_VECTOR`), or the public
    /// member when a mixed floating call promotes `FLOAT32` to `FLOAT`.
    pub member: String,
    /// Per-argument target type when a scalar argument converts before the call.
    pub operands: Vec<Option<Type>>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RecordMember {
    pub name: String,
    pub ty: Type,
    pub span: Span,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ConstantValue {
    Integer(String),
    Float(String),
    String(String),
    Boolean(bool),
    Null,
    NotAvailable,
    EndOfFile,
}

impl SemanticModel {
    #[must_use]
    pub(crate) fn size_of(&self, ty: &Type) -> Option<u64> {
        if let Some(size) = static_size_of(ty) {
            return Some(size);
        }
        match ty {
            Type::Named(name) => self.layouts.get(name).copied(),
            Type::Vector {
                element,
                dimensions,
            } => self
                .size_of(element)
                .and_then(|element| bn_types::dimension_product(dimensions)?.checked_mul(element)),
            _ => None,
        }
    }

    /// Fields of `ty` when it is a `STRUCT`, in declaration order.
    #[must_use]
    pub(crate) fn struct_fields_of(&self, ty: &Type) -> Option<&[RecordMember]> {
        let key = match ty {
            Type::Named(name) => name.clone(),
            Type::ImportedNamed { module, name } => format!("#{}.{}", module.0, name),
            _ => return None,
        };
        self.struct_fields.get(&key).map(Vec::as_slice)
    }
}

#[derive(Clone, Debug)]
pub struct ResolvedExpression {
    pub id: ExprId,
    pub span: Span,
    pub type_name: String,
    pub ty: Type,
    pub symbol_id: Option<SymbolId>,
    pub member_target: Option<MemberTarget>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MemberTarget {
    pub module: Option<ModuleId>,
    pub owner: Option<String>,
    pub name: String,
}

impl From<crate::host_spec::SpecIntegerType> for IntegerType {
    fn from(value: crate::host_spec::SpecIntegerType) -> Self {
        match value {
            crate::host_spec::SpecIntegerType::Byte => Self::Byte,
            crate::host_spec::SpecIntegerType::Int32 => Self::Int32,
            crate::host_spec::SpecIntegerType::Int64 => Self::Int64,
            crate::host_spec::SpecIntegerType::UInt16 => Self::UInt16,
            crate::host_spec::SpecIntegerType::UInt32 => Self::UInt32,
        }
    }
}

impl From<crate::host_spec::SpecFloatType> for FloatType {
    fn from(value: crate::host_spec::SpecFloatType) -> Self {
        match value {
            crate::host_spec::SpecFloatType::Float64 => Self::Float64,
        }
    }
}

impl From<crate::host_spec::SpecPointerLength> for PointerLength {
    fn from(value: crate::host_spec::SpecPointerLength) -> Self {
        match value {
            crate::host_spec::SpecPointerLength::Dynamic => Self::Dynamic,
        }
    }
}

impl From<crate::host_spec::SpecType> for Type {
    fn from(value: crate::host_spec::SpecType) -> Self {
        use crate::host_spec::SpecType;

        match value {
            SpecType::Boolean => Self::Boolean,
            SpecType::Integer(kind) => Self::Integer(kind.into()),
            SpecType::Float(kind) => Self::Float(kind.into()),
            SpecType::String => Self::String,
            SpecType::EndOfFile => Self::EndOfFile,
            SpecType::Named(name) => Self::Named(name),
            SpecType::TypeName(name) => Self::TypeName(name),
            SpecType::Function {
                parameters,
                return_type,
            } => Self::Function {
                parameters: parameters.into_iter().map(Self::from).collect(),
                return_type: Box::new(Self::from(*return_type)),
            },
            SpecType::Vector {
                element,
                dimensions,
            } => Self::Vector {
                element: Box::new(Self::from(*element)),
                dimensions,
            },
            SpecType::Pointer { element, length } => Self::Pointer {
                element: Box::new(Self::from(*element)),
                length: length.into(),
            },
            SpecType::Alternative(types) => {
                Self::Alternative(types.into_iter().map(Self::from).collect())
            }
        }
    }
}

#[path = "semantic/spelling.rs"]
mod spelling;
#[path = "semantic/type_ops.rs"]
mod type_ops;
pub use spelling::{carried_type_text, source_type_text};
pub(crate) use type_ops::*;
#[derive(Clone)]
struct Symbol {
    id: SymbolId,
    type_id: TypeId,
    ty: Type,
    declared_ty: Type,
    constant: bool,
    /// A parameter: a constant binding (0.7.md, "Memory model (ARC)").
    parameter: bool,
}
/// Distinguishes fields/constants (including `FUNCTION`-typed fields) from
/// declared methods (`FUNCTION` members and host methods).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MemberKind {
    Field,
    Method,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Member {
    ty: Type,
    is_static: bool,
    kind: MemberKind,
    visibility: MemberVisibility,
    mutable: bool,
    /// Declared with `OVERRIDE` (0.5.2 O2); only meaningful for local class methods.
    overrides: bool,
    /// Declaration span for override diagnostics; `Span::unknown()` for host and imported members.
    span: Span,
}

impl From<crate::host_spec::SpecMember> for Member {
    fn from(value: crate::host_spec::SpecMember) -> Self {
        let ty: Type = value.ty.into();
        let kind = if matches!(ty, Type::Function { .. }) {
            MemberKind::Method
        } else {
            MemberKind::Field
        };
        Self {
            ty,
            is_static: value.is_static,
            kind,
            visibility: if value.private {
                MemberVisibility::Private
            } else {
                MemberVisibility::Public
            },
            overrides: false,
            span: Span::unknown(),
            mutable: value.mutable,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
struct Constructor {
    parameters: Vec<Type>,
    public: bool,
}
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ImportedTypeInfo {
    kind: DeclarationKind,
    members: HashMap<String, Member>,
    /// Declaring `(ModuleId, class)` for inherited members in `members`.
    member_owners: std::collections::BTreeMap<String, (ModuleId, String)>,
    constructor: Option<Constructor>,
    /// Data fields in declaration order. Empty when `kind` is not a `STRUCT`.
    field_order: Vec<RecordMember>,
    /// Whether this imported class extends `HOST.NativeHandle`.
    is_native_handle: bool,
}
#[allow(clippy::struct_excessive_bools)]
struct Analyzer {
    /// Import aliases named in a type (`FS.File`, `Json.Json`): uses that no
    /// expression records, so the unused-import warning must see them too.
    type_alias_uses: std::cell::RefCell<HashSet<String>>,
    globals: HashMap<String, Symbol>,
    members: HashMap<String, HashMap<String, Member>>,
    member_overloads: HashMap<(String, String), Vec<Vec<Type>>>,
    /// The typed members (`ABS_INT64`) each library module's descriptor
    /// serves.
    typed_members: Arc<HashMap<ModuleId, HashMap<String, usize>>>,
    /// The native members of each library module, by the name its descriptor
    /// gives them (`MEAN`, `DataFrame.AddFloatColumn`).
    native_members: Arc<HashMap<ModuleId, HashSet<String>>>,
    typed_calls: HashMap<Span, TypedCall>,
    module_exports: Arc<HashMap<ModuleId, HashMap<String, Type>>>,
    module_imports: HashMap<String, ModuleId>,
    export_selectors: HashMap<String, String>,
    current_class: Option<String>,
    declaration_kinds: HashMap<String, DeclarationKind>,
    constructors: HashMap<String, Constructor>,
    /// Class → base and class → declared interfaces, in this module's
    /// namespace (local names bare, imported ones `#<module>.Name`): the one
    /// subtype relation (`bn_types::class_model`).
    class_model: ClassModel,
    native_handle_classes: HashSet<String>,
    declared_members: HashMap<String, std::collections::HashSet<String>>,
    imported_types: Arc<HashMap<(ModuleId, String), ImportedTypeInfo>>,
    standard_modules: HashSet<ModuleId>,
    is_standard_module: bool,
    next_symbol: u32,
    next_type: u32,
    symbols: Vec<ResolvedSymbol>,
    expressions: Vec<ResolvedExpression>,
    /// The position of each entry of `expressions`, by node id.
    expression_index: HashMap<ExprId, usize>,
    /// Resolved function return types, by the span of their type reference.
    return_types: HashMap<Span, Type>,
    layouts: HashMap<String, u64>,
    executable_module: bool,
    /// Whether the statements being checked are the body of `Start` (or a
    /// session turn, which stands for it): the only place `HOST.Args` and
    /// the `HOST.Env` reads are valid (0.7.md, "Host capabilities").
    in_start: bool,
    allow_variable_vectors: bool,
    collect_warnings: bool,
    warnings: Vec<Diagnostic>,
    host_aliases: HashMap<String, String>,
    /// Local `STRUCT` fields in declaration order, keyed by the struct name.
    struct_fields: HashMap<String, Vec<RecordMember>>,
    /// Struct names whose layout is on the stack, so a cycle is a
    /// `TYPE_MISMATCH` instead of a recursive walk.
    layout_active: Vec<String>,
    /// Span of the field that closes a self-containing `STRUCT`.
    recursive_struct: Option<Span>,
    /// `STRUCT` fields a destructuring `LET` reads.
    destructured_fields: Vec<MemberTarget>,
    /// The names of `IS T AS name` that some code can use, by their span.
    usable_names: HashSet<Span>,
    /// The local of each `IS T AS name`, by the span of the name.
    tested_names: HashMap<Span, Symbol>,
    constructor_fields: HashSet<Span>,
    completing_targets: HashSet<ExprId>,
    waiting_classes: HashSet<String>,
    /// Set while a bracket literal is typed in an alternative.
    literal_trials: Option<alternative_literals::LiteralTrials>,
}

#[derive(Clone, Debug)]
pub struct SemanticAnalysis {
    pub model: SemanticModel,
    pub warnings: Vec<Diagnostic>,
}

/// Resolves names and applies the currently implemented static semantic rules.
///
/// # Errors
///
/// Returns the first diagnostic found in source order.
pub fn analyze(program: &Program) -> Result<SemanticModel, Diagnostic> {
    analyze_with_modules(
        program,
        HashMap::new(),
        HashMap::new(),
        HashMap::new(),
        HashMap::new(),
        HashSet::new(),
        true,
        false,
    )
}

/// Resolves one program while collecting warning-class diagnostics separately.
/// Fatal language diagnostics still fail the analysis.
///
/// # Errors
///
/// Returns the first fatal semantic diagnostic.
pub fn analyze_with_warnings(program: &Program) -> Result<SemanticAnalysis, Diagnostic> {
    analyze_with_modules_collecting(
        program,
        HashMap::new(),
        HashMap::new(),
        HashMap::new(),
        HashMap::new(),
        HashSet::new(),
        true,
        false,
    )
}

#[derive(Debug)]
pub struct ModuleAnalysisError {
    pub module: ModuleId,
    pub diagnostic: Box<Diagnostic>,
}

#[derive(Debug)]
pub struct ModuleAnalysis {
    pub models: Vec<SemanticModel>,
    pub warnings: Vec<ModuleAnalysisError>,
}

/// Resolves every module after the import graph has been made acyclic.
///
/// # Errors
///
/// Returns the module that owns the first semantic diagnostic.
pub fn analyze_modules(graph: &ModuleGraph) -> Result<Vec<SemanticModel>, ModuleAnalysisError> {
    Ok(analyze_modules_with_warnings_mode(graph, false)?.models)
}

/// Resolves every module and returns warning-class diagnostics separately.
///
/// # Errors
///
/// Returns the first fatal diagnostic and its owning module.
pub fn analyze_modules_with_warnings(
    graph: &ModuleGraph,
) -> Result<ModuleAnalysis, ModuleAnalysisError> {
    analyze_modules_with_warnings_mode(graph, true)
}

fn analyze_modules_with_warnings_mode(
    graph: &ModuleGraph,
    collect_warnings: bool,
) -> Result<ModuleAnalysis, ModuleAnalysisError> {
    let context = AnalysisContext::new(graph);
    analyze_graph(graph, collect_warnings, &context, None)
}

#[derive(Debug, PartialEq)]
struct AnalysisContext {
    exports: Arc<HashMap<ModuleId, HashMap<String, Type>>>,
    imported_types: Arc<HashMap<(ModuleId, String), ImportedTypeInfo>>,
    imported_class_model: Arc<ClassModel>,
    module_constants: Arc<HashMap<(ModuleId, String), ConstantValue>>,
    capabilities: HashMap<String, Vec<String>>,
    typed: Arc<HashMap<ModuleId, HashMap<String, usize>>>,
    native: Arc<HashMap<ModuleId, HashSet<String>>>,
    standard: HashMap<ModuleId, Arc<bn_ir::binding::BindingTable>>,
}

impl AnalysisContext {
    fn new(graph: &ModuleGraph) -> Self {
        let mut exports = HashMap::new();
        for module in &graph.modules {
            exports.insert(module.id, exported_declarations(module, &exports));
        }
        let imported_class_model = imported_class_model(graph);
        let imported_types = imported_type_catalog(graph, &imported_class_model);
        let module_constants = exported_constants(graph, &exports);
        Self {
            exports: Arc::new(exports),
            imported_types: Arc::new(imported_types),
            imported_class_model: Arc::new(imported_class_model),
            module_constants: Arc::new(module_constants),
            capabilities: library_capabilities(graph),
            typed: Arc::new(typed_members(graph)),
            native: Arc::new(native_members(graph)),
            standard: graph
                .modules
                .iter()
                .filter_map(|module| Some((module.id, Arc::clone(module.binding.as_ref()?))))
                .collect(),
        }
    }
}

#[derive(Debug, Default)]
pub(crate) struct EditorSemanticCache {
    context: Option<AnalysisContext>,
    modules: HashMap<u64, SemanticAnalysis>,
    pub(crate) misses: usize,
}

impl EditorSemanticCache {
    pub(crate) fn update_context(&mut self, graph: &ModuleGraph, revisions: &[u64]) -> bool {
        let context = AnalysisContext::new(graph);
        if self.context.as_ref() == Some(&context) {
            let live: HashSet<_> = revisions.iter().copied().collect();
            self.modules.retain(|key, _| live.contains(key));
            return false;
        }
        self.context = Some(context);
        self.modules.clear();
        true
    }
}

pub(crate) fn analyze_editor_graph(
    graph: &ModuleGraph,
    revisions: &[u64],
    cache: &mut EditorSemanticCache,
) -> Result<ModuleAnalysis, ModuleAnalysisError> {
    let context = cache.context.as_ref().expect("editor analysis context");
    analyze_graph(
        graph,
        true,
        context,
        Some((revisions, &mut cache.modules, &mut cache.misses)),
    )
}

fn analyze_graph(
    graph: &ModuleGraph,
    collect_warnings: bool,
    context: &AnalysisContext,
    mut cache: Option<(&[u64], &mut HashMap<u64, SemanticAnalysis>, &mut usize)>,
) -> Result<ModuleAnalysis, ModuleAnalysisError> {
    let mut models = Vec::with_capacity(graph.modules.len());
    let mut warnings = Vec::new();
    for module in &graph.modules {
        if module.id != graph.root
            && let Some(Item::Import { span, .. }) = module.program.items.iter().find(|item| {
                matches!(item, Item::Import { path, .. } if path == &["HOST".to_string(), "Main".to_string()])
            })
        {
            return Err(ModuleAnalysisError {
                module: module.id,
                diagnostic: Box::new(error(DiagId::HOST_IMPORT_SCOPE,
                    "only the executable module may import HOST.Main",
                    *span,
                )),
            });
        }
        if module.id != graph.root
            && let Some(Item::Declaration { span, .. }) = module.program.items.iter().find(|item| {
                matches!(item, Item::Declaration { kind: DeclarationKind::Function, name, .. } if name == "Start")
            })
        {
            return Err(ModuleAnalysisError {
                module: module.id,
                diagnostic: Box::new(error(DiagId::IMPORTED_START,
                    "an imported module must not declare Start",
                    *span,
                )),
            });
        }
        let cached = cache
            .as_ref()
            .and_then(|(revisions, modules, _)| modules.get(&revisions[module.id.0 as usize]));
        let analysis = if let Some(analysis) = cached {
            analysis.clone()
        } else {
            let analysis = analyze_with_modules_mode(
                &module.program,
                Some(module.id),
                Arc::clone(&context.exports),
                module_imports(module),
                module_analysis::export_selectors(module),
                Arc::clone(&context.imported_types),
                &context.imported_class_model,
                Arc::clone(&context.module_constants),
                context.standard.keys().copied().collect(),
                context.capabilities.clone(),
                Arc::clone(&context.typed),
                Arc::clone(&context.native),
                module.id == graph.root,
                module.binding.is_some(),
                module.binding.is_some(),
                collect_warnings,
            )
            .map_err(|diagnostic| ModuleAnalysisError {
                module: module.id,
                diagnostic: Box::new(diagnostic),
            })?;
            if let Some((revisions, modules, misses)) = cache.as_mut() {
                modules.insert(revisions[module.id.0 as usize], analysis.clone());
                **misses += 1;
            }
            analysis
        };
        let mut model = analysis.model;
        attach_standard_library_modules(&mut model, graph);
        models.push(model);
        if collect_warnings {
            warnings.extend(
                crate::use_version::check_source(&module.source)
                    .into_iter()
                    .map(|diagnostic| ModuleAnalysisError {
                        module: module.id,
                        diagnostic: Box::new(diagnostic),
                    }),
            );
            warnings.extend(
                analysis
                    .warnings
                    .into_iter()
                    .map(|diagnostic| ModuleAnalysisError {
                        module: module.id,
                        diagnostic: Box::new(diagnostic),
                    }),
            );
        }
    }
    Ok(ModuleAnalysis { models, warnings })
}

/// The `HOST` capabilities each library served by its descriptor writes
/// through (`uses`), by the module name a program imports. Known before a
/// module is analyzed, so its import warnings see them.
fn library_capabilities(graph: &ModuleGraph) -> HashMap<String, Vec<String>> {
    graph
        .modules
        .iter()
        .filter_map(|loaded| {
            let table = loaded.binding.as_ref()?;
            let name = loaded.path.file_stem()?.to_str()?;
            Some((name.to_owned(), table.uses.clone()))
        })
        .collect()
}

fn attach_standard_library_modules(model: &mut SemanticModel, graph: &ModuleGraph) {
    for loaded in &graph.modules {
        let Some(table) = loaded.binding.as_ref() else {
            continue;
        };
        model
            .counted_library_classes
            .extend(table.handles.keys().map(|class| (loaded.id, class.clone())));
    }
}

#[path = "semantic/module_analysis.rs"]
mod module_analysis;
#[path = "semantic/unused_warnings.rs"]
mod unused_warnings;
pub(crate) use module_analysis::*;
#[path = "semantic/assignment_targets.rs"]
mod assignment_targets;
#[path = "semantic/calls.rs"]
mod calls;
#[path = "semantic/expression_typing.rs"]
mod expression_typing;
#[path = "semantic/expressions.rs"]
mod expressions;
#[path = "semantic/field_initialization.rs"]
mod field_initialization;
#[path = "semantic/globals.rs"]
mod globals;
#[path = "semantic/hierarchy.rs"]
mod hierarchy;
#[path = "semantic/layouts.rs"]
mod layouts;
#[path = "semantic/member_types.rs"]
mod member_types;
#[path = "semantic/member_visibility.rs"]
mod member_visibility;
pub(crate) use member_visibility::MemberVisibility;
mod alternative_literals;
#[path = "semantic/narrowing.rs"]
mod narrowing;
#[path = "semantic/recording.rs"]
mod recording;
#[path = "semantic/statements.rs"]
mod statements;
#[path = "semantic/symbols.rs"]
mod symbols;
#[path = "semantic/type_references.rs"]
mod type_references;
#[path = "semantic/typed_literals.rs"]
mod typed_literals;
use expression_typing::ExpressionTyping;
#[path = "semantic/destructuring.rs"]
mod destructuring;
#[path = "semantic/float_literal.rs"]
mod float_literal;
#[path = "semantic/literal_settle.rs"]
mod literal_settle;
use float_literal::{
    check_float_literal, float_literal_leaf, float32_destination, float32_operand_literal,
};
#[path = "semantic/host_defaults.rs"]
mod host_defaults;
#[allow(clippy::wildcard_imports)]
use type_references::*;
pub(crate) use type_references::{declaration_type, function_type, type_from_reference};
#[path = "semantic/type_names.rs"]
mod type_names;
pub(crate) use type_names::*;

/// The typed members (`ABS_INT64`) each library module's descriptor serves,
/// with their parameter counts, by module: the forms a polymorphic call may
/// be served by.
fn typed_members(graph: &ModuleGraph) -> HashMap<ModuleId, HashMap<String, usize>> {
    graph
        .modules
        .iter()
        .filter_map(|loaded| {
            let table = loaded.binding.as_ref()?;
            let members = table
                .members
                .iter()
                .filter(|(name, _)| bn_types::typed_member_public_name(name).is_some())
                .filter_map(|(name, binding)| match binding {
                    bn_ir::binding::MemberBinding::Native(native) => {
                        Some((name.clone(), native.parameters.len()))
                    }
                    bn_ir::binding::MemberBinding::Body => {
                        loaded.program.items.iter().find_map(|item| match item {
                            Item::Declaration {
                                kind: DeclarationKind::Function,
                                name: fn_name,
                                signature: Some(sig),
                                ..
                            } if fn_name == name => Some((name.clone(), sig.parameters.len())),
                            _ => None,
                        })
                    }
                })
                .collect::<HashMap<_, _>>();
            (!members.is_empty()).then_some((loaded.id, members))
        })
        .collect()
}

/// The members of each library module that its native provider serves.
fn native_members(graph: &ModuleGraph) -> HashMap<ModuleId, HashSet<String>> {
    graph
        .modules
        .iter()
        .filter_map(|loaded| {
            let native = loaded
                .binding
                .as_ref()?
                .members
                .iter()
                .filter(|(_, binding)| matches!(binding, bn_ir::binding::MemberBinding::Native(_)))
                .map(|(name, _)| name.clone())
                .collect();
            Some((loaded.id, native))
        })
        .collect()
}

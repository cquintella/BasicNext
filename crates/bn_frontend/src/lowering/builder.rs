// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

#[allow(clippy::wildcard_imports)]
use super::*;

#[path = "builder/builder_state.rs"]
mod builder_state;
#[path = "builder/construction.rs"]
pub(super) mod construction;
#[path = "builder/destructuring.rs"]
mod destructuring;
#[path = "builder/expression_lowering.rs"]
mod expression_lowering;
#[path = "builder/expressions.rs"]
mod expressions;
#[path = "builder/kept_operands.rs"]
mod kept_operands;
#[path = "builder/ownership.rs"]
pub(crate) mod ownership;
#[path = "builder/places.rs"]
mod places;
#[path = "builder/statements.rs"]
mod statements;
#[path = "builder/tested_names.rs"]
mod tested_names;
#[path = "builder/typed_call.rs"]
mod typed_call;

use crate::lowering::program_lowering::INIT_RUNS_CODE;
pub(super) use expression_lowering::ExpressionLowering;

impl<'a> Builder<'a> {
    fn emitted_member_owner(&self, owner: String) -> String {
        let qualified = qualified_class_name(&self.prefix, &owner);
        if self.methods.owns(&qualified) {
            qualified
        } else {
            owner
        }
    }

    fn resolved_member_owner(&self, expression: &Expression) -> String {
        let target = self
            .model
            .expression(expression.id)
            .and_then(|resolved| resolved.member_target.as_ref());
        let owner = target
            .and_then(|target| {
                target.owner.as_ref().map(|owner| {
                    target.module.map_or_else(
                        || owner.clone(),
                        |module| format!("#{}.{}", module.0, owner),
                    )
                })
            })
            .unwrap_or_default();
        self.emitted_member_owner(owner)
    }

    pub(super) fn new(
        model: &'a SemanticModel,
        methods: &'a MethodIndex,
        prefix: &str,
        module_id: FrontendModuleId,
    ) -> Self {
        Self {
            model,
            methods,
            prefix: prefix.into(),
            module_id,
            blocks: vec![OpenBlock {
                instructions: Vec::new(),
                terminator: None,
            }],
            current: BlockId(0),
            next_value: 0,
            loops: Vec::new(),
            receiver: None,
            in_destructor: false,
            destructor_exit: None,
            derived_fields: None,
            building: None,
            scopes: Vec::new(),
            tested: Vec::new(),
            tested_symbols: HashSet::new(),
            session_owned_scope: false,
            owned: Vec::new(),
            held: Vec::new(),
            checks_releases: true,
            value_types: HashMap::new(),
            weak_locals: HashSet::new(),
            parameters: HashSet::new(),
            function_names: HashMap::new(),
            symbol_names: HashMap::new(),
            jumps: HashMap::new(),
            next_hidden_local: u32::MAX - 1,
        }
    }

    pub(super) fn emit_void_call(&mut self, name: &str, arguments: Vec<ValueId>, span: Span) {
        if !self.methods.contains(name) {
            return;
        }
        let unused = self.value();
        let callee = self.function_constant(name, span);
        self.emit(Instruction::Call {
            destination: unused,
            callee,
            arguments,
            ty: Type::Named("VOID".into()),
            span,
        });
    }

    pub(super) fn emit_super_construction(
        &mut self,
        base: &str,
        receiver: ValueId,
        constructor_arguments: Vec<ValueId>,
        span: Span,
    ) {
        // A constructor runs its own class's field initializers first, so the
        // base's `$fields` runs here only when the base has no constructor:
        // each field is initialized once.
        let constructor = class_method_name(&self.prefix, base, "CONSTRUCTOR");
        if self.methods.contains(&constructor) {
            let mut arguments = vec![receiver];
            arguments.extend(constructor_arguments);
            self.emit_void_call(&constructor, arguments, span);
        } else {
            self.emit_void_call(
                &class_method_name(&self.prefix, base, "$fields"),
                vec![receiver],
                span,
            );
        }
    }

    pub(super) fn emit_derived_fields(&mut self, receiver: ValueId, span: Span) {
        if let Some(fields) = self.derived_fields.take() {
            self.emit_void_call(&fields, vec![receiver], span);
            self.run_as_base(receiver, span);
        }
    }

    pub(super) fn integer_one(&mut self, ty: Type, span: Span) -> ValueId {
        let destination = self.value();
        self.emit(Instruction::Constant {
            destination,
            value: Constant::Integer("1".into()),
            ty,
            span,
        });
        destination
    }

    /// The value of each dimension of `type_ref` that is an expression, in
    /// order: evaluated once, when the declaration runs.
    pub(super) fn computed_dimensions(
        &mut self,
        type_ref: &TypeReference,
    ) -> Result<Vec<ValueId>, Diagnostic> {
        let atom = type_ref.alternatives.first();
        atom.iter()
            .flat_map(|atom| &atom.dimensions)
            .filter_map(|dimension| match dimension {
                crate::ast::VectorDimension::Literal { .. } => None,
                crate::ast::VectorDimension::Expression(expression) => {
                    Some(self.expression(expression))
                }
            })
            .collect()
    }

    /// The copy of `value` that a local of the computed type `ty` keeps, whose
    /// dimensions are those declared: the literal ones of `ty` and `computed`.
    pub(super) fn declared_copy(
        &mut self,
        value: ValueId,
        ty: &Type,
        computed: &[ValueId],
        span: Span,
    ) -> ValueId {
        let Type::Vector { dimensions, .. } = ty else {
            return value;
        };
        let mut computed = computed.iter().copied();
        let mut declared = Vec::with_capacity(dimensions.len());
        for dimension in dimensions {
            declared.push(if *dimension == bn_types::RUNTIME_DIMENSION {
                let Some(value) = computed.next() else {
                    return value;
                };
                value
            } else {
                let literal = self.value();
                self.emit(Instruction::Constant {
                    destination: literal,
                    value: Constant::Integer(dimension.to_string()),
                    ty: Type::Integer(crate::types::IntegerType::Int32),
                    span,
                });
                literal
            });
        }
        self.emit(Instruction::CheckDimensions {
            vector: value,
            dimensions: declared.into(),
            span,
        });
        let stored = self.owned_value(value, span);
        let copy = self.value();
        self.emit(Instruction::Copy {
            destination: copy,
            source: stored,
            ty: ty.clone(),
            span,
        });
        copy
    }

    pub(super) fn default_value(
        &mut self,
        ty: Type,
        type_ref: &TypeReference,
        computed: &[ValueId],
        span: Span,
    ) -> Result<ValueId, Diagnostic> {
        if matches!(ty, Type::Pointer { .. } | Type::Function { .. }) {
            return Err(ir_error(
                "pointer and function bindings require an initializer",
                span,
            ));
        }
        if let Some(name) = self.struct_default_name(&ty) {
            let destination = self.value();
            let callee = self.function_constant(&name, span);
            self.emit(Instruction::Call {
                destination,
                callee,
                arguments: Vec::new(),
                ty,
                span,
            });
            return Ok(destination);
        }
        let mut dimensions = Vec::new();
        if let Some(atom) = type_ref.alternatives.first() {
            for dimension in &atom.dimensions {
                if let crate::ast::VectorDimension::Literal { value, .. } = dimension {
                    dimensions.push(
                        usize::try_from(*value)
                            .map_err(|_| ir_error("invalid vector dimension", span))?,
                    );
                }
            }
        }
        let dynamic_dimensions = computed.to_vec();
        let destination = self.value();
        // Each `STRUCT` element runs its own default, which may `STOP`.
        let runs_defaults = matches!(&ty, Type::Vector { element, .. }
            if self.struct_default_name(element).is_some());
        self.emit(Instruction::Default {
            destination,
            ty,
            dimensions: dimensions.into(),
            dynamic_dimensions: dynamic_dimensions.into(),
            span,
        });
        if runs_defaults {
            self.stop_check(span);
        }
        Ok(destination)
    }

    pub(super) fn ensure_class(&mut self, class: &str, span: Span) {
        self.emit(Instruction::EnsureClass {
            class: class.into(),
            span,
        });
        // Its initializers run here, and one may stop.
        if self.methods.contains(&format!("{class}{INIT_RUNS_CODE}")) {
            self.stop_check(span);
        }
    }

    pub(super) fn load(&mut self, symbol: SymbolId, ty: Type, span: Span) -> ValueId {
        let destination = self.value();
        self.emit(Instruction::Load {
            destination,
            symbol,
            ty,
            span,
        });
        destination
    }

    /// True when `expression` names a parameter or a local binding, which hides
    /// a `CONST` or `FUNCTION` of the module that has the same name.
    pub(super) fn names_local(&self, expression: &Expression) -> bool {
        self.model
            .expression(expression.id)
            .and_then(|resolved| resolved.symbol_id)
            .and_then(|id| self.model.symbols.iter().find(|symbol| symbol.id == id))
            .is_some_and(|symbol| !symbol.module_level)
    }

    pub(super) fn expression_symbol(
        &mut self,
        expression: &Expression,
    ) -> Result<SymbolId, Diagnostic> {
        let sym_id = self
            .model
            .expression(expression.id)
            .and_then(|expression| expression.symbol_id)
            .ok_or_else(|| ir_error("expression has no resolved SymbolId", expression.span))?;
        let symbol_id = super::ir_symbol_id(sym_id);
        if let Some(sym) = self.model.symbols.iter().find(|s| s.id == sym_id) {
            self.symbol_names.insert(symbol_id, sym.name.clone());
        }
        Ok(symbol_id)
    }

    #[allow(clippy::too_many_lines)] // Keeps binding, record-path, and static stores explicit.
    /// The class that declares the `STATIC` member `member`, read from the class
    /// name `object_type`: an ancestor when the member is inherited.
    pub(super) fn static_class(&self, member: &Expression, object_type: &Type) -> String {
        let target = self
            .model
            .expression(member.id)
            .and_then(|resolved| resolved.member_target.as_ref());
        match (object_type, target) {
            (Type::TypeName(_), Some(target)) if let Some(owner) = target.owner.as_deref() => {
                if owner.starts_with('#') || !is_user_class_name(owner) {
                    owner.to_owned()
                } else {
                    format!("{}{owner}", self.prefix)
                }
            }
            (Type::ImportedTypeName { .. }, Some(target))
                if let (Some(module), Some(owner)) = (target.module, target.owner.as_deref()) =>
            {
                format!("#{}.{owner}", module.0)
            }
            _ => static_class_name(object_type, &self.prefix),
        }
    }

    pub(super) fn assignment_place(
        &mut self,
        expression: &Expression,
        runs_code: bool,
    ) -> Result<AssignPlace, Diagnostic> {
        let (current, index_nodes) = places::peel_indices(expression);
        match &current.kind {
            ExpressionKind::Name { .. } => Ok(AssignPlace::Binding {
                symbol: self.expression_symbol(current)?,
                indices: self.indices(&index_nodes)?,
            }),
            ExpressionKind::Member { object, name } => {
                let mut path = vec![name.clone()];
                let mut base = object.as_ref();
                // Code that runs before the store can replace an object on the
                // way: the place is in the object the target named.
                let by_object = runs_code && self.passes_object(object);
                while let ExpressionKind::Member {
                    object: nested,
                    name: nested_name,
                } = &base.kind
                {
                    path.push(nested_name.clone());
                    base = nested;
                }
                path.reverse();
                // `G.node.text`, with an object in the `STATIC` field `node`, is a
                // member of that object, not a `STATIC` field.
                let below_static = is_namespace_type(&expression_type(self.model, base)?)
                    && !is_namespace_type(&expression_type(self.model, object)?);
                if let ExpressionKind::Name { .. } = &base.kind
                    && !below_static
                    && !by_object
                {
                    let indices = self.indices(&index_nodes)?;
                    let object_type = expression_type(self.model, base)?;
                    if is_namespace_type(&object_type) {
                        let class =
                            self.static_class(current, &expression_type(self.model, object)?);
                        let field = path.last().cloned().unwrap_or_default();
                        return if indices.is_empty() {
                            Ok(AssignPlace::Static { class, field })
                        } else {
                            Ok(AssignPlace::StaticIndex {
                                class,
                                field,
                                indices,
                            })
                        };
                    }
                    let symbol = self.expression_symbol(base)?;
                    let root_owner = record_owner(&object_type, &self.prefix).ok_or_else(|| {
                        ir_error("nested field path root is not a record type", base.span)
                    })?;
                    return if indices.is_empty() {
                        Ok(AssignPlace::Field {
                            symbol,
                            root_owner,
                            path,
                        })
                    } else {
                        Ok(AssignPlace::FieldIndex {
                            symbol,
                            root_owner,
                            path,
                            indices,
                        })
                    };
                }
                if !index_nodes.is_empty() {
                    let mut holder = self.expression(object)?;
                    if self.indices_run_code(&index_nodes) {
                        holder = self.keep(holder, object.span);
                    }
                    return Ok(AssignPlace::MemberIndex {
                        object: holder,
                        name: name.clone(),
                        owner: self.resolved_member_owner(current),
                        indices: self.indices(&index_nodes)?,
                    });
                }
                let object_type = expression_type(self.model, object)?;
                if is_namespace_type(&object_type) {
                    let class = self.static_class(current, &object_type);
                    Ok(AssignPlace::Static {
                        class,
                        field: name.clone(),
                    })
                } else {
                    Ok(AssignPlace::Member {
                        object: self.expression(object)?,
                        name: name.clone(),
                        owner: self.resolved_member_owner(current),
                    })
                }
            }
            _ => Err(ir_error(
                "assignment target is not a binding, index, or member",
                expression.span,
            )),
        }
    }

    pub(super) fn struct_default_name(&self, ty: &Type) -> Option<String> {
        let name = match ty {
            Type::Named(name) => format!("{}{name}.$default", self.prefix),
            Type::ImportedNamed { module, name } => format!("#{}.{name}.$default", module.0),
            _ => return None,
        };
        self.methods.contains(&name).then_some(name)
    }

    pub(super) fn call_operands(
        &mut self,
        callee: &Expression,
        arguments: &[Expression],
    ) -> Result<(ValueId, Vec<ValueId>), Diagnostic> {
        if let ExpressionKind::Name { name } = &callee.kind
            && matches!(
                name.as_str(),
                "ASC" | "CHAR" | "VAL" | bn_ir::names::REQUIRE_LIVE
            )
        {
            let values = self.operands(arguments, false)?;
            let function = if name == bn_ir::names::REQUIRE_LIVE {
                let destination = self.value();
                self.emit(Instruction::Constant {
                    destination,
                    value: Constant::Function(name.clone()),
                    ty: bn_ir::names::require_live_signature(),
                    span: callee.span,
                });
                destination
            } else {
                self.function_constant(name, callee.span)
            };
            return Ok((function, values));
        }
        if let Some(typed) = self.model.typed_calls.get(&callee.span).cloned() {
            return self.typed_call_operands(&typed, arguments, callee.span);
        }
        if let ExpressionKind::Member { object, name } = &callee.kind {
            if matches!(object.kind, ExpressionKind::Super) {
                let owner = self
                    .model
                    .expression(callee.id)
                    .and_then(|resolved| resolved.member_target.as_ref())
                    .and_then(|target| target.owner.clone())
                    .ok_or_else(|| {
                        ir_error("SUPER member has no resolved base class", callee.span)
                    })?;
                let (receiver, receiver_type) = self
                    .receiver
                    .clone()
                    .ok_or_else(|| ir_error("SUPER member has no receiver", callee.span))?;
                let receiver = self.load(receiver, receiver_type, callee.span);
                let mut values = vec![receiver];
                values.extend(self.operands(arguments, true)?);
                let owner = qualified_class_name(&self.prefix, &owner);
                return Ok((
                    self.function_constant(&format!("@super:{owner}.{name}"), callee.span),
                    values,
                ));
            }
            let object_type = expression_type(self.model, object)?;
            let member_type = expression_type(self.model, callee)?;
            let field_owner = self.resolved_member_owner(callee);
            if matches!(member_type, Type::Function { .. })
                && !is_namespace_type(&object_type)
                && !self.methods.is_field(&field_owner, name)
            {
                let receiver = self.operand(object, &[], true)?;
                let target = self
                    .model
                    .expression(callee.id)
                    .and_then(|resolved| resolved.member_target.as_ref());
                let qualified = if let Type::ImportedNamed {
                    module,
                    name: class,
                } = &object_type
                {
                    let (decl_module, decl_class) = target
                        .and_then(|target| target.module.zip(target.owner.as_deref()))
                        .unwrap_or((*module, class.as_str()));
                    format!("#{}.{decl_class}.{name}", decl_module.0)
                } else {
                    let owner = target
                        .and_then(|target| target.owner.clone())
                        .unwrap_or_else(|| display_type(&object_type));
                    if is_host_or_builtin_owner(&owner) {
                        format!("{owner}.{name}")
                    } else {
                        format!("{}.{name}", qualified_class_name(&self.prefix, &owner))
                    }
                };
                let callee = self.function_constant(&qualified, callee.span);
                let mut values = vec![receiver];
                values.extend(self.operands(arguments, true)?);
                return Ok((callee, values));
            }
        }
        let runs_code = !self.is_plain_call(callee, arguments);
        let callee = self.expression(callee)?;
        let values = self.operands(arguments, runs_code)?;
        Ok((callee, values))
    }

    pub(super) fn allocate(
        &mut self,
        type_name: &str,
        arguments: &[Expression],
        ty: Type,
        span: Span,
    ) -> Result<ValueId, Diagnostic> {
        let arguments = self.operands(arguments, true)?;
        let destination = self.value();
        let class = class_ir_name(&ty, type_name, &self.prefix);
        if type_name != "Error" && !is_numeric_type_name(type_name) {
            self.ensure_class(&class, span);
        }
        self.emit(Instruction::Allocate {
            destination,
            type_name: class.clone(),
            arguments: arguments.clone().into(),
            ty,
            span,
        });
        let constructor = format!("{class}.CONSTRUCTOR");
        if self.methods.contains(&constructor) {
            let callee = self.function_constant(&constructor, span);
            let mut constructor_arguments = vec![destination];
            constructor_arguments.extend(arguments);
            let unused = self.value();
            self.emit(Instruction::Call {
                destination: unused,
                callee,
                arguments: constructor_arguments,
                ty: Type::Named("VOID".into()),
                span,
            });
        } else {
            let fields = format!("{class}.$fields");
            if self.methods.contains(&fields) {
                let callee = self.function_constant(&fields, span);
                let unused = self.value();
                self.emit(Instruction::Call {
                    destination: unused,
                    callee,
                    arguments: vec![destination],
                    ty: Type::Named("VOID".into()),
                    span,
                });
            }
        }
        Ok(destination)
    }
}

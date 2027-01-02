// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

use std::sync::atomic::{AtomicU64, Ordering};

use crate::source::Span;

/// The identity of one expression node: the key semantic analysis records
/// its type under and lowering reads it back with. A span is not an
/// identity: a desugared node (the read of a compound assignment) shares its
/// source text with another node. Ids come from one process-wide counter, so
/// the nodes of separate parses analysed together (imported modules, session
/// turns, cached ASTs) never share one; a `u64` never wraps in practice.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub struct ExprId(u64);

impl ExprId {
    /// The id of a node moved out of the tree while it is dropped; it is
    /// never analysed or looked up.
    const DETACHED: Self = Self(0);

    /// A new id, distinct from every id handed out before in this process.
    #[must_use]
    pub fn fresh() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Self(NEXT.fetch_add(1, Ordering::Relaxed))
    }
}

#[derive(Debug)]
pub struct Program {
    pub source_name: Option<String>,
    pub items: Vec<Item>,
}

#[allow(clippy::large_enum_variant)] // Syntax nodes stay direct while the AST is internal.
#[derive(Debug)]
pub enum Item {
    Import {
        /// `EXPORT IMPORT` (E3): the alias is an export of this module.
        exported: bool,
        path: Vec<String>,
        alias: String,
        span: Span,
    },
    Constant {
        exported: bool,
        name: String,
        type_ref: TypeReference,
        initializer: Expression,
        span: Span,
    },
    Declaration {
        exported: bool,
        bodyless: bool,
        kind: DeclarationKind,
        name: String,
        base_class: Option<TypeReference>,
        interfaces: Vec<String>,
        signature: Option<FunctionSignature>,
        statements: Vec<Statement>,
        span: Span,
    },
}

#[derive(Debug)]
pub struct FunctionSignature {
    pub parameters: Vec<Parameter>,
    pub return_type: TypeReference,
    pub span: Span,
}

#[derive(Debug)]
pub struct Parameter {
    pub name: String,
    pub type_ref: TypeReference,
    pub span: Span,
}

#[allow(clippy::large_enum_variant)] // Syntax nodes stay direct while the AST is internal.
#[derive(Debug)]
pub enum Statement {
    If {
        branches: Vec<IfBranch>,
        otherwise: Option<Block>,
        span: Span,
    },
    While {
        condition: Expression,
        body: Block,
        span: Span,
    },
    Repeat {
        body: Block,
        condition: Expression,
        span: Span,
    },
    For {
        header: ForHeader,
        body: Block,
        span: Span,
    },
    Binding {
        constant: bool,
        visibility: Option<Visibility>,
        is_static: bool,
        name: String,
        additional_names: Vec<String>,
        additional_name_spans: Vec<Span>,
        type_ref: TypeReference,
        initialized: bool,
        initializer: Option<Expression>,
        additional_initializers: Vec<Expression>,
        /// An interactive session writes this binding (ide-tooling.md,
        /// "Interactive sessions"), with a type a program may not write, a
        /// vector without a length. Without an initializer it holds the value
        /// of an earlier turn and lowers to no store; with one it is the value
        /// of the turn's expression.
        supplied: bool,
        span: Span,
    },
    /// `LET [name AS type, ...] = source` (0.6.5). Lowering turns it into
    /// ordinary bindings; the backends never see this node.
    Destructuring {
        bindings: Vec<DestructuringBinding>,
        source: Expression,
        span: Span,
    },
    Assignment {
        target: Expression,
        operator: String,
        value: Expression,
        span: Span,
    },
    Return {
        value: Option<Expression>,
        span: Span,
    },
    /// `PRINT` (standard output) or `EPRINT` (standard error).
    Print {
        values: Vec<Expression>,
        stream: bn_ir::OutputStream,
        span: Span,
    },
    Input {
        prompt: Option<Box<Expression>>,
        target: Expression,
        span: Span,
    },
    ClearScreen {
        console: Expression,
        span: Span,
    },
    Beep {
        console: Expression,
        span: Span,
    },
    Release {
        value: Expression,
        span: Span,
    },
    Stop {
        code: Expression,
        span: Span,
    },
    Control {
        kind: String,
        target: String,
        span: Span,
    },
    Call {
        expression: Expression,
        span: Span,
    },
    MemberFunction {
        name: String,
        visibility: Option<Visibility>,
        is_static: bool,
        /// `OVERRIDE` marker (0.5.2 O2): the method replaces an inherited one.
        is_override: bool,
        parameters: Vec<Parameter>,
        signature: Option<FunctionSignature>,
        body: Option<Block>,
        span: Span,
    },
}

/// One name in a destructuring `LET`. `type_ref` is absent when the binding
/// takes the type of the value it receives.
#[derive(Debug)]
pub struct DestructuringBinding {
    pub name: String,
    pub type_ref: Option<TypeReference>,
    pub span: Span,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Visibility {
    Public,
    Private,
    Protected,
}

#[allow(clippy::large_enum_variant)] // Counted and foreach headers have distinct grammar data.
#[derive(Debug)]
pub enum ForHeader {
    Counted {
        variable: String,
        /// Absent `AS` means `INTEGER` (C10).
        type_ref: Option<TypeReference>,
        variable_span: Span,
        start: Expression,
        end: Expression,
        step: Option<Expression>,
    },
    Each {
        variable: String,
        /// Absent `AS` means the element type (C11).
        type_ref: Option<TypeReference>,
        variable_span: Span,
        iterable: Expression,
    },
}

impl ForHeader {
    /// The span that identifies the loop variable: its type when one is
    /// written, its name otherwise.
    #[must_use]
    pub fn binding_span(&self) -> Span {
        let (Self::Counted {
            type_ref,
            variable_span,
            ..
        }
        | Self::Each {
            type_ref,
            variable_span,
            ..
        }) = self;
        type_ref
            .as_ref()
            .map_or(*variable_span, |type_ref| type_ref.span)
    }
}

#[derive(Debug)]
pub struct IfBranch {
    pub condition: Expression,
    pub body: Block,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub struct TypeReference {
    pub alternatives: Vec<TypeAtom>,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub struct TypeAtom {
    pub name: String,
    pub parts: Vec<String>,
    pub dimensions: Vec<VectorDimension>,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub enum VectorDimension {
    Literal { value: u32, span: Span },
    Expression(Expression),
}

#[derive(Debug)]
pub struct Block {
    pub statements: Vec<Statement>,
    pub span: Span,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DeclarationKind {
    Function,
    Class,
    Struct,
    Interface,
}

#[derive(Clone, Debug)]
pub struct Expression {
    pub kind: ExpressionKind,
    pub span: Span,
    pub id: ExprId,
}

impl Expression {
    /// A new node with a fresh [`ExprId`].
    #[must_use]
    pub fn new(kind: ExpressionKind, span: Span) -> Self {
        Self {
            kind,
            span,
            id: ExprId::fresh(),
        }
    }
}

#[derive(Clone, Debug)]
pub enum ExpressionKind {
    Literal(Literal),
    Name {
        name: String,
    },
    Super,
    Input {
        prompt: Option<Box<Expression>>,
    },
    HostCapability {
        name: String,
    },
    Length {
        operand: Box<Expression>,
    },
    SizeOf {
        operand: Box<Expression>,
    },
    TypeTest {
        type_ref: TypeReference,
        /// `AS name` after the type.
        name: Option<TestedName>,
    },
    Vector {
        values: Vec<Expression>,
    },
    New {
        type_name: String,
        arguments: Vec<Expression>,
    },
    Unary {
        operator: String,
        operand: Box<Expression>,
    },
    Binary {
        operator: String,
        left: Box<Expression>,
        right: Box<Expression>,
    },
    Call {
        callee: Box<Expression>,
        arguments: Vec<Expression>,
    },
    AsyncCoreSubmit {
        target: Box<Expression>,
        arguments: Vec<Expression>,
    },
    /// `AWAIT(handle, timeoutMs)`; `ticket.Wait(timeoutMs)` is a call.
    Await {
        handle: Box<Expression>,
        timeout: Box<Expression>,
    },
    Member {
        object: Box<Expression>,
        name: String,
    },
    Index {
        object: Box<Expression>,
        index: Box<Expression>,
    },
    Cast {
        value: Box<Expression>,
        type_ref: TypeReference,
    },
    /// `++t` / `--t` (prefix, yields the new value) and `t++` / `t--`
    /// (postfix, yields the old value); `delta` is `+1` or `-1` (0.6.1 S1').
    Increment {
        target: Box<Expression>,
        delta: i8,
        prefix: bool,
    },
}

#[derive(Clone, Debug)]
pub enum Literal {
    Integer(String),
    Float(String),
    String(String),
    TypeName(String),
    Special(String),
    Boolean(bool),
    Null,
    NotAvailable,
    EndOfFile,
}

/// The binary operator of a compound assignment operator (`PlusAssign` is
/// `Plus`), or `None` for a plain `=` or an unknown spelling.
#[must_use]
pub fn compound_binary_operator(operator: &str) -> Option<&'static str> {
    match operator {
        "PlusAssign" => Some("Plus"),
        "MinusAssign" => Some("Minus"),
        "StarAssign" => Some("Star"),
        "SlashAssign" => Some("Slash"),
        "PercentAssign" => Some("Percent"),
        "PowerAssign" => Some("Power"),
        _ => None,
    }
}

impl Statement {
    /// The names this statement binds in the block it is in, in order.
    #[must_use]
    pub fn bound_names(&self) -> Vec<&str> {
        match self {
            Self::Binding {
                name,
                additional_names,
                ..
            } => std::iter::once(name)
                .chain(additional_names)
                .map(String::as_str)
                .collect(),
            Self::Destructuring { bindings, .. } => bindings
                .iter()
                .map(|binding| binding.name.as_str())
                .collect(),
            _ => Vec::new(),
        }
    }

    /// `target op= value` is `target = target op value` (0.7.md, "Compound
    /// assignment"), so analysis applies the one rule of `=`. The statement
    /// keeps the compound `operator` because lowering still evaluates the
    /// place once and first. The left operand of the binary reads the place;
    /// it is its own node (its own [`ExprId`]), so the type the analyzer gives
    /// that read (possibly narrowed) never overwrites the target's.
    #[must_use]
    pub fn assignment(target: Expression, operator: String, value: Expression, span: Span) -> Self {
        let Some(binary_operator) = compound_binary_operator(&operator) else {
            return Self::Assignment {
                target,
                operator,
                value,
                span,
            };
        };
        let read = Expression::new(target.kind.clone(), target.span);
        let binary = Expression {
            id: ExprId::fresh(),
            span: Span::new(target.span.start(), value.span.end()),
            kind: ExpressionKind::Binary {
                operator: binary_operator.into(),
                left: Box::new(read),
                right: Box::new(value),
            },
        };
        Self::Assignment {
            target,
            operator,
            value: binary,
            span,
        }
    }
}

/// The local `IS T AS name` declares.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TestedName {
    pub name: String,
    pub span: Span,
}

/// A chain of binary or unary operators is as deep as it is long: the
/// derived drop would recurse once per term and overflow the stack on a long
/// chain. This drop moves the operands of each operator node out onto a
/// heap list first, so every node is dropped with no operator child left.
/// Other nodes nest only as deep as the parser's nesting limit allows.
impl Drop for Expression {
    fn drop(&mut self) {
        let mut pending = Vec::new();
        take_operands(&mut self.kind, &mut pending);
        while let Some(mut expression) = pending.pop() {
            take_operands(&mut expression.kind, &mut pending);
        }
    }
}

fn take_operands(kind: &mut ExpressionKind, pending: &mut Vec<Expression>) {
    match kind {
        ExpressionKind::Input { prompt: Some(expr) } => pending.push(take_operand(expr)),
        ExpressionKind::Length { operand }
        | ExpressionKind::SizeOf { operand }
        | ExpressionKind::Unary { operand, .. } => pending.push(take_operand(operand)),
        ExpressionKind::Member { object, .. } => pending.push(take_operand(object)),
        ExpressionKind::Increment { target, .. } => pending.push(take_operand(target)),
        ExpressionKind::Binary { left, right, .. } => {
            pending.push(take_operand(left));
            pending.push(take_operand(right));
        }
        ExpressionKind::Index { object, index } => {
            pending.push(take_operand(object));
            pending.push(take_operand(index));
        }
        ExpressionKind::Call { callee, arguments } => {
            pending.push(take_operand(callee));
            pending.append(arguments);
        }
        ExpressionKind::AsyncCoreSubmit { target, arguments } => {
            pending.push(take_operand(target));
            pending.append(arguments);
        }
        ExpressionKind::Await { handle, timeout } => {
            pending.push(take_operand(handle));
            pending.push(take_operand(timeout));
        }
        ExpressionKind::Vector { values } => pending.append(values),
        ExpressionKind::New { arguments, .. } => pending.append(arguments),
        ExpressionKind::Cast { value, type_ref } => {
            pending.push(take_operand(value));
            take_type_ref_expressions(type_ref, pending);
        }
        ExpressionKind::TypeTest { type_ref, .. } => take_type_ref_expressions(type_ref, pending),
        ExpressionKind::Literal(_)
        | ExpressionKind::Name { .. }
        | ExpressionKind::Super
        | ExpressionKind::Input { prompt: None }
        | ExpressionKind::HostCapability { .. } => {}
    }
}

fn take_type_ref_expressions(type_ref: &mut TypeReference, pending: &mut Vec<Expression>) {
    for atom in &mut type_ref.alternatives {
        for dim in &mut atom.dimensions {
            if let VectorDimension::Expression(expr) = dim {
                pending.push(take_operand(expr));
            }
        }
    }
}

/// Moves the operand out, leaving a leaf (`SUPER`, no children) in its place.
fn take_operand(slot: &mut Expression) -> Expression {
    let span = slot.span;
    std::mem::replace(
        slot,
        Expression {
            kind: ExpressionKind::Super,
            span,
            id: ExprId::DETACHED,
        },
    )
}

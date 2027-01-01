// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fmt;

use bn_source::Span;
use bn_types::alternatives::is_compared_as_vector;
use bn_types::{Type, class_model::ClassModel};

/// Typed unary IR operator.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum UnaryOp {
    Plus,
    Minus,
    Not,
}

impl UnaryOp {
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "Plus" => Some(Self::Plus),
            "Minus" => Some(Self::Minus),
            "NOT" => Some(Self::Not),
            _ => None,
        }
    }

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Plus => "Plus",
            Self::Minus => "Minus",
            Self::Not => "NOT",
        }
    }
}

impl fmt::Display for UnaryOp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Typed binary IR operator.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum BinaryOp {
    Plus,
    Minus,
    Star,
    Slash,
    Div,
    Percent,
    Power,
    Assign,
    NotEqual,
    /// `=` where an operand has an alternative type: the same member with equal
    /// values.
    MemberEqual,
    /// `<>` where an operand has an alternative type.
    MemberNotEqual,
    Less,
    LessEqual,
    Greater,
    GreaterEqual,
    And,
    Or,
    Xor,
    Shl,
    Shr,
    Is,
}

impl BinaryOp {
    /// The operator for operands of the types `left` and `right`: equality with
    /// an alternative type also compares the members held, unless the
    /// alternative is stored as the vector on the other side.
    #[must_use]
    pub fn between(self, left: &Type, right: &Type) -> Self {
        let is_alternative = |ty: &Type| matches!(ty, Type::Alternative(_));
        let member = (is_alternative(left) || is_alternative(right))
            && !is_compared_as_vector(left, right)
            && !is_compared_as_vector(right, left);
        match self {
            Self::Assign if member => Self::MemberEqual,
            Self::NotEqual if member => Self::MemberNotEqual,
            _ => self,
        }
    }

    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "Plus" => Some(Self::Plus),
            "Minus" => Some(Self::Minus),
            "Star" => Some(Self::Star),
            "Slash" => Some(Self::Slash),
            "DIV" => Some(Self::Div),
            "Percent" => Some(Self::Percent),
            "Power" => Some(Self::Power),
            "Assign" => Some(Self::Assign),
            "NotEqual" => Some(Self::NotEqual),
            "MemberEqual" => Some(Self::MemberEqual),
            "MemberNotEqual" => Some(Self::MemberNotEqual),
            "Less" => Some(Self::Less),
            "LessEqual" => Some(Self::LessEqual),
            "Greater" => Some(Self::Greater),
            "GreaterEqual" => Some(Self::GreaterEqual),
            "AND" => Some(Self::And),
            "OR" => Some(Self::Or),
            "XOR" => Some(Self::Xor),
            "SHL" => Some(Self::Shl),
            "SHR" => Some(Self::Shr),
            "IS" => Some(Self::Is),
            _ => None,
        }
    }

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Plus => "Plus",
            Self::Minus => "Minus",
            Self::Star => "Star",
            Self::Slash => "Slash",
            Self::Div => "DIV",
            Self::Percent => "Percent",
            Self::Power => "Power",
            Self::Assign => "Assign",
            Self::NotEqual => "NotEqual",
            Self::MemberEqual => "MemberEqual",
            Self::MemberNotEqual => "MemberNotEqual",
            Self::Less => "Less",
            Self::LessEqual => "LessEqual",
            Self::Greater => "Greater",
            Self::GreaterEqual => "GreaterEqual",
            Self::And => "AND",
            Self::Or => "OR",
            Self::Xor => "XOR",
            Self::Shl => "SHL",
            Self::Shr => "SHR",
            Self::Is => "IS",
        }
    }
}

impl fmt::Display for BinaryOp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub struct BlockId(pub u32);

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct ValueId(pub u32);

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct SymbolId(pub u32);

impl SymbolId {
    #[must_use]
    pub const fn from_raw(id: u32) -> Self {
        Self(id)
    }

    #[must_use]
    pub const fn value(self) -> u32 {
        self.0
    }
}

/// Module-local identity of one interned record or class field name.
///
/// This is deliberately distinct from [`SymbolId`], which identifies a
/// binding rather than a field declaration.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct FieldId(pub u32);

impl FieldId {
    #[must_use]
    pub const fn from_raw(id: u32) -> Self {
        Self(id)
    }

    #[must_use]
    pub const fn value(self) -> u32 {
        self.0
    }
}

/// Checked positional address of a field in its owner's complete layout.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct FieldSlot(pub u32);

impl FieldSlot {
    #[must_use]
    pub const fn from_raw(slot: u32) -> Self {
        Self(slot)
    }

    #[must_use]
    pub const fn value(self) -> u32 {
        self.0
    }
}

/// Resolved field access carried by lowered IR instructions.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FieldRef {
    pub owner: String,
    pub id: FieldId,
    pub slot: FieldSlot,
}

/// The member an instruction reads or writes, kept out of line so the
/// instruction stays within its size budget: `name` as written, the `owner`
/// class or record that declares it, and the resolved positional reference
/// for record data (`None` for a function member, which uses no record
/// storage).
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MemberRef {
    pub field: Option<FieldRef>,
    pub name: String,
    pub owner: String,
}

/// A field path rooted in a mutable binding, kept out of line: the
/// `root_owner` of the binding, the field names of the `path`, and their
/// resolved references when every step is record data.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FieldPath {
    pub root_owner: String,
    pub path: Vec<String>,
    pub fields: Option<Vec<FieldRef>>,
}

/// A static field of a class, kept out of line.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct StaticRef {
    pub class: String,
    pub field: String,
}

/// One field in an ordered record/class layout.
#[derive(Clone, Debug)]
pub struct FieldLayoutEntry {
    pub id: FieldId,
    pub slot: FieldSlot,
    pub ty: Type,
    pub declaring_owner: String,
    pub weak: bool,
    pub span: Span,
}

/// Complete, base-first positional layout for one record/class owner.
#[derive(Clone, Debug)]
pub struct FieldLayout {
    pub owner: String,
    pub fields: Vec<FieldLayoutEntry>,
    pub span: Span,
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct ModuleId(pub u32);

impl From<bn_types::ModuleId> for ModuleId {
    fn from(value: bn_types::ModuleId) -> Self {
        Self(value.0)
    }
}

impl ValueId {
    #[must_use]
    pub const fn value(self) -> u32 {
        self.0
    }
}

#[derive(Clone, Debug, Default)]
pub struct Module {
    pub source_name: Option<String>,
    pub functions: Vec<Function>,
    /// Interned field spellings, indexed by [`FieldId`]. Runtime values never
    /// carry these names; they only consume validated [`FieldSlot`] values.
    pub field_names: Vec<String>,
    /// Complete record/class layouts keyed by fully-qualified owner. The
    /// ordered map makes metadata construction deterministic.
    pub field_layouts: BTreeMap<String, FieldLayout>,
    /// Qualified STATIC fields whose references are non-owning.
    pub weak_statics: BTreeSet<(String, String)>,
    /// Fully qualified class inheritance and interface implementation model.
    pub class_model: ClassModel,
    /// Fully qualified names of the declared `INTERFACE`s. A value of an
    /// interface type holds an object, so ownership applies to it.
    pub interfaces: BTreeSet<String>,
    /// Each library module served only through its binding descriptor, with
    /// the name its provider is registered under (the module's name).
    pub library_modules: HashMap<ModuleId, String>,
    /// The binding descriptor of each library module that ships one
    /// (`<Module>.binding` beside its `.bn`), read by the frontend.
    pub library_bindings: HashMap<ModuleId, std::sync::Arc<crate::binding::BindingTable>>,
    /// The first use of each host capability the program names, with or
    /// without `IMPORT`: what the host must provide, its policy governs and
    /// `bnc` links (0.7.md, "Host capabilities").
    pub host_uses: HostUses,
    /// `IMPORT HOST.FileSystem` and `IMPORT HOST.Console`: a standard
    /// library's console and file destinations still follow the import, as
    /// its contract states, not the use.
    pub filesystem_import: Option<Span>,
    pub console_import: Option<Span>,
    /// The first native member (an empty body in a class that `EXTENDS
    /// HOST.NativeHandle`) of a module without a binding descriptor. No
    /// library serves it, so no backend runs the program.
    pub native_without_library: Option<crate::NativeWithoutLibrary>,
}

/// The stream a `PRINT`-family statement writes (0.7.md, "Console
/// methods"): `EPRINT` flushes standard output first, so both keep
/// program order.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub enum OutputStream {
    /// `PRINT`.
    #[default]
    Standard,
    /// `EPRINT`.
    Error,
}

/// The span of the first use of each host capability a program reaches;
/// `None` for one it never names.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct HostUses {
    pub clock: Option<Span>,
    pub random: Option<Span>,
    pub console: Option<Span>,
    pub keyboard: Option<Span>,
    pub filesystem: Option<Span>,
    pub net: Option<Span>,
    pub exec: Option<Span>,
    pub env: Option<Span>,
}

/// Role of a function in the module. The name of a
/// synthesised function still follows `crate::names`, but that spelling is
/// informative; `validate` and both backends rely on this field.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum FunctionKind {
    /// A user-declared function or method.
    User,
    /// The program entry point (`Start`).
    Entry,
    /// Class constructor body.
    Constructor,
    /// Class destructor body, run by ARC when the strong count reaches zero.
    Destructor,
    /// Field-initialiser prologue run by `NEW` before the constructor.
    FieldInit,
    /// Construction helper: allocate, run `FieldInit`, then `Constructor`.
    Init,
    /// Value-type (struct) default constructor.
    Default,
    /// Field release of a destroyed object, run by ARC after the destructor
    /// chain: the class's own strong fields in reverse declaration order,
    /// then its base class's (generated by the lowering).
    ReleaseFields,
}

/// A parameter and the type its declaration gives it. A test in the body may
/// narrow a `Load` of it; the parameter itself keeps this type.
#[derive(Clone, Debug)]
pub struct Parameter {
    pub symbol: SymbolId,
    pub ty: Type,
}

#[derive(Clone, Debug)]
pub struct Function {
    pub name: String,
    /// What this function is. Backends read this, never the name.
    pub kind: FunctionKind,
    /// Class / struct / module that owns the function, spelled as in the IR
    /// (`Counter`, `#3.Box`); `None` for free functions and the entry point.
    pub owner: Option<String>,
    pub asynchronous: bool,
    pub parameters: Vec<Parameter>,
    /// Local bindings declared with `AS WEAK`.
    pub weak_symbols: HashSet<SymbolId>,
    pub return_type: Type,
    pub entry: BlockId,
    pub blocks: Vec<BasicBlock>,
    pub symbol_names: HashMap<SymbolId, String>,
    /// Where the statements that lower to no instruction are, by block: only
    /// the debugger reads it.
    pub jumps: HashMap<BlockId, Jump>,
    pub span: Span,
}

impl Function {
    /// Whether `symbol` is a parameter of this function.
    #[must_use]
    pub fn is_parameter(&self, symbol: SymbolId) -> bool {
        self.parameters
            .iter()
            .any(|parameter| parameter.symbol == symbol)
    }

    /// Whether `symbol` is the first parameter: the receiver of a method.
    #[must_use]
    pub fn is_first_parameter(&self, symbol: SymbolId) -> bool {
        self.parameters
            .first()
            .is_some_and(|parameter| parameter.symbol == symbol)
    }
}

/// A `RETURN` without a value, an `EXIT` or a `CONTINUE`: the one statement of
/// its block that begins before instruction `before` (the first release it
/// leads to, or the end of the block).
#[derive(Clone, Copy, Debug)]
pub struct Jump {
    pub before: usize,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub struct BasicBlock {
    pub id: BlockId,
    pub instructions: Vec<Instruction>,
    pub terminator: Terminator,
}

/// What [`Instruction::Length`] counts in a vector of several dimensions; for
/// any other value the two are the same.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LengthUnit {
    /// The elements: the product of the dimensions, which is `LEN`.
    Elements,
    /// The rows: the first dimension, which bounds a single index.
    Rows,
}

#[derive(Clone, Debug)]
pub enum Instruction {
    Constant {
        destination: ValueId,
        value: Constant,
        ty: Type,
        span: Span,
    },
    Default {
        destination: ValueId,
        ty: Type,
        dimensions: Box<[usize]>,
        dynamic_dimensions: Box<[ValueId]>,
        span: Span,
    },
    Phi {
        destination: ValueId,
        incoming: Vec<(BlockId, ValueId)>,
        ty: Type,
        span: Span,
    },
    Load {
        destination: ValueId,
        symbol: SymbolId,
        ty: Type,
        span: Span,
    },
    /// An owned value from a borrowed one: one more strong reference
    /// (explicit ownership; proposal `arc-shared-core-0.6.5`).
    Retain {
        destination: ValueId,
        value: ValueId,
        ty: Type,
        span: Span,
    },
    /// Moves a binding's content out as an owned value and leaves the binding
    /// empty: the end of a scope, `RELEASE`, and `RETURN` of a local.
    Take {
        destination: ValueId,
        symbol: SymbolId,
        ty: Type,
        span: Span,
    },
    /// Moves a field's content out of `object` as an owned value: the field
    /// release of a destroyed object (`FunctionKind::ReleaseFields`), which
    /// nothing reads afterwards. A backend may leave in the field the storage
    /// that it frees with the object.
    TakeMember {
        destination: ValueId,
        object: ValueId,
        member: Box<MemberRef>,
        ty: Type,
        span: Span,
    },
    /// From here `object` answers as `class`, one of its classes: a method call
    /// and `IS` see that class. A constructor uses it while fields its class
    /// declares have no value (0.7.md, "First value in the constructor"); the
    /// end of the constructor gives the object back the class it had before.
    RunAs {
        object: ValueId,
        class: Box<str>,
        span: Span,
    },
    /// `RELEASE x`: ends the binding, whatever its type. A later use is
    /// `USE_AFTER_RELEASE`, a second `RELEASE` is `DOUBLE_RELEASE`; a store
    /// gives the binding a value again. The content is not touched: an owned
    /// reference is moved out by a `Take` that follows.
    EndBinding {
        symbol: SymbolId,
        span: Span,
    },
    Store {
        symbol: SymbolId,
        value: ValueId,
        /// Under explicit ownership, the previous content, moved out as an
        /// owned value the lowering releases; `None` otherwise.
        previous: Option<ValueId>,
        ty: Type,
        span: Span,
    },
    /// A copy of a value. The copy of a counted one takes the references of
    /// `source`, which is consumed. The copy of an alternative owns the vector
    /// of computed dimensions that it holds.
    Copy {
        destination: ValueId,
        source: ValueId,
        ty: Type,
        span: Span,
    },
    Unary {
        destination: ValueId,
        operator: UnaryOp,
        operand: ValueId,
        ty: Type,
        span: Span,
    },
    Binary {
        destination: ValueId,
        operator: BinaryOp,
        left: ValueId,
        right: ValueId,
        ty: Type,
        span: Span,
    },
    Cast {
        destination: ValueId,
        value: ValueId,
        ty: Type,
        span: Span,
    },
    Call {
        destination: ValueId,
        callee: ValueId,
        arguments: Vec<ValueId>,
        ty: Type,
        span: Span,
    },
    DispatchSubmit {
        destination: ValueId,
        callee: Option<ValueId>,
        queue: Option<ValueId>,
        task: ValueId,
        arguments: Box<[ValueId]>,
        ty: Type,
        span: Span,
    },
    DispatchAwait {
        destination: ValueId,
        ticket: ValueId,
        timeout: ValueId,
        ty: Type,
        span: Span,
    },
    Input {
        destination: ValueId,
        prompt: Option<ValueId>,
        ty: Type,
        span: Span,
    },
    Vector {
        destination: ValueId,
        values: Vec<ValueId>,
        ty: Type,
        span: Span,
    },
    Index {
        destination: ValueId,
        object: ValueId,
        index: ValueId,
        ty: Type,
        span: Span,
    },
    Member {
        destination: ValueId,
        object: ValueId,
        member: Box<MemberRef>,
        ty: Type,
        span: Span,
    },
    SetIndex {
        symbol: SymbolId,
        indices: Vec<ValueId>,
        value: ValueId,
        previous: Option<ValueId>,
        ty: Type,
        span: Span,
    },
    /// Stores through an indexed object member without materializing a copy
    /// of the member value. This preserves object-field aliasing for values
    /// such as vectors and pointer regions.
    SetMemberIndex {
        object: ValueId,
        member: Box<MemberRef>,
        indices: Box<[ValueId]>,
        value: ValueId,
        previous: Option<ValueId>,
        ty: Type,
        span: Span,
    },
    /// Stores through an indexed field path rooted in a mutable binding. This
    /// preserves value semantics for nested structs as well as object handles.
    SetFieldIndex {
        symbol: SymbolId,
        target: Box<FieldPath>,
        indices: Box<[ValueId]>,
        value: ValueId,
        previous: Option<ValueId>,
        ty: Type,
        span: Span,
    },
    /// Stores through an indexed static field.
    SetStaticIndex {
        target: Box<StaticRef>,
        indices: Vec<ValueId>,
        value: ValueId,
        previous: Option<ValueId>,
        ty: Type,
        span: Span,
    },
    /// The length of a vector, a `STRING`, a region or `HOST.Args`.
    Length {
        destination: ValueId,
        vector: ValueId,
        unit: LengthUnit,
        span: Span,
    },
    SizeOf {
        destination: ValueId,
        value: ValueId,
        span: Span,
    },
    /// `PRINT` or `EPRINT`: the values rendered as one line on `stream`.
    Print {
        values: Vec<ValueId>,
        stream: OutputStream,
        span: Span,
    },
    ClearScreen {
        console: ValueId,
        span: Span,
    },
    Beep {
        console: ValueId,
        span: Span,
    },
    Allocate {
        destination: ValueId,
        type_name: String,
        arguments: Box<[ValueId]>,
        ty: Type,
        span: Span,
    },
    Release {
        value: ValueId,
        destructor: Option<String>,
        span: Span,
    },
    SetMember {
        object: ValueId,
        member: Box<MemberRef>,
        value: ValueId,
        previous: Option<ValueId>,
        ty: Type,
        span: Span,
    },
    SetField {
        symbol: SymbolId,
        target: Box<FieldPath>,
        value: ValueId,
        previous: Option<ValueId>,
        ty: Type,
        span: Span,
    },
    /// States that `value`, of the type `from`, goes where the alternative `to` is
    /// declared, as the vector of it that `bn_types::alternatives::member_taking`
    /// gives. The validation adds it (`held_members`); the value does not change.
    HoldMember {
        value: ValueId,
        from: Box<Type>,
        to: Box<Type>,
        span: Span,
    },
    /// Stops with `VECTOR_LENGTH_MISMATCH` unless `vector` has these
    /// `dimensions`, one for each it was declared with; one that is negative or
    /// above `INTEGER` stops as it does in a `Default`.
    CheckDimensions {
        vector: ValueId,
        /// Of an alternative, the members that have these dimensions to compare:
        /// any other content has none. `None` compares whatever `vector` is.
        members: Option<Box<[Type]>>,
        dimensions: Box<[ValueId]>,
        /// The local these dimensions are declared for, in its declaration; a
        /// session carries them to its later turns.
        declares: Option<SymbolId>,
        span: Span,
    },
    EnsureClass {
        class: String,
        span: Span,
    },
    LoadStatic {
        destination: ValueId,
        target: Box<StaticRef>,
        ty: Type,
        span: Span,
    },
    StoreStatic {
        target: Box<StaticRef>,
        value: ValueId,
        previous: Option<ValueId>,
        ty: Type,
        span: Span,
    },
}

impl Instruction {
    #[must_use]
    pub fn span(&self) -> Span {
        match self {
            Self::Constant { span, .. }
            | Self::Default { span, .. }
            | Self::Phi { span, .. }
            | Self::Load { span, .. }
            | Self::Retain { span, .. }
            | Self::Take { span, .. }
            | Self::EndBinding { span, .. }
            | Self::RunAs { span, .. }
            | Self::TakeMember { span, .. }
            | Self::Store { span, .. }
            | Self::Copy { span, .. }
            | Self::Unary { span, .. }
            | Self::Binary { span, .. }
            | Self::Cast { span, .. }
            | Self::Call { span, .. }
            | Self::DispatchSubmit { span, .. }
            | Self::DispatchAwait { span, .. }
            | Self::Input { span, .. }
            | Self::Vector { span, .. }
            | Self::Index { span, .. }
            | Self::Member { span, .. }
            | Self::SetIndex { span, .. }
            | Self::SetMemberIndex { span, .. }
            | Self::SetFieldIndex { span, .. }
            | Self::SetStaticIndex { span, .. }
            | Self::Length { span, .. }
            | Self::SizeOf { span, .. }
            | Self::Print { span, .. }
            | Self::ClearScreen { span, .. }
            | Self::Beep { span, .. }
            | Self::Allocate { span, .. }
            | Self::Release { span, .. }
            | Self::SetMember { span, .. }
            | Self::SetField { span, .. }
            | Self::EnsureClass { span, .. }
            | Self::CheckDimensions { span, .. }
            | Self::HoldMember { span, .. }
            | Self::LoadStatic { span, .. }
            | Self::StoreStatic { span, .. } => *span,
        }
    }

    /// The type the instruction carries (its result, or the type it writes),
    /// for a pass that rewrites types in place; `None` for an instruction
    /// without one.
    pub fn ty_mut(&mut self) -> Option<&mut Type> {
        match self {
            Self::Constant { ty, .. }
            | Self::Default { ty, .. }
            | Self::Phi { ty, .. }
            | Self::Load { ty, .. }
            | Self::Retain { ty, .. }
            | Self::Take { ty, .. }
            | Self::TakeMember { ty, .. }
            | Self::Store { ty, .. }
            | Self::Copy { ty, .. }
            | Self::Unary { ty, .. }
            | Self::Binary { ty, .. }
            | Self::Cast { ty, .. }
            | Self::Call { ty, .. }
            | Self::DispatchSubmit { ty, .. }
            | Self::DispatchAwait { ty, .. }
            | Self::Input { ty, .. }
            | Self::Vector { ty, .. }
            | Self::Index { ty, .. }
            | Self::Member { ty, .. }
            | Self::SetIndex { ty, .. }
            | Self::SetMemberIndex { ty, .. }
            | Self::SetFieldIndex { ty, .. }
            | Self::SetStaticIndex { ty, .. }
            | Self::Allocate { ty, .. }
            | Self::SetMember { ty, .. }
            | Self::SetField { ty, .. }
            | Self::LoadStatic { ty, .. }
            | Self::StoreStatic { ty, .. } => Some(ty),
            Self::EndBinding { .. }
            | Self::RunAs { .. }
            | Self::Length { .. }
            | Self::SizeOf { .. }
            | Self::Print { .. }
            | Self::ClearScreen { .. }
            | Self::Beep { .. }
            | Self::Release { .. }
            | Self::EnsureClass { .. }
            | Self::CheckDimensions { .. }
            | Self::HoldMember { .. } => None,
        }
    }
}

#[derive(Clone, Debug)]
pub enum Terminator {
    Jump {
        target: BlockId,
    },
    Branch {
        condition: ValueId,
        then_block: BlockId,
        else_block: BlockId,
    },
    Return {
        value: Option<ValueId>,
    },
    Stop {
        code: ValueId,
    },
}

#[derive(Clone, Debug)]
pub enum Constant {
    Integer(String),
    Float(String),
    String(String),
    Boolean(bool),
    Null,
    NotAvailable,
    EndOfFile,
    Function(String),
    Type(String),
    HostConsole,
    HostArgs,
}

impl Module {
    #[must_use]
    pub fn static_is_weak(&self, class: &str, field: &str) -> bool {
        self.weak_statics
            .contains(&(class.to_owned(), field.to_owned()))
    }

    /// Resolves an interned field spelling to its checked positional address.
    #[must_use]
    pub fn field_ref(&self, owner: &str, name: &str) -> Option<FieldRef> {
        let layout = self.field_layouts.get(owner)?;
        layout.fields.iter().find_map(|entry| {
            let index = usize::try_from(entry.id.0).ok()?;
            (self.field_names.get(index)?.as_str() == name).then(|| FieldRef {
                owner: owner.into(),
                id: entry.id,
                slot: entry.slot,
            })
        })
    }

    /// Returns whether a resolved field slot has weak ownership.
    #[must_use]
    pub fn field_is_weak(&self, field: &FieldRef) -> bool {
        self.field_layouts
            .get(&field.owner)
            .and_then(|layout| layout.fields.get(usize::try_from(field.slot.value()).ok()?))
            .is_some_and(|entry| entry.weak && entry.id == field.id)
    }

    /// The program entry point, if the module has one.
    #[must_use]
    pub fn entry(&self) -> Option<&Function> {
        self.functions
            .iter()
            .find(|function| function.kind == FunctionKind::Entry)
    }

    /// The function of a synthesised `kind` owned by `owner` (a class or
    /// struct name as spelled in the IR). Backends select constructors,
    /// destructors, field initialisers and defaults through this, never by
    /// decoding the name.
    #[must_use]
    pub fn function_of_kind(&self, kind: FunctionKind, owner: &str) -> Option<&Function> {
        self.functions
            .iter()
            .find(|function| function.kind == kind && function.owner.as_deref() == Some(owner))
    }

    /// The standard library that module `id` provides, if any. The interpreter
    /// routes `#<id>.<member>` callees to the library provider registered under this name.
    #[must_use]
    pub fn standard_library_of(&self, id: ModuleId) -> Option<&str> {
        self.library_modules.get(&id).map(String::as_str)
    }

    /// Whether the program imports a library, so a FUNCTION value may name a
    /// member that library writes in BN.
    #[must_use]
    pub fn has_library_body(&self) -> bool {
        !self.library_modules.is_empty()
    }

    /// Whether `function` is a member a standard library writes in BN (a
    /// `body` member): its name carries the library module's `#<id>.` prefix.
    #[must_use]
    pub fn is_library_body(&self, function: &Function) -> bool {
        self.library_body(function).is_some()
    }

    /// How a stop names `function`, a member a standard library writes in BN:
    /// `Library.Class.Member`; `None` for any other function.
    #[must_use]
    pub fn library_body_name(&self, function: &Function) -> Option<String> {
        let (library, member) = self.library_body(function)?;
        let constructor = matches!(function.kind, FunctionKind::Init | FunctionKind::FieldInit)
            .then(|| member.rsplit_once('.'))
            .flatten()
            .map(|(class, _)| crate::names::constructor_name(class));
        Some(bn_diag::library_stop::member_name(
            library,
            constructor.as_deref().unwrap_or(member),
        ))
    }

    /// The library that writes `function` in BN, and its name there.
    fn library_body<'a>(&'a self, function: &'a Function) -> Option<(&'a str, &'a str)> {
        let (id, member) = function.name.strip_prefix('#')?.split_once('.')?;
        let library = self.standard_library_of(ModuleId(id.parse().ok()?))?;
        Some((library, member))
    }

    /// Kind of the function named `name`, if it exists in this module.
    #[must_use]
    pub fn kind_of(&self, name: &str) -> Option<FunctionKind> {
        self.functions
            .iter()
            .find(|function| function.name == name)
            .map(|function| function.kind)
    }

    /// Whether code of the module names the function `name`, to call it or as
    /// a FUNCTION value.
    #[must_use]
    pub fn names_function(&self, name: &str) -> bool {
        self.functions
            .iter()
            .flat_map(|function| &function.blocks)
            .flat_map(|block| &block.instructions)
            .any(|instruction| {
                matches!(
                    instruction,
                    Instruction::Constant {
                        value: Constant::Function(callee),
                        ty: Type::Function { .. },
                        ..
                    } if callee == name
                )
            })
    }
}

#[cfg(test)]
#[path = "model_tests.rs"]
mod tests;

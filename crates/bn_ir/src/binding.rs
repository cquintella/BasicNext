// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! How a library member is bound: the native symbol a backend calls, its C
//! ABI signature and result convention, the retain/release hooks of the
//! library's counted handles, or "the member's Basic Next body is the
//! implementation". One [`BindingTable`] per library is read from the
//! descriptor file the library ships beside its module (`<Module>.binding`)
//! and injected into both backends, so no backend names a library member.
//!
//! The descriptor is input: a malformed or oversized file is a
//! [`BindingError`] naming its line, never a panic.

use std::collections::BTreeMap;
use std::fmt;

#[path = "binding_interface.rs"]
mod interface;
#[path = "binding_parse.rs"]
mod parse;
pub use interface::{
    INTERFACE_HASH_PREFIX, TASK_SUBMIT_MEMBER, TaskSymbols, canonical_interface_text,
    compute_interface_hash, default_destroy_symbol, default_member_symbol, format_interface_hash,
    library_info_symbol, library_symbol_prefix, params_word, receiver_word, result_word,
    to_snake_case, typed_overload_declared_parameters, typed_overload_declared_result,
};

/// The descriptor format this toolchain reads.
pub const BINDING_FORMAT_VERSION: u32 = 2;

/// The largest descriptor accepted, in bytes. The ceiling bounds the memory
/// a hostile descriptor file can take.
pub const MAX_BINDING_BYTES: usize = 1024 * 1024;

/// Separates the fields of a record.
const FIELD_SEPARATOR: char = '\t';
/// Starts a comment line.
const COMMENT_PREFIX: char = '#';
/// The parameter list of a function with no parameters.
const NO_PARAMETERS: &str = "-";
/// The result of a function that returns nothing.
const VOID_RESULT: &str = "void";
/// Separates parameter types.
const PARAMETER_SEPARATOR: char = ',';
/// Joins a result type and the `error` alternative (`string|error`).
const ERROR_ALTERNATIVE: &str = "|error";
/// Separates a class from its member (`Client.Close`).
const MEMBER_SEPARATOR: char = '.';

/// The record words, each with its field count (the word included).
const RECORD_BINDING: RecordShape = ("binding", 2);
const RECORD_ABI: RecordShape = ("abi", 2);
const RECORD_ARCHIVE: RecordShape = ("archive", 2);
const RECORD_LINK: RecordShape = ("link", 4);
const RECORD_SYMBOL: RecordShape = ("symbol", 3);
const RECORD_DESTROY: RecordShape = ("destroy", 3);
const RECORD_STOP: RecordShape = ("stop", 3);
/// A `stop` record without diagnostics: the member's failures stop with
/// `LIBRARY_CONTRACT_BROKEN` (value-memory-abi.md, "Native member result
/// statuses").
const RECORD_STOP_WITHOUT_IDS: RecordShape = ("stop", 2);
const RECORD_NATIVE: RecordShape = ("native", 6);
const RECORD_USES: RecordShape = ("uses", 2);

/// The type of one value crossing the C ABI.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AbiType {
    /// `i32`.
    Int32,
    /// `i64`.
    Int64,
    /// `f64`.
    Float64,
    /// A boolean, crossing as `i32`: 0 is false, any other value true.
    Boolean,
    /// A NUL-terminated UTF-8 string: borrowed as a parameter, owned by the
    /// caller as a result.
    String,
    /// A byte region: a pointer followed by its `i64` length.
    Bytes,
    /// A counted handle (`u64`) of one of the library's classes.
    Handle,
    /// A Basic Next function the library calls back (`extern "C" fn`).
    Callback,
    /// A `HOST.Net` endpoint: its address as a borrowed string, then its
    /// port as `i32`.
    Endpoint,
    /// A `HOST.Net` CIDR block: its network as a borrowed string, then its
    /// prefix length as `i32`.
    Cidr,
    /// A `HOST.Net` address, as text: borrowed as a parameter, owned by the
    /// caller as a result.
    Address,
    /// A `STRUCT` argument, as its fields in declaration order, each by its
    /// own type (`STRING` as a borrowed string, an integer as `i64`). A
    /// parameter only: no result is a `STRUCT`.
    Struct,
    /// A vector argument: `(ptr, i32 len, i32 element_code)`.
    /// A parameter only.
    Vector,
    /// A writable `POINTER TO T[]` region argument: `(ptr, i32 len, i32 element_code)`.
    /// A parameter only.
    Region,
}

impl AbiType {
    const WORDS: [(&'static str, Self); 14] = [
        ("i32", Self::Int32),
        ("i64", Self::Int64),
        ("f64", Self::Float64),
        ("bool", Self::Boolean),
        ("string", Self::String),
        ("bytes", Self::Bytes),
        ("handle", Self::Handle),
        ("callback", Self::Callback),
        ("endpoint", Self::Endpoint),
        ("cidr", Self::Cidr),
        ("address", Self::Address),
        ("struct", Self::Struct),
        ("vector", Self::Vector),
        ("region", Self::Region),
    ];

    /// Whether `T OR NA`, without an `Error` alternative, is a native result:
    /// for `FLOAT` alone (value-memory-abi.md, "Native member result
    /// statuses").
    #[must_use]
    pub const fn may_be_na_without_error(self) -> bool {
        matches!(self, Self::Float64)
    }

    /// The type a descriptor word names.
    #[must_use]
    pub fn from_word(word: &str) -> Option<Self> {
        Self::WORDS
            .iter()
            .find(|(name, _)| *name == word)
            .map(|(_, abi_type)| *abi_type)
    }

    /// The descriptor word of this type.
    #[must_use]
    pub fn word(self) -> &'static str {
        match self {
            Self::Int32 => Self::WORDS[0].0,
            Self::Int64 => Self::WORDS[1].0,
            Self::Float64 => Self::WORDS[2].0,
            Self::Boolean => Self::WORDS[3].0,
            Self::String => Self::WORDS[4].0,
            Self::Bytes => Self::WORDS[5].0,
            Self::Handle => Self::WORDS[6].0,
            Self::Callback => Self::WORDS[7].0,
            Self::Endpoint => Self::WORDS[8].0,
            Self::Cidr => Self::WORDS[9].0,
            Self::Address => Self::WORDS[10].0,
            Self::Struct => Self::WORDS[11].0,
            Self::Vector => Self::WORDS[12].0,
            Self::Region => Self::WORDS[13].0,
        }
    }
}

/// What a native call returns and how a failure reaches the caller.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ResultConvention {
    /// Nothing; the call cannot fail.
    Void,
    /// A value; the call cannot fail.
    Value(AbiType),
    /// `VOID OR Error`: an `i32` status, 0 on success.
    VoidOrError,
    /// `VOID|stop:ID+ID`: as `VoidOrError`, but a non-zero status stops the
    /// program as `ValueOrStop` does; the member returns no `Error`.
    VoidOrStop,
    /// `T OR Error`: an `i32` status, 0 on success, and the value through the
    /// last parameter, written only on success (the caller initialises it).
    ValueOrError(AbiType),
    /// `FLOAT OR NA`, the only `T OR NA` result (see
    /// [`AbiType::may_be_na_without_error`]): crosses as `ValueOrNaOrError` (an `i32` status, the value,
    /// then an `out_na` flag), but a non-zero status stops the program as
    /// `ValueOrStop` does: with a declared stop the report names, otherwise
    /// `LIBRARY_CONTRACT_BROKEN`. A status never means `NA`.
    ValueOrNa(AbiType),
    /// `T OR NA OR Error`: an `i32` status (0 on success, non-zero error code
    /// on error), the value through an out-parameter, and an `out_na` flag (0
    /// for value, non-zero for NA) written on success.
    ValueOrNaOrError(AbiType),
    /// `T|stop:ID+ID`: as `ValueOrError`, but a non-zero status stops the
    /// program with the run-time diagnostic the report names, one of the
    /// record's `stops`; the member returns no `Error`.
    ValueOrStop(AbiType),
    /// `Error OR NA`: an `i32` status (`0` for `NA`, non-zero for `Error` on the report).
    ErrorOrNa,
}

/// Boolean result modifiers declared on a native member signature.
#[allow(clippy::struct_excessive_bools)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct ResultFlags {
    pub has_na: bool,
    pub has_error: bool,
    pub has_stops: bool,
}

impl ResultConvention {
    /// The payload ABI type carried by this result convention, if any.
    #[must_use]
    pub const fn payload_type(self) -> Option<AbiType> {
        match self {
            Self::Value(ty)
            | Self::ValueOrError(ty)
            | Self::ValueOrNa(ty)
            | Self::ValueOrNaOrError(ty)
            | Self::ValueOrStop(ty) => Some(ty),
            Self::Void | Self::VoidOrError | Self::VoidOrStop | Self::ErrorOrNa => None,
        }
    }

    /// The convention the call crosses the C boundary with: a member whose
    /// failures stop crosses as the convention that carries a status, and
    /// only the host's reading of a failure differs
    /// (value-memory-abi.md, "Native member result statuses").
    #[must_use]
    pub const fn crossing(self) -> Self {
        match self {
            Self::ValueOrStop(ty) => Self::ValueOrError(ty),
            Self::VoidOrStop => Self::VoidOrError,
            Self::ValueOrNa(ty) => Self::ValueOrNaOrError(ty),
            other => other,
        }
    }

    /// Whether a non-zero status stops the program at the call instead of
    /// returning an `Error`: the result has no `Error` alternative.
    #[must_use]
    pub const fn failure_stops(self) -> bool {
        matches!(
            self,
            Self::ValueOrStop(_) | Self::VoidOrStop | Self::ValueOrNa(_)
        )
    }

    /// Resolves `flags` into a [`ResultConvention`]; `None` when no native
    /// result has that shape.
    #[must_use]
    pub const fn from_flags(abi: AbiType, flags: ResultFlags) -> Option<Self> {
        match (flags.has_stops, flags.has_na, flags.has_error) {
            (true, false, false) => Some(Self::ValueOrStop(abi)),
            // `FLOAT OR NA` stops on a failure with or without declared ids.
            (_, true, false) if abi.may_be_na_without_error() => Some(Self::ValueOrNa(abi)),
            (_, true, false) | (true, _, true) => None,
            (false, false, false) => Some(Self::Value(abi)),
            (false, false, true) => Some(Self::ValueOrError(abi)),
            (false, true, true) => Some(Self::ValueOrNaOrError(abi)),
        }
    }
}

/// Whether a member is called on an instance or on its class.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Receiver {
    /// The receiver's handle is the first argument.
    Instance,
    /// No receiver.
    Static,
}

impl Receiver {
    const WORDS: [(&'static str, Self); 2] = [("self", Self::Instance), ("static", Self::Static)];

    fn from_word(word: &str) -> Option<Self> {
        Self::WORDS
            .iter()
            .find(|(name, _)| *name == word)
            .map(|(_, receiver)| *receiver)
    }
}

/// A member served by a native symbol.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct NativeBinding {
    pub symbol: String,
    /// The declared parameters, the receiver excluded.
    pub parameters: Vec<AbiType>,
    pub result: ResultConvention,
    pub receiver: Receiver,
    /// The run-time diagnostics a `ValueOrStop`, `VoidOrStop` or `ValueOrNa` member may stop
    /// with, in descriptor order; empty for every other convention.
    pub stops: Vec<bn_diag::DiagId>,
    /// The declared Basic Next parameter element types for `Vector` and
    /// `Region` parameters and the declared name of a `STRUCT` parameter
    /// (empty for scalar/handle/string parameters); excluded from the
    /// `bn-interface-2` hash.
    pub declared_parameters: Vec<String>,
    /// The declared Basic Next result type for numeric/temporal narrowing or
    /// qualified handle class (`Tokenizer`, `OtherLib.Box`). Empty for
    /// constructors, `VOID`, and non-narrowed scalars; excluded from the
    /// `bn-interface-2` hash.
    pub declared_result: String,
}

impl NativeBinding {
    /// The arguments a call passes: the declared parameters, plus the
    /// receiver's handle for an instance member.
    #[must_use]
    pub fn argument_count(&self) -> usize {
        match self.receiver {
            Receiver::Instance => self.parameters.len() + 1,
            Receiver::Static => self.parameters.len(),
        }
    }
}

/// How a library's counted handles are managed.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum HandleBinding {
    /// Counted by the core ARC (`handle <Type> <destructor>`).
    Arc { destructor: String },
}

/// How one member is implemented.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum MemberBinding {
    Native(NativeBinding),
    /// The member's Basic Next body, in the module, is the implementation.
    Body,
}

/// An operating system a link requirement applies to.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Platform {
    MacOs,
    Linux,
    Windows,
}

impl Platform {
    const WORDS: [(&'static str, Self); 3] = [
        ("macos", Self::MacOs),
        ("linux", Self::Linux),
        ("windows", Self::Windows),
    ];

    fn from_word(word: &str) -> Option<Self> {
        Self::WORDS
            .iter()
            .find(|(name, _)| *name == word)
            .map(|(_, platform)| *platform)
    }
}

/// What a link requirement names.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LinkKind {
    /// A macOS framework (`-framework <name>`).
    Framework,
    /// A system library (`-l<name>`, `<name>.lib`).
    Library,
}

impl LinkKind {
    const WORDS: [(&'static str, Self); 2] =
        [("framework", Self::Framework), ("library", Self::Library)];

    fn from_word(word: &str) -> Option<Self> {
        Self::WORDS
            .iter()
            .find(|(name, _)| *name == word)
            .map(|(_, kind)| *kind)
    }
}

/// A system library or framework the archive needs on one platform.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LinkRequirement {
    pub platform: Platform,
    pub kind: LinkKind,
    pub name: String,
}

/// Everything a backend needs to call one library.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct BindingTable {
    pub version: u32,
    /// The library ABI this descriptor calls. `Some(0)` passes a context
    /// as the first argument of every native and handle hook. Absent means
    /// the call has no context argument.
    pub abi: Option<u32>,
    /// The native archive of the library (`my_lib`).
    pub archive: String,
    pub link: Vec<LinkRequirement>,
    /// Class → its handle hooks (populated from `EXTENDS HOST.NativeHandle`
    /// plus any `destroy` exception in the descriptor).
    pub handles: BTreeMap<String, HandleBinding>,
    /// `Class.Member` (or a free function's name) → its resolved binding.
    pub members: BTreeMap<String, MemberBinding>,
    /// Descriptor `symbol` exceptions (`Class.Member` or free function → C symbol).
    pub symbol_overrides: BTreeMap<String, String>,
    /// Descriptor `destroy` exceptions (`Class` → C destroy symbol).
    pub destroy_overrides: BTreeMap<String, String>,
    /// Descriptor `stop` exceptions (`Class.Member` or free function → declarable stops).
    pub stop_overrides: BTreeMap<String, Vec<bn_diag::DiagId>>,
    /// Canonical `bn-interface-3` SHA-256 digest computed once the descriptor is
    /// resolved against its `.bn` module.
    pub interface_hash: Option<[u8; 32]>,
    /// The `HOST` capabilities the library writes through (`Console`), so
    /// a program's import of one is used even with no member access.
    pub uses: Vec<String>,
}

/// Why a descriptor was refused.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum BindingErrorReason {
    TooLarge {
        bytes: usize,
    },
    MissingVersion,
    UnsupportedVersion {
        found: String,
    },
    UnknownRecord {
        record: String,
    },
    FieldCount {
        record: String,
        expected: usize,
        found: usize,
    },
    UnknownWord {
        word: String,
        category: WordCategory,
    },
    InvalidName {
        name: String,
        category: WordCategory,
    },
    DuplicateMember {
        name: String,
    },
    DuplicateHandle {
        name: String,
    },
    DuplicateSymbol {
        name: String,
    },
    DuplicateDestroy {
        name: String,
    },
    DuplicateStop {
        name: String,
    },
    DuplicateArchive,
    DuplicateAbi,
    MissingArchive,
}

/// The kind of word or name a field holds, for the error message.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WordCategory {
    Type,
    Result,
    Receiver,
    Platform,
    LinkKind,
    Symbol,
    Member,
    Class,
    Archive,
    Capability,
    Diagnostic,
}

impl WordCategory {
    fn catalog_key(self) -> &'static str {
        match self {
            Self::Type => "binding.category.type",
            Self::Result => "binding.category.result",
            Self::Receiver => "binding.category.receiver",
            Self::Platform => "binding.category.platform",
            Self::LinkKind => "binding.category.link_kind",
            Self::Symbol => "binding.category.symbol",
            Self::Member => "binding.category.member",
            Self::Class => "binding.category.class",
            Self::Archive => "binding.category.archive",
            Self::Capability => "binding.category.capability",
            Self::Diagnostic => "binding.category.diagnostic",
        }
    }
}

/// A refused descriptor: the 1-based line of the fault (0 for the file as a
/// whole) and the reason. The loader adds the file's path.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BindingError {
    pub line: usize,
    pub reason: BindingErrorReason,
}

/// The most characters of a descriptor word a refusal repeats.
const MAX_ECHOED_CHARS: usize = 64;
/// Marks a word cut at `MAX_ECHOED_CHARS`.
const CUT_MARK: char = '\u{2026}';

/// A word of the descriptor as a refusal repeats it: control characters
/// escaped, so the text cannot drive a terminal, and cut to
/// `MAX_ECHOED_CHARS`, so a huge field does not flood the output.
fn echoed(word: &str) -> String {
    let mut shown = String::new();
    for character in word.chars().take(MAX_ECHOED_CHARS) {
        if character.is_control() {
            shown.extend(character.escape_default());
        } else {
            shown.push(character);
        }
    }
    if word.chars().nth(MAX_ECHOED_CHARS).is_some() {
        shown.push(CUT_MARK);
    }
    shown
}

impl fmt::Display for BindingErrorReason {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let version = BINDING_FORMAT_VERSION;
        let text = match self {
            Self::TooLarge { .. } => bn_catalog::fill(
                "modules",
                "binding.error.too_large",
                &[("limit", &MAX_BINDING_BYTES)],
            ),
            Self::MissingVersion => bn_catalog::fill(
                "modules",
                "binding.error.missing_version",
                &[("version", &version)],
            ),
            Self::UnsupportedVersion { found } => bn_catalog::fill(
                "modules",
                "binding.error.unsupported_version",
                &[("found", &echoed(found)), ("version", &version)],
            ),
            Self::UnknownRecord { record } => bn_catalog::fill(
                "modules",
                "binding.error.unknown_record",
                &[("record", &echoed(record))],
            ),
            Self::FieldCount {
                record,
                expected,
                found,
            } => bn_catalog::fill(
                "modules",
                "binding.error.field_count",
                &[
                    ("record", &echoed(record)),
                    ("expected", expected),
                    ("found", found),
                ],
            ),
            Self::UnknownWord { word, category } => bn_catalog::fill(
                "modules",
                "binding.error.unknown_word",
                &[
                    ("word", &echoed(word)),
                    (
                        "category",
                        &bn_catalog::text("modules", category.catalog_key()),
                    ),
                ],
            ),
            Self::InvalidName { name, category } => bn_catalog::fill(
                "modules",
                "binding.error.invalid_name",
                &[
                    ("name", &echoed(name)),
                    (
                        "category",
                        &bn_catalog::text("modules", category.catalog_key()),
                    ),
                ],
            ),
            Self::DuplicateMember { name } => bn_catalog::fill(
                "modules",
                "binding.error.duplicate_member",
                &[("name", &echoed(name))],
            ),
            Self::DuplicateHandle { name } => bn_catalog::fill(
                "modules",
                "binding.error.duplicate_handle",
                &[("name", &echoed(name))],
            ),
            Self::DuplicateSymbol { name } => bn_catalog::fill(
                "modules",
                "binding.error.duplicate_symbol",
                &[("name", &echoed(name))],
            ),
            Self::DuplicateDestroy { name } => bn_catalog::fill(
                "modules",
                "binding.error.duplicate_destroy",
                &[("name", &echoed(name))],
            ),
            Self::DuplicateStop { name } => bn_catalog::fill(
                "modules",
                "binding.error.duplicate_stop",
                &[("name", &echoed(name))],
            ),
            Self::DuplicateArchive => {
                bn_catalog::text("modules", "binding.error.duplicate_archive").to_owned()
            }
            Self::DuplicateAbi => {
                bn_catalog::text("modules", "binding.error.duplicate_abi").to_owned()
            }
            Self::MissingArchive => {
                bn_catalog::text("modules", "binding.error.missing_archive").to_owned()
            }
        };
        formatter.write_str(&text)
    }
}

impl fmt::Display for BindingError {
    /// `line N: reason`, or the reason alone for a fault of the whole file
    /// (line 0).
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.line == 0 {
            return self.reason.fmt(formatter);
        }
        let text = bn_catalog::fill(
            "modules",
            "binding.error.line",
            &[("line", &self.line), ("reason", &self.reason)],
        );
        formatter.write_str(&text)
    }
}

impl std::error::Error for BindingError {}

impl BindingTable {
    /// Reads a descriptor.
    ///
    /// # Errors
    ///
    /// A [`BindingError`] naming the first faulty line.
    pub fn parse(text: &str) -> Result<Self, BindingError> {
        parse::parse_descriptor(text)
    }

    /// The binding of `member` (`Class.Member`), if the library binds it.
    #[must_use]
    pub fn member(&self, member: &str) -> Option<&MemberBinding> {
        self.members.get(member)
    }

    /// The zero-based static index of `member` in declaration/sorted order.
    #[must_use]
    pub fn member_id(&self, member: &str) -> Option<u16> {
        self.members
            .keys()
            .position(|k| k == member)
            .and_then(|idx| u16::try_from(idx).ok())
    }

    /// Looks up a member by its static index.
    #[must_use]
    pub fn member_by_id(&self, id: u16) -> Option<(&str, &MemberBinding)> {
        self.members
            .iter()
            .nth(id as usize)
            .map(|(name, binding)| (name.as_str(), binding))
    }

    /// The handle hooks of `class`, if its objects are counted handles.
    #[must_use]
    pub fn handle(&self, class: &str) -> Option<&HandleBinding> {
        self.handles.get(class)
    }

    /// Whether a call of `symbol` takes the library context as its first argument.
    /// Only version 0 does. The symbol has to be one this descriptor names.
    #[must_use]
    pub fn passes_context(&self, symbol: &str) -> bool {
        self.abi == Some(0)
            && self.members.values().any(
                |member| matches!(member, MemberBinding::Native(native) if native.symbol == symbol),
            )
    }
}

/// A record word and its field count, the word included.
type RecordShape = (&'static str, usize);

#[cfg(test)]
#[path = "binding_tests.rs"]
mod tests;

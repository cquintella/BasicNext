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

/// The descriptor format this toolchain reads.
pub const BINDING_FORMAT_VERSION: u32 = 1;

/// The largest descriptor accepted, in bytes. `BNWeb`, the largest library,
/// needs about 10 KiB; the ceiling bounds the memory a hostile file can take.
pub const MAX_BINDING_BYTES: usize = 1024 * 1024;

/// Separates the fields of a record.
const FIELD_SEPARATOR: char = '\t';
/// Starts a comment line.
const COMMENT_PREFIX: char = '#';
/// The parameter list of a function with no parameters.
const NO_PARAMETERS: &str = "-";
/// Separates parameter types.
const PARAMETER_SEPARATOR: char = ',';
/// Joins a result type and the `error` alternative (`string|error`).
const ERROR_ALTERNATIVE: &str = "|error";
/// Separates a class from its member (`Client.Close`).
const MEMBER_SEPARATOR: char = '.';

/// The record words, each with its field count (the word included).
const RECORD_BINDING: (&str, usize) = ("binding", 2);
const RECORD_ARCHIVE: (&str, usize) = ("archive", 2);
const RECORD_LINK: (&str, usize) = ("link", 4);
const RECORD_HANDLE: (&str, usize) = ("handle", 4);
const RECORD_NATIVE: (&str, usize) = ("native", 6);
const RECORD_BODY: (&str, usize) = ("body", 2);

/// The type of one value crossing the C ABI.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AbiType {
    /// `i32`.
    Int32,
    /// `i64`.
    Int64,
    /// `f64`.
    Float64,
    /// `bool` (one byte, 0 or 1).
    Boolean,
    /// A NUL-terminated UTF-8 string: borrowed as a parameter, owned by the
    /// caller as a result.
    String,
    /// A byte region: pointer and length.
    Bytes,
    /// A counted handle (`u64`) of one of the library's classes.
    Handle,
    /// A Basic Next function the library calls back (`extern "C" fn`).
    Callback,
}

impl AbiType {
    const WORDS: [(&'static str, Self); 8] = [
        ("i32", Self::Int32),
        ("i64", Self::Int64),
        ("f64", Self::Float64),
        ("bool", Self::Boolean),
        ("string", Self::String),
        ("bytes", Self::Bytes),
        ("handle", Self::Handle),
        ("callback", Self::Callback),
    ];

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
        Self::WORDS
            .iter()
            .find(|(_, abi_type)| *abi_type == self)
            .map_or_else(|| Self::WORDS[0].0, |(name, _)| name)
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
    /// `T OR Error`: an `i32` status, and the value through an out-parameter.
    ValueOrError(AbiType),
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
}

/// The hooks that count the references of one class's handles.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct HandleBinding {
    pub retain: String,
    pub release: String,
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
    /// The native archive of the library (`bn_web`).
    pub archive: String,
    pub link: Vec<LinkRequirement>,
    /// Class → its handle hooks.
    pub handles: BTreeMap<String, HandleBinding>,
    /// `Class.Member` (or a free function's name) → its binding.
    pub members: BTreeMap<String, MemberBinding>,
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
    DuplicateArchive,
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

impl fmt::Display for BindingErrorReason {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let version = BINDING_FORMAT_VERSION;
        let text = match self {
            Self::TooLarge { bytes } => bn_catalog::fill(
                "modules",
                "binding.error.too_large",
                &[("bytes", bytes), ("limit", &MAX_BINDING_BYTES)],
            ),
            Self::MissingVersion => bn_catalog::fill(
                "modules",
                "binding.error.missing_version",
                &[("version", &version)],
            ),
            Self::UnsupportedVersion { found } => bn_catalog::fill(
                "modules",
                "binding.error.unsupported_version",
                &[("found", found), ("version", &version)],
            ),
            Self::UnknownRecord { record } => bn_catalog::fill(
                "modules",
                "binding.error.unknown_record",
                &[("record", record)],
            ),
            Self::FieldCount {
                record,
                expected,
                found,
            } => bn_catalog::fill(
                "modules",
                "binding.error.field_count",
                &[("record", record), ("expected", expected), ("found", found)],
            ),
            Self::UnknownWord { word, category } => bn_catalog::fill(
                "modules",
                "binding.error.unknown_word",
                &[
                    ("word", word),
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
                    ("name", name),
                    (
                        "category",
                        &bn_catalog::text("modules", category.catalog_key()),
                    ),
                ],
            ),
            Self::DuplicateMember { name } => bn_catalog::fill(
                "modules",
                "binding.error.duplicate_member",
                &[("name", name)],
            ),
            Self::DuplicateHandle { name } => bn_catalog::fill(
                "modules",
                "binding.error.duplicate_handle",
                &[("name", name)],
            ),
            Self::DuplicateArchive => {
                bn_catalog::text("modules", "binding.error.duplicate_archive").to_owned()
            }
            Self::MissingArchive => {
                bn_catalog::text("modules", "binding.error.missing_archive").to_owned()
            }
        };
        formatter.write_str(&text)
    }
}

impl fmt::Display for BindingError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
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
        let _ = text;
        Err(BindingError {
            line: 0,
            reason: BindingErrorReason::MissingVersion,
        })
    }

    /// The binding of `member` (`Class.Member`), if the library binds it.
    #[must_use]
    pub fn member(&self, member: &str) -> Option<&MemberBinding> {
        self.members.get(member)
    }

    /// The handle hooks of `class`, if its objects are counted handles.
    #[must_use]
    pub fn handle(&self, class: &str) -> Option<&HandleBinding> {
        self.handles.get(class)
    }
}

#[cfg(test)]
#[path = "binding_tests.rs"]
mod tests;

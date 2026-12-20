//! Runtime value representation shared by the interpreter and host adapters.

use std::sync::Arc;

use bn_types::{FloatType, IntegerType};

pub type SharedString = Arc<str>;

#[must_use]
pub fn shared_string(value: impl Into<SharedString>) -> SharedString {
    value.into()
}

/// Interpreter-private positional storage for a validated BN record/class value.
///
/// Field spellings and IR identities deliberately do not enter this crate: the
/// frontend resolves them to checked slots before execution.
/// A `STRUCT` value. Its fields are shared copy-on-write: copying a record is
/// cheap, and a write through `get_mut` or `replace` copies the fields only
/// while another copy still shares them (0.7.md, "Values and copies").
#[derive(Clone, Debug)]
pub struct RecordValue {
    type_name: SharedString,
    fields: Arc<Vec<Value>>,
}

impl RecordValue {
    #[must_use]
    pub fn new(type_name: impl Into<SharedString>, fields: Vec<Value>) -> Self {
        Self {
            type_name: type_name.into(),
            fields: Arc::new(fields),
        }
    }

    #[must_use]
    pub fn type_name(&self) -> &SharedString {
        &self.type_name
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.fields.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.fields.is_empty()
    }

    #[must_use]
    pub fn get(&self, slot: usize) -> Option<&Value> {
        self.fields.get(slot)
    }

    pub fn get_mut(&mut self, slot: usize) -> Option<&mut Value> {
        Arc::make_mut(&mut self.fields).get_mut(slot)
    }

    pub fn replace(&mut self, slot: usize, value: Value) -> Option<Value> {
        Arc::make_mut(&mut self.fields)
            .get_mut(slot)
            .map(|field| std::mem::replace(field, value))
    }

    #[must_use]
    pub fn iter(&self) -> impl ExactSizeIterator<Item = &Value> {
        self.fields.iter()
    }

    pub fn iter_mut(&mut self) -> impl ExactSizeIterator<Item = &mut Value> {
        Arc::make_mut(&mut self.fields).iter_mut()
    }

    #[must_use]
    pub fn into_fields(self) -> Box<[Value]> {
        Arc::try_unwrap(self.fields)
            .unwrap_or_else(|shared| (*shared).clone())
            .into_boxed_slice()
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub struct Handle {
    pub slot: u32,
    pub generation: u32,
}

impl Handle {
    #[must_use]
    pub const fn new(slot: u32, generation: u32) -> Self {
        Self { slot, generation }
    }

    #[must_use]
    pub const fn slot(self) -> u32 {
        self.slot
    }

    #[must_use]
    pub const fn generation(self) -> u32 {
        self.generation
    }
}

#[derive(Clone, Debug)]
pub enum Value {
    Integer(i128, IntegerType),
    Float(f64, FloatType),
    Boolean(bool),
    String(SharedString),
    /// A vector value, shared copy-on-write: a copy shares the elements, and
    /// `Arc::make_mut` copies them before a write while another copy shares them
    /// (0.7.md, "Values and copies").
    Vector(Arc<Vec<Value>>),
    Function(SharedString),
    Type(SharedString),
    Null,
    NotAvailable,
    EndOfFile,
    /// A BN `Error` (language/0.7/error.md). Build with [`Value::error`].
    /// `Operation` and `Cause` sit behind one pointer to keep `Value` within
    /// its size budget.
    Error {
        code: i32,
        message: SharedString,
        detail: Option<Arc<ErrorDetail>>,
    },
    HostConsole,
    HostArgs,
    TcpStream(u64),
    TcpListener(u64),
    UdpSocket(u64),
    File(u64),
    Handle {
        type_name: SharedString,
    },
    Record {
        record: RecordValue,
    },
    Object {
        handle: Handle,
        class: SharedString,
    },
    Pointer {
        handle: Handle,
        element: u32,
    },
    Date(i32),
    Time(u32),
    TimeZone(SharedString),
    /// A counted handle of a library on the generic binding path: `class`
    /// names the library module and the handle class (one shared
    /// [`LibraryClass`], kept out of line so `Value` stays within its size
    /// budget), and `id` is the library's own handle. The core counts it
    /// through the descriptor's retain and release hooks; it names no library.
    LibraryHandle {
        class: Arc<LibraryClass>,
        id: u64,
    },
}

/// The library and the class of a [`Value::LibraryHandle`]: `provider` is the
/// library module (`BNAbiShapes`), `kind` the class its binding descriptor
/// names in a `handle` record (`Counter`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LibraryClass {
    pub provider: SharedString,
    pub kind: SharedString,
}

/// Immutable metadata of an `Error`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ErrorDetail {
    pub domain: SharedString,
    pub operation: SharedString,
    pub cause: SharedString,
}

impl Value {
    /// A library handle of class `kind` from library module `provider`.
    #[must_use]
    pub fn library_handle(provider: SharedString, kind: SharedString, id: u64) -> Self {
        Self::LibraryHandle {
            class: Arc::new(LibraryClass { provider, kind }),
            id,
        }
    }
}

impl Value {
    /// A vector value holding `elements`.
    #[must_use]
    pub fn vector(elements: Vec<Value>) -> Self {
        Self::Vector(Arc::new(elements))
    }

    /// An `Error` with `code` and `message`. `Operation` and `Cause` stay
    /// empty until the producer's domain supplies them.
    #[must_use]
    pub const fn error(code: i32, message: SharedString) -> Self {
        Self::Error {
            code,
            message,
            detail: None,
        }
    }
}

impl Value {
    /// An error from a core or HOST operation.
    #[must_use]
    pub fn error_report(code: i32, operation: &str, message: String, cause: String) -> Self {
        Self::domain_error(
            bn_types::error_codes::core_domain(operation),
            code,
            operation,
            message,
            cause,
        )
    }

    #[must_use]
    pub fn domain_error(
        domain: impl Into<SharedString>,
        code: i32,
        operation: impl Into<SharedString>,
        message: impl Into<SharedString>,
        cause: impl Into<SharedString>,
    ) -> Self {
        Self::Error {
            code,
            message: message.into(),
            detail: Some(Arc::new(ErrorDetail {
                domain: domain.into(),
                operation: operation.into(),
                cause: cause.into(),
            })),
        }
    }
}

/// `Error.Operation` and `Error.Cause` of an error's detail (empty without).
#[must_use]
pub fn error_detail_field(detail: Option<&ErrorDetail>, cause: bool) -> SharedString {
    detail.map_or_else(
        || SharedString::from(""),
        |detail| {
            if cause {
                std::sync::Arc::clone(&detail.cause)
            } else {
                std::sync::Arc::clone(&detail.operation)
            }
        },
    )
}

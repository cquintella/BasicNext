#![allow(
    clippy::panic,
    clippy::expect_used,
    clippy::string_slice,
    clippy::let_underscore_must_use,
    clippy::allow_attributes_without_reason,
    unreachable_pub,
    reason = "third-tier lint"
)]

pub use bn_diag as diagnostic;
pub use bn_source as source;
pub use bn_types as types;

pub mod ast;
pub mod binding_resolve;
pub mod binding_scopes;
pub mod editor_cache;
pub mod frontend_session;
mod host_spec;
pub use host_spec::{host_capability_names, host_member_names, host_operation_names};
pub mod keyword_registry;
pub mod lexer;
mod module_binding;
pub mod module_graph;
pub mod parser;
pub mod prepare;
pub mod semantic;
pub mod session;
mod stack;
pub use session::{
    ClassifiedToken, ClassifiedTokenKind, LAST_VALUE, PreparedSubmission, SessionAccumulator,
    SubmissionCompleteness, SubmissionKind, classify_submission,
};
mod tested_names;
pub mod token;
mod type_syntax;
pub(crate) mod use_version;
pub mod watch;

#[path = "lowering.rs"]
pub mod lowering;

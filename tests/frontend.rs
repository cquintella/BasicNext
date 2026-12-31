//! Shared frontend and validated IR regression tests.

#![allow(
    clippy::panic,
    clippy::expect_used,
    clippy::string_slice,
    clippy::let_underscore_must_use,
    clippy::allow_attributes_without_reason,
    unreachable_pub,
    reason = "integration tests and test helpers"
)]

#[path = "support/mod.rs"]
mod support;

#[path = "support/migration_target.rs"]
mod migration_target;

#[test]
fn migrated_frontend_tests_match_the_ledger() {
    migration_target::assert_matches_ledger("frontend");
}

#[path = "frontend/async_disambiguation.rs"]
mod async_disambiguation;
#[path = "frontend/async_return_types.rs"]
mod async_return_types;
#[path = "frontend/await_disambiguation.rs"]
mod await_disambiguation;
#[path = "frontend/compound_assignment.rs"]
mod compound_assignment;
#[path = "frontend/constructor_return_type_rejected.rs"]
mod constructor_return_type_rejected;
#[path = "frontend/core_type_names.rs"]
mod core_type_names;
#[path = "frontend/diagnostic_codes.rs"]
mod diagnostic_codes;
#[path = "frontend/grammar_conformance.rs"]
mod grammar_conformance;
#[path = "frontend/host_fs_directories.rs"]
mod host_fs_directories;
#[path = "frontend/imported_interface_signature.rs"]
mod imported_interface_signature;
#[path = "frontend/inexact_integer_literal.rs"]
mod inexact_integer_literal;
#[path = "frontend/ir.rs"]
mod ir;
#[path = "frontend/ir_names.rs"]
mod ir_names;
#[path = "frontend/lexer.rs"]
mod lexer;
#[path = "frontend/loop_scope.rs"]
mod loop_scope;
#[path = "frontend/module_graph.rs"]
mod module_graph;
#[path = "frontend/narrowing_scope.rs"]
mod narrowing_scope;
#[path = "frontend/native_member_fixtures.rs"]
mod native_member_fixtures;
#[path = "frontend/new_disambiguation.rs"]
mod new_disambiguation;
#[path = "frontend/numeric_literal_range.rs"]
mod numeric_literal_range;
#[path = "frontend/open_parameter.rs"]
mod open_parameter;
#[path = "frontend/parameter_help.rs"]
mod parameter_help;
#[path = "frontend/parser.rs"]
mod parser;
#[path = "frontend/precedence.rs"]
mod precedence;
#[path = "frontend/semantic.rs"]
mod semantic;
#[path = "frontend/u1.rs"]
mod u1;
#[path = "frontend/unused_struct_field.rs"]
mod unused_struct_field;
#[path = "frontend/validated_ir.rs"]
mod validated_ir;

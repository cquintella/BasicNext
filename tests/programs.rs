//! Programs and cross-backend parity tests.

#![allow(
    clippy::uninlined_format_args,
    clippy::panic,
    clippy::expect_used,
    clippy::string_slice,
    clippy::let_underscore_must_use,
    clippy::allow_attributes_without_reason,
    unreachable_pub,
    reason = "integration tests and test helpers"
)]

#[path = "support/finished_tasks.rs"]
mod finished_tasks;
#[path = "support/migration_target.rs"]
mod migration_target;
#[cfg(unix)]
#[path = "support/pty.rs"]
mod pty;
#[cfg(unix)]
#[path = "support/resident.rs"]
mod resident;
#[path = "support/mod.rs"]
pub(crate) mod support;

#[test]
fn migrated_programs_tests_match_the_ledger() {
    migration_target::assert_matches_ledger("programs");
}

#[test]
fn use_version_directive_warns_alike() {
    use_version::run_use_version_directive_warns_alike();
}

#[path = "programs/abi_c_library.rs"]
mod abi_c_library;
#[path = "programs/abi_version.rs"]
mod abi_version;
#[path = "programs/async_modifier.rs"]
mod async_modifier;
#[path = "programs/binding_carried.rs"]
mod binding_carried;
#[path = "programs/bnmath_angles.rs"]
mod bnmath_angles;
#[path = "programs/cli_snapshots.rs"]
mod cli_snapshots;
#[path = "programs/closed_diagnostics.rs"]
mod closed_diagnostics;
#[path = "programs/closed_pipe.rs"]
mod closed_pipe;
#[path = "programs/compiler_parity.rs"]
mod compiler_parity;
#[path = "programs/compound_assignment.rs"]
mod compound_assignment;
#[path = "programs/computed_dimensions.rs"]
mod computed_dimensions;
#[path = "programs/conformance.rs"]
mod conformance;
#[path = "programs/copy_end.rs"]
mod copy_end;
#[path = "programs/core_case_removed.rs"]
mod core_case_removed;
#[path = "programs/core_val_and_str.rs"]
mod core_val_and_str;
#[path = "programs/destructor_stop.rs"]
mod destructor_stop;
#[path = "programs/destructuring.rs"]
mod destructuring;
#[path = "programs/diagnostic_codes.rs"]
mod diagnostic_codes;
#[path = "programs/dynamic_return_types.rs"]
mod dynamic_return_types;
#[path = "programs/entry_point.rs"]
mod entry_point;
#[path = "programs/eprint.rs"]
mod eprint;
#[path = "programs/exec_children_end.rs"]
mod exec_children_end;
#[path = "programs/exec_sandbox.rs"]
mod exec_sandbox;
#[path = "programs/exec_signal_child.rs"]
mod exec_signal_child;
#[path = "programs/float32_literals.rs"]
mod float32_literals;
#[path = "programs/for_each_open_length.rs"]
mod for_each_open_length;
#[path = "programs/fs_directories_policy.rs"]
mod fs_directories_policy;
#[path = "programs/host_handle_release.rs"]
mod host_handle_release;
#[path = "programs/host_out_slots.rs"]
mod host_out_slots;
#[path = "programs/host_registry.rs"]
mod host_registry;
#[path = "programs/host_without_import.rs"]
mod host_without_import;
#[path = "programs/imported_subclass_assignability.rs"]
mod imported_subclass_assignability;
#[path = "programs/imported_type_names.rs"]
mod imported_type_names;
#[path = "programs/library_call_site.rs"]
mod library_call_site;
#[path = "programs/library_dispatch.rs"]
mod library_dispatch;
#[path = "programs/library_path.rs"]
mod library_path;
#[path = "programs/literal_in_alternative.rs"]
mod literal_in_alternative;
#[path = "programs/local_names.rs"]
mod local_names;
#[path = "programs/loop_scope.rs"]
mod loop_scope;
#[path = "programs/math_expressions.rs"]
mod math_expressions;
#[path = "programs/narrowing.rs"]
mod narrowing;
#[path = "programs/native_handle_interface.rs"]
mod native_handle_interface;
#[path = "programs/native_without_library.rs"]
mod native_without_library;
#[path = "programs/nesting_limits.rs"]
mod nesting_limits;
#[path = "programs/opaque_widening.rs"]
mod opaque_widening;
#[path = "programs/parity.rs"]
mod parity;
#[path = "programs/parity_regressions.rs"]
mod parity_regressions;
#[path = "programs/pointer_alternative_index.rs"]
mod pointer_alternative_index;
#[path = "programs/pointer_vector_or_error.rs"]
mod pointer_vector_or_error;
#[path = "programs/print_vectors.rs"]
mod print_vectors;
#[path = "programs/printed_class_names.rs"]
mod printed_class_names;
#[path = "programs/runtime_locks.rs"]
mod runtime_locks;
#[path = "programs/same_element_vectors.rs"]
mod same_element_vectors;
#[path = "programs/sandbox_outside.rs"]
mod sandbox_outside;
#[path = "programs/signed_zero.rs"]
mod signed_zero;
#[path = "programs/source_limits.rs"]
mod source_limits;
#[path = "programs/spec_0_6_5_s13.rs"]
mod spec_0_6_5_s13;
#[path = "programs/struct_vector_literals.rs"]
mod struct_vector_literals;
#[path = "programs/task_diagnostics.rs"]
mod task_diagnostics;
#[path = "programs/task_parity.rs"]
mod task_parity;
#[path = "programs/temporal_failures.rs"]
mod temporal_failures;
#[path = "programs/unsupported_call_shape.rs"]
mod unsupported_call_shape;
#[path = "programs/use_version.rs"]
mod use_version;
#[path = "programs/vector_alternatives.rs"]
mod vector_alternatives;
#[path = "programs/vector_dimension_literals.rs"]
mod vector_dimension_literals;
#[path = "programs/vector_lengths.rs"]
mod vector_lengths;
#[path = "programs/vector_rows.rs"]
mod vector_rows;

//! Compare one migrated Cargo test binary with its ledger destinations.

use std::{collections::BTreeSet, fs, path::Path, process::Command};

fn listed_tests(target: &str, ignored_only: bool) -> BTreeSet<String> {
    let mut command = Command::new(std::env::current_exe().expect("test executable"));
    command.args(["--list", "--format", "terse"]);
    if ignored_only {
        command.arg("--ignored");
    }
    let output = command.output().expect("list tests");
    assert!(output.status.success(), "{output:?}");
    String::from_utf8(output.stdout)
        .expect("UTF-8 test listing")
        .lines()
        .filter_map(|line| line.strip_suffix(": test"))
        .map(|name| format!("bn::test/{target}::{name}"))
        .collect()
}

pub fn assert_matches_ledger(target: &str) {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let ledger =
        fs::read_to_string(root.join("tests/migration-ledger.csv")).expect("migration ledger");
    let mut mapped = BTreeSet::new();
    let mut ignored = BTreeSet::new();
    for line in ledger.lines().skip(1) {
        let fields = line.split("\",\"").collect::<Vec<_>>();
        assert!(fields.len() >= 7, "malformed ledger row: {line}");
        if fields[4] != target {
            continue;
        }
        if fields[6].trim_end_matches('"') != "migrated" {
            continue;
        }
        let destination = fields[5];
        assert!(
            mapped.insert(destination.to_owned()),
            "duplicate destination: {destination}"
        );
        if line.ends_with(",true") {
            ignored.insert(destination.to_owned());
        }
    }
    #[cfg(not(unix))]
    for unix_only in [
        "bn::test/programs::binding_carried::binding_carried_an_endless_descriptor_stops_both_backends",
        "bn::test/execute::host_exec::host_exec_e11_signal_termination_negative_return_code",
        "bn::test/programs::compress_policy::bncompress_never_writes_through_a_symlink_on_both_backends",
        "bn::test/programs::fs_directories_policy::directory_operations_obey_every_policy_on_both_backends",
        "bn::test/programs::fs_directories_policy::sandbox_is_the_directory_of_the_program_on_every_backend",
        "bn::test/programs::host_registry::config_shared_lock_follows_the_group_and_mode_of_the_file",
        "bn::test/programs::host_registry::config_shared_lock_leaves_another_private_file_private",
        "bn::test/programs::host_registry::config_shared_lock_that_cannot_be_opened_is_an_io_error",
        "bn::test/programs::host_registry::host_config_registry_set_checks_the_resolved_symlink_target",
        "bn::test/programs::closed_pipe::a_program_whose_output_nobody_reads_ends_on_both_backends",
        "bn::test/programs::closed_pipe::a_write_to_a_pipe_without_reader_is_an_error_under_bnc",
        "bn::test/programs::closed_pipe::a_write_to_a_pipe_without_reader_is_an_error_under_bni",
        "bn::test/programs::exec_signal_child::a_signal_restores_the_terminal_and_ends_the_exec_child",
        "bn::test/programs::exec_signal_child::a_signal_sent_twice_ends_the_exec_child",
        "bn::test/programs::exec_signal_child::a_signal_that_ends_a_compiled_program_ends_its_exec_child",
        "bn::test/programs::exec_signal_child::a_signal_that_ends_the_interpreter_ends_its_exec_child",
        "bn::test/programs::host_handle_release::a_compiled_loop_of_exec_runs_keeps_memory_flat",
        "bn::test/programs::host_handle_release::exec_results_and_address_lists_keep_their_counts_on_both_backends",
        "bn::test/programs::crypto_handle_release::a_compiled_loop_of_crypto_handles_keeps_memory_flat",
        "bn::test/programs::library_handle_release::a_compiled_loop_of_library_handles_keeps_memory_flat",
        "bn::test/programs::compiler_parity::env_value_not_utf8_is_invalid_utf8_on_both_backends",
        "bn::test/programs::parity::console_size_uses_stdout_when_stdin_is_piped",
        "bn::test/programs::parity_regressions::the_end_of_an_async_task_closes_its_files",
        "bn::test/programs::web_static_policy::a_static_mount_refuses_a_fifo_and_paths_outside_the_read_root",
        "bn::test/programs::web_static_policy::a_static_mount_refuses_a_fifo_and_paths_outside_the_read_root_on_bnc",
        "bn::test/values::ownership_matrix::native_ownership_runs_clean_under_address_sanitizer",
        "bn::test/values::same_element_storage::a_place_releases_the_member_it_held",
        "bn::test/values::same_element_storage::no_read_leaves_the_member_held",
        "bn::test/values::ownership_matrix::native_strings_leave_no_buffer_behind",
        "bn::test/values::value_matrix::native_values_run_clean_under_address_sanitizer",
        "bn::test/values::vector_matrix::address_sanitizer_finds_no_fault_in_the_matrix",
        "bn::test/values::vector_matrix::address_sanitizer_finds_no_fault_in_the_dimension_cells",
        "bn::test/values::vector_matrix::address_sanitizer_finds_no_fault_in_the_computed_cells",
        "bn::test/values::vector_matrix::the_sanitizer_reports_a_generated_read_of_a_released_buffer",
        "bn::test/values::vector_matrix::a_planted_wrong_copy_is_reported_on_every_mode",
        "bn::test/values::vector_differential::a_planted_use_after_release_is_stopped_by_the_runtime_with_its_seed",
    ] {
        mapped.remove(unix_only);
        ignored.remove(unix_only);
    }
    #[cfg(not(target_os = "macos"))]
    for macos_only in [
        "bn::test/programs::copy_end::the_storage_of_a_finished_task_is_reclaimed",
        "bn::test/programs::exec_sandbox::a_program_starts_another_where_its_descriptors_are_withheld",
    ] {
        mapped.remove(macos_only);
        ignored.remove(macos_only);
    }
    assert!(!mapped.is_empty(), "no mapped tests for {target}");
    assert_eq!(
        mapped,
        listed_tests(target, false),
        "{target} identity drift"
    );
    assert_eq!(
        ignored,
        listed_tests(target, true),
        "{target} ignored identity drift"
    );
}

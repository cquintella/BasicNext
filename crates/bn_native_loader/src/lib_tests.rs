use super::*;

#[test]
fn target_dir_and_library_info_symbol_follow_conventions() {
    let target = host_target_dir();
    assert!(
        target.contains('-'),
        "target dir must be <os>-<arch>: {target}"
    );
    assert_eq!(library_info_symbol("bn_abi_c"), "bn_abi_c_library_info");
    assert_eq!(library_info_symbol("test_lib"), "bn_test_lib_library_info");
}

#[test]
fn invalid_archive_names_are_refused() {
    let request = ProviderRequest {
        archive: "../escape",
        expected_abi: bn_abi::ABI_VERSION,
        expected_hash: [0u8; 32],
        required_symbols: &[],
    };
    let refusal = load_provider(None, &[], LibraryOrigin::HomeAndConfigured, &request)
        .expect_err("path traversal must fail");
    assert!(matches!(refusal, LoadRefusal::InvalidArchiveName { .. }));
    let line = format_diagnostic(&refusal);
    assert!(line.starts_with("error[LIBRARY_LOAD_REFUSED]: "), "{line}");
}

#[test]
fn unserved_expected_abi_is_refused_before_searching_roots() {
    let request = ProviderRequest {
        archive: "bn_probe",
        expected_abi: bn_abi::ABI_VERSION + 1,
        expected_hash: [0u8; 32],
        required_symbols: &[],
    };
    let refusal = load_provider(None, &[], LibraryOrigin::HomeAndConfigured, &request)
        .expect_err("newer ABI must fail");
    assert!(matches!(
        refusal,
        LoadRefusal::UnservedAbi {
            found: 1,
            expected: 1,
            host: 0,
            ..
        }
    ));
}

#[test]
fn a_host_serves_every_stable_version_up_to_its_own() {
    let served = bn_abi::abi_served_by;
    assert!(served(2, 1), "an older library loads in a newer host");
    assert!(served(2, 2));
    assert!(!served(2, 3), "a newer library does not load");
    assert!(served(0, 0));
    assert!(!served(1, 0), "version 0 is served by a host of version 0");
    assert!(!served(0, 1));
}

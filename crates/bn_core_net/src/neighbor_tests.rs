use super::complete_neighbor_line;

#[test]
fn parses_complete_arp_and_ndp_lines_only() {
    assert!(complete_neighbor_line(
        "? (192.0.2.1) at aa:bb:cc:dd:ee:ff on en0",
        "192.0.2.1"
    ));
    assert!(complete_neighbor_line(
        "fe80::1 (fe80::1) at aa:bb:cc:dd:ee:ff on en0",
        "fe80::1"
    ));
    assert!(!complete_neighbor_line(
        "? (192.0.2.1) at (incomplete) on en0",
        "192.0.2.1"
    ));
    assert!(!complete_neighbor_line(
        "? (192.0.2.2) at aa:bb:cc:dd:ee:ff on en0",
        "192.0.2.1"
    ));
}

#[test]
fn resolve_trusted_program_rejects_untrusted_names_and_paths() {
    assert!(super::resolve_trusted_program("sh").is_none());
    assert!(super::resolve_trusted_program("evil").is_none());
    assert!(super::resolve_trusted_program("../arp").is_none());
    #[cfg(target_os = "macos")]
    {
        assert!(super::resolve_trusted_program("arp").is_some());
        assert!(super::resolve_trusted_program("ndp").is_some());
    }
}

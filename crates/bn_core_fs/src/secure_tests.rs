use super::is_private;

#[test]
fn only_owner_bits_are_private() {
    for mode in [0o700, 0o600, 0o400, 0o40_700] {
        assert!(is_private(mode), "{mode:o}");
    }
    for mode in [0o710, 0o701, 0o640, 0o604, 0o666, 0o2770] {
        assert!(!is_private(mode), "{mode:o}");
    }
}

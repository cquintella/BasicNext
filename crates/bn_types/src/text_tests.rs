use super::{boolean, error, float, integer, is_timezone_id};

#[test]
fn timezone_ids_follow_the_canonical_form() {
    for valid in [
        "UTC",
        "America/Sao_Paulo",
        "Etc/GMT+3",
        "America/Argentina/Buenos_Aires",
    ] {
        assert!(is_timezone_id(valid), "{valid}");
    }
    for invalid in [
        "",
        "Utc",
        "Europe",
        "Europe/",
        "/Paris",
        "Europe/9x",
        "Europe/Pa ris",
    ] {
        assert!(!is_timezone_id(invalid), "{invalid}");
    }
}
use crate::FloatType::{Float32, Float64};

#[test]
fn scalar_text_matches_the_print_contract() {
    assert_eq!(integer(-42), "-42");
    assert_eq!(float(2.0, Float64), "2.0");
    assert_eq!(float(0.1 + 0.2, Float64), "0.30000000000000004");
    assert_eq!(float(-2.5, Float64), "-2.5");
    assert_eq!(float(f64::NAN, Float64), "NAN");
    assert_eq!(float(f64::NEG_INFINITY, Float64), "-INF");
    assert_eq!(float(f64::from(0.1_f32), Float32), "0.1");
    assert_eq!(float(f64::from(16_777_216_f32), Float32), "16777216.0");
    assert_eq!(boolean(true), "TRUE");
    assert_eq!(
        error(
            2,
            "HOST.FileSystem.Open",
            "cannot open \"a\" for READ",
            "not found"
        ),
        "Error 2 in HOST.FileSystem.Open: cannot open \"a\" for READ (cause: not found)"
    );
    assert_eq!(error(1, "", "failed", ""), "Error 1: failed");
}

#[test]
fn a_class_prints_its_short_name_or_the_secret_mask() {
    for (class, text) in [
        ("Thing", "Thing"),
        ("#0.Thing", "Thing"),
        ("BNCrypto.SecretKey", "***"),
        ("#3.PrivateKey", "***"),
        ("Secret", "***"),
        ("SecretKeys", "SecretKeys"),
    ] {
        assert_eq!(super::class_name(class), text, "{class}");
    }
    for (name, text) in [
        ("#12.Point", "Point"),
        ("Point", "Point"),
        ("HOST.Net.Address", "HOST.Net.Address"),
        ("#broken", "#broken"),
    ] {
        assert_eq!(super::declared_name(name), text, "{name}");
    }
}

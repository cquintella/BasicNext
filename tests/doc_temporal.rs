//! The core temporal contract is readable without a standard module.

const CONTRACT: &str = include_str!("../language/0.7/temporal.md");

#[test]
fn core_temporal_contract_has_no_library_conversion_signatures() {
    for (line_index, line) in CONTRACT.lines().enumerate() {
        assert!(
            !line.contains("BNMath."),
            "language/0.7/temporal.md:{}: a library conversion belongs in its module contract: {line}",
            line_index + 1
        );
    }
}

#[test]
fn core_temporal_contract_defines_construction_and_timezone_operations() {
    for name in [
        "Date.Parse",
        "Time.Parse",
        "TimeZone.Parse",
        "Timestamp.Parse",
        "Timestamp.Format",
        "TimeZone.Offset",
        "TimeZone.IsDST",
        "Timestamp.AtZone",
        "Timestamp.FromLocal",
    ] {
        assert!(
            CONTRACT.contains(&format!("| `{name}(")),
            "language/0.7/temporal.md: missing built-in signature for {name}"
        );
    }
}

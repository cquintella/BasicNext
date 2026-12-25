//! The Error contract specifies core behavior independently of library APIs.

const CONTRACT: &str = include_str!("../language/0.7/error.md");

#[test]
fn core_error_contract_leaves_library_outcomes_with_their_owner() {
    for (line_index, line) in CONTRACT.lines().enumerate() {
        for library_detail in [
            "BNCrypto",
            "BNData",
            "BNDispatch",
            "BNJson",
            "BNLog",
            "BNMath",
            "BNSqlite",
            "BNString",
            "BNWeb",
            "error_codes.rs",
            "CSV",
        ] {
            assert!(
                !line.contains(library_detail),
                "language/0.7/error.md:{}: module-specific rule or table location: {line}",
                line_index + 1
            );
        }
    }
}

#[test]
fn core_error_contract_retains_fields_and_call_boundary_rules() {
    for required in [
        "`NEW Error(domain, code, operation, message, cause)`",
        "INVALID_ERROR_ARGUMENT",
        "`Domain` | `STRING`",
        "`CORE.String`",
        "`CORE.Task`",
        "`CORE.Temporal`",
        "`Code` | `INTEGER`",
        "`Operation` | `STRING`",
        "`Message` | `STRING`",
        "`Cause` | `STRING`",
        "every backend and host",
        "HOST.FileSystem",
        "HOST.Net",
        "HOST.Exec",
        "HOST.Env",
        "program's call",
        "LIBRARY_CONTRACT_BROKEN",
        "No default value",
    ] {
        assert!(
            CONTRACT.contains(required),
            "language/0.7/error.md: missing core contract for {required}"
        );
    }
}

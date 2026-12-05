use super::tool_diagnostic;

#[test]
fn tool_diagnostics_render_title_cause_and_help_without_excerpt() {
    let text = tool_diagnostic(
        bn_diag::DiagId::PROCESS_LOG_WRITE,
        "cannot write process log /x: denied",
        bn_diag::Catalog::embedded_global(),
    );
    let mut lines = text.lines();
    assert_eq!(
        lines.next(),
        Some(
            "error[PROCESS_LOG_WRITE]: Cannot write the process log: cannot write process log /x: denied"
        )
    );
    assert!(
        lines
            .next()
            .is_some_and(|line| line.starts_with("  = cause: "))
    );
    assert!(
        lines
            .next()
            .is_some_and(|line| line.starts_with("  = help: "))
    );
    assert!(!text.contains("-->"), "{text}");
}

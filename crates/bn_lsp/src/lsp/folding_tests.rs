use super::*;

#[test]
fn detects_folding_ranges_from_ast() {
    let code = "FUNCTION Calc(x AS INTEGER) AS INTEGER\n    IF x > 0 THEN\n        RETURN x\n    END IF\n    RETURN 0\nEND FUNCTION\n";
    let source = SourceFile::new("calc.bn", code);
    let ranges = compute_folding_ranges(&source);
    assert_eq!(ranges.len(), 2);
    assert_eq!(ranges[0].start_line, 0);
    assert_eq!(ranges[0].end_line, 5);
    assert_eq!(ranges[1].start_line, 1);
    assert_eq!(ranges[1].end_line, 3);
}

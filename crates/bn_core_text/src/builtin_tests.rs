use super::*;

#[test]
fn each_builtin_has_a_cause_and_others_have_none() {
    assert!(!failure_cause(asc_operation()).is_empty());
    assert!(!failure_cause(char_operation()).is_empty());
    assert_ne!(
        failure_cause(asc_operation()),
        failure_cause(char_operation())
    );
    assert_eq!(failure_cause("SampleLib.FromHex"), "");
}

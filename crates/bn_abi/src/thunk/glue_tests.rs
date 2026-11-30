use super::*;

#[test]
fn a_status_decides_success_na_and_failure() {
    assert_eq!(done(0), Ok(Value::None));
    assert_eq!(done(3), Err(Failure { status: 3 }));
    assert_eq!(done_with(0, Value::Int64(4)), Ok(Value::Int64(4)));
    assert_eq!(done_or_na(1, Value::Float64(1.0)), Ok(Value::NotAvailable));
    assert_eq!(done_or_na(0, Value::Float64(1.0)), Ok(Value::Float64(1.0)));
    assert_eq!(
        done_na_or_error(5, 1, Value::Boolean(true)),
        Err(Failure { status: 5 })
    );
    assert_eq!(
        done_na_or_error(0, 1, Value::Int64(1)),
        Ok(Value::NotAvailable)
    );
    assert_eq!(done_na_or_error(0, 0, Value::Int64(1)), Ok(Value::Int64(1)));
    assert!(flag(-1) && !flag(0));
    assert_eq!(
        rejected(),
        Err(Failure {
            status: BN_NULL_ARGUMENT
        })
    );
}

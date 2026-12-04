use super::{RegionFailure, region_length};

const INTEGER_MAX: i128 = 2_147_483_647;

fn failure(code_key: &str, detail_key: &str) -> RegionFailure {
    RegionFailure::new(code_key, detail_key)
}

#[test]
fn a_count_up_to_the_largest_integer_is_made() {
    assert_eq!(region_length(0, 8), Ok(0));
    assert_eq!(region_length(1, 8), Ok(1));
    assert_eq!(region_length(INTEGER_MAX, 1), Ok(2_147_483_647));
}

#[test]
fn a_zero_element_size_is_made() {
    assert_eq!(region_length(INTEGER_MAX, 0), Ok(2_147_483_647));
}

#[test]
fn a_negative_count_is_invalid() {
    let expected = failure("allocation.invalid_code", "allocation.negative");
    assert_eq!(expected.code, "ALLOCATION_SIZE_INVALID");
    assert_eq!(region_length(-1, 8), Err(expected));
    assert_eq!(region_length(i128::MIN, 8), Err(expected));
}

#[test]
fn a_count_above_the_largest_integer_is_too_large() {
    let expected = failure("allocation.too_large_code", "allocation.length_not_integer");
    assert_eq!(expected.code, "ALLOCATION_TOO_LARGE");
    assert_eq!(region_length(INTEGER_MAX + 1, 1), Err(expected));
}

#[test]
fn a_byte_size_past_the_host_limit_is_too_large() {
    let expected = failure("allocation.too_large_code", "allocation.host_limit");
    assert_eq!(expected.code, "ALLOCATION_TOO_LARGE");
    // 2 * 2^62 = 2^63, one past isize::MAX.
    assert_eq!(region_length(2, 1 << 62), Err(expected));
}

#[test]
fn a_byte_size_past_the_address_range_overflows() {
    let expected = failure("allocation.overflow_code", "allocation.byte_overflow");
    assert_eq!(expected.code, "ALLOCATION_SIZE_OVERFLOW");
    // 4 * 2^62 = 2^64, one past u64::MAX.
    assert_eq!(region_length(4, 1 << 62), Err(expected));
}

/// The rule is the count (`0.7.md`, "Pointer region length"): a count above
/// the largest `INTEGER` is `ALLOCATION_TOO_LARGE` whatever its byte size.
#[test]
fn a_count_above_integer_is_too_large_even_when_its_byte_size_overflows() {
    let expected = failure("allocation.too_large_code", "allocation.length_not_integer");
    // 2^63 - 1 elements of 8 bytes do not fit a u64.
    assert_eq!(region_length(i128::from(i64::MAX), 8), Err(expected));
}

#[test]
fn a_count_past_the_address_range_is_too_large() {
    let expected = failure("allocation.too_large_code", "allocation.length_not_integer");
    assert_eq!(region_length(1 << 64, 1), Err(expected));
    assert_eq!(region_length(i128::MAX, u64::MAX), Err(expected));
}

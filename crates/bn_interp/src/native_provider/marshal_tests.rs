// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

use super::*;

fn crossed(number: i128, kind: IntegerType) -> Option<i64> {
    match int_argument(&Value::Integer(number, kind), bn_source::Span::unknown()) {
        Ok(Argument::Int64(bits)) => Some(bits),
        _ => None,
    }
}

/// A literal argument of a native constructor keeps the literal's own kind,
/// so a `UINT64` above the `INT64` maximum crosses as its bits whatever the
/// kind says, as a compiled program passes it.
#[test]
fn an_integer_argument_crosses_as_its_bits_up_to_the_uint64_maximum() {
    for kind in [IntegerType::Int32, IntegerType::Int64, IntegerType::UInt64] {
        assert_eq!(crossed(i128::from(u64::MAX), kind), Some(-1));
        assert_eq!(crossed(i128::from(i64::MAX) + 1, kind), Some(i64::MIN));
        assert_eq!(crossed(7, kind), Some(7));
        assert_eq!(crossed(i128::from(u64::MAX) + 1, kind), None);
        assert_eq!(crossed(i128::from(i64::MIN) - 1, kind), None);
    }
    assert_eq!(
        crossed(i128::from(i64::MIN), IntegerType::Int64),
        Some(i64::MIN)
    );
    assert_eq!(crossed(-1, IntegerType::Int32), Some(-1));
}

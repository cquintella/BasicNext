use super::*;

#[test]
fn ascii_columns_map_one_to_one() {
    let line = "PRINT 42";
    assert_eq!(scalar_to_utf16_col(line, 1), 0);
    assert_eq!(scalar_to_utf16_col(line, 7), 6);
    assert_eq!(utf16_to_scalar_col(line, 0), 1);
    assert_eq!(utf16_to_scalar_col(line, 6), 7);
}

#[test]
fn surrogate_pairs_emojis_advance_two_utf16_units_per_scalar() {
    let line = "LET 🚀 = 1";
    // 'L'=1, 'E'=2, 'T'=3, ' '=4, '🚀'=5, ' '=6
    assert_eq!(scalar_to_utf16_col(line, 1), 0);
    assert_eq!(scalar_to_utf16_col(line, 5), 4);
    // After 🚀 (1 char, 2 utf16 units): character 6 is at utf16 offset 6
    assert_eq!(scalar_to_utf16_col(line, 6), 6);

    // Reverse
    assert_eq!(utf16_to_scalar_col(line, 0), 1);
    assert_eq!(utf16_to_scalar_col(line, 4), 5);
    assert_eq!(utf16_to_scalar_col(line, 6), 6);
}

#[test]
fn embedded_nul_characters_are_preserved() {
    let line = "A\0B";
    assert_eq!(scalar_to_utf16_col(line, 1), 0);
    assert_eq!(scalar_to_utf16_col(line, 2), 1); // at \0
    assert_eq!(scalar_to_utf16_col(line, 3), 2); // at B
    assert_eq!(utf16_to_scalar_col(line, 2), 3);
}

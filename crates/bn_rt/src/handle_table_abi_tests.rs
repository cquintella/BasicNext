use super::GenerationTable;

#[test]
fn a_removed_id_never_reaches_the_value_that_reuses_its_slot() {
    let mut table = GenerationTable::new();
    let first = table.insert("first", 8).expect("insert");
    assert_eq!(table.remove(first), Some("first"));
    let second = table.insert("second", 8).expect("insert again");
    assert_ne!(first, second);
    assert_eq!(table.get(first), None);
    assert_eq!(table.remove(first), None, "a second close finds nothing");
    assert_eq!(table.get(second), Some(&"second"));
    assert!(first > 0 && second > 0);
}

/// A freed slot is reused before the table grows, and a slot whose
/// generation reaches the retired value is never handed out again.
#[test]
fn freed_slots_are_reused_and_retired_slots_are_not() {
    let mut table = GenerationTable::new();
    let first = table.insert(1, 2).expect("first");
    let second = table.insert(2, 2).expect("second");
    assert_eq!(table.remove(first), Some(1));
    let third = table.insert(3, 2).expect("reuses the freed slot");
    assert_eq!(third & super::SLOT_MASK, first & super::SLOT_MASK);
    assert!(table.insert(4, 2).is_none(), "both slots are live");
    table.slots[0].generation = super::RETIRED_GENERATION - 1;
    let last = GenerationTable::<i32>::pack(0, super::RETIRED_GENERATION - 1, 0);
    assert_eq!(table.remove(last), Some(3));
    assert!(table.insert(5, 2).is_none(), "a retired slot is not reused");
    assert_eq!(table.get(second), Some(&2));
}

#[test]
fn the_table_refuses_past_its_ceiling() {
    let mut table = GenerationTable::new();
    assert!(table.insert(1, 1).is_some());
    assert!(table.insert(2, 1).is_none());
}

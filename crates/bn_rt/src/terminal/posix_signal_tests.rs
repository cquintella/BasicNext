use std::sync::atomic::Ordering;

use super::{
    ACTIVE, INACTIVE, KITTY_ACTIVE, RESTORING, STATE, TERMINATING, begin_restore, end_restore,
    kitty_popped, transition,
};

/// What a termination handler finds when it takes the terminal at this point
/// of a restore: whether Kitty is still to be popped.
fn kitty_left_to_a_termination() -> bool {
    KITTY_ACTIVE.load(Ordering::Acquire)
}

/// One test, since the state of the terminal is one for the process.
#[test]
fn kitty_terminal_safety_the_mark_lasts_until_the_mode_is_left() {
    STATE.store(ACTIVE, Ordering::Release);
    KITTY_ACTIVE.store(true, Ordering::Release);
    assert!(begin_restore());
    assert_eq!(STATE.load(Ordering::Acquire), RESTORING);
    assert!(kitty_left_to_a_termination(), "Kitty is not popped yet");
    kitty_popped();
    assert!(!kitty_left_to_a_termination(), "Kitty was popped");
    end_restore();
    assert_eq!(STATE.load(Ordering::Acquire), INACTIVE);

    // A restore that popped nothing leaves no mark to the next one.
    STATE.store(ACTIVE, Ordering::Release);
    KITTY_ACTIVE.store(true, Ordering::Release);
    assert!(begin_restore());
    end_restore();
    assert!(!kitty_left_to_a_termination());

    // A termination that takes over in the middle still finds the mark.
    STATE.store(ACTIVE, Ordering::Release);
    KITTY_ACTIVE.store(true, Ordering::Release);
    assert!(begin_restore());
    assert!(transition(&[RESTORING], TERMINATING));
    assert!(kitty_left_to_a_termination());
    STATE.store(INACTIVE, Ordering::Release);
    KITTY_ACTIVE.store(false, Ordering::Release);
}

use super::Restorers;
use std::sync::Mutex;

static ORDER: Mutex<Vec<&'static str>> = Mutex::new(Vec::new());

fn record(step: &'static str) {
    ORDER.lock().expect("order lock").push(step);
}

fn keyboard() {
    record("keyboard");
}

fn console() {
    record("console");
}

fn second_keyboard() {
    record("second keyboard");
}

#[test]
fn keyboard_mode_is_restored_before_console_output() {
    let restorers = Restorers::new();
    restorers.run();
    assert!(
        ORDER.lock().expect("order lock").is_empty(),
        "nothing registered runs nothing"
    );
    // Registered in the opposite order to the one they must run in.
    restorers.set_console(console);
    restorers.set_keyboard(keyboard);
    restorers.set_keyboard(second_keyboard);
    restorers.run();
    assert_eq!(
        *ORDER.lock().expect("order lock"),
        ["keyboard", "console"],
        "keyboard mode first, then console output; the first registration stays"
    );
}

use super::{Color, colorize};

#[test]
fn success_color_can_be_disabled() {
    assert_eq!(colorize("ok", Color::Never), "ok");
    assert!(colorize("ok", Color::Always).contains("ok"));
}

use super::ConsoleError;
use bn_core_text::console_buffer::{ShadowScreen, nearest_ansi256, write_sgr_color};

fn render_sgr(rgb: u32, foreground: bool, max_colors: i32) -> String {
    let mut buf = Vec::new();
    let _ = write_sgr_color(&mut buf, rgb, foreground, max_colors);
    String::from_utf8(buf).expect("valid ANSI UTF-8")
}

fn brute_force_ansi256(red: u8, green: u8, blue: u8) -> u8 {
    const CUBE: [u8; 6] = [0, 95, 135, 175, 215, 255];
    let dist = |left: (u8, u8, u8), right: (u8, u8, u8)| -> u32 {
        let dr = i32::from(left.0) - i32::from(right.0);
        let dg = i32::from(left.1) - i32::from(right.1);
        let db = i32::from(left.2) - i32::from(right.2);
        u32::try_from(dr * dr + dg * dg + db * db).unwrap_or(u32::MAX)
    };
    let mut best_idx = 16_u8;
    let mut best_dist = u32::MAX;
    for (ri, &rv) in CUBE.iter().enumerate() {
        for (gi, &gv) in CUBE.iter().enumerate() {
            for (bi, &bv) in CUBE.iter().enumerate() {
                let distance = dist((red, green, blue), (rv, gv, bv));
                if distance < best_dist {
                    best_dist = distance;
                    best_idx = u8::try_from(16 + ri * 36 + gi * 6 + bi).unwrap_or(16);
                }
            }
        }
    }
    for gray in 0..24_u8 {
        let level = 8 + gray * 10;
        let distance = dist((red, green, blue), (level, level, level));
        if distance < best_dist {
            best_dist = distance;
            best_idx = 232 + gray;
        }
    }
    best_idx
}

/// Each failure names its identity's schema arguments, which the
/// interpreter and the native site both render (`bn_diag` schemas:
/// `DETAIL`, `INDEX_OUT_OF_BOUNDS`, `LEGACY_MESSAGE`, `OPERATION`).
#[test]
fn failures_carry_the_facts_of_their_identity() {
    let failure = ConsoleError::OutOfBounds {
        column: 0,
        row: 1,
        columns: 80,
        rows: 24,
    }
    .failure();
    assert_eq!(failure.code, "INDEX_OUT_OF_BOUNDS");
    assert_eq!(
        failure.facts,
        vec![
            ("index", "(0, 1)".to_owned()),
            ("bound", "80 columns by 24 rows".to_owned()),
            ("context", "the console window".to_owned()),
            (
                "cause",
                "the index is negative or greater than the available length".to_owned(),
            ),
            (
                "help",
                "use an index in the range zero through bound minus one".to_owned(),
            ),
        ]
    );
    let names = |error: ConsoleError| {
        let failure = error.failure();
        (
            failure.code,
            failure
                .facts
                .into_iter()
                .map(|(name, _)| name)
                .collect::<Vec<_>>(),
        )
    };
    assert_eq!(
        names(ConsoleError::Unavailable("PrintAt requires a TTY")),
        ("HOST_CAPABILITY_UNAVAILABLE", vec!["detail"])
    );
    let oor = ConsoleError::OutOfRange(0x0100_0000).failure();
    assert_eq!(oor.code, "OUT_OF_RANGE");
    assert_eq!(oor.facts.len(), 1);
    assert_eq!(oor.facts[0].0, "detail");
    assert!(
        oor.facts[0].1.contains("0x01000000"),
        "expected hex value in detail: {}",
        oor.facts[0].1
    );
    assert_eq!(
        names(ConsoleError::Output(std::io::Error::other("closed"))),
        ("OUTPUT_ERROR", vec!["message"])
    );
    assert_eq!(
        names(ConsoleError::Overflow),
        ("NUMERIC_OVERFLOW", vec!["operation"])
    );
}

#[test]
fn shadow_screen_tracks_writes_clears_and_preserves_resize_intersection() {
    let mut screen = ShadowScreen::default();
    screen.resize_preserving(4, 3).expect("4x3 grid");
    screen.write_at(2, 1, "AB");
    screen.write_at(1, 3, "Z");
    assert_eq!(screen.read_at(0, 1), ' ');
    assert_eq!(screen.read_at(1, 0), ' ');
    assert_eq!(screen.read_at(1, 1), ' ');
    assert_eq!(screen.read_at(2, 1), 'A');
    assert_eq!(screen.read_at(3, 1), 'B');
    assert_eq!(screen.read_at(1, 3), 'Z');

    // Shrink removes row 3, keeps (2,1)..=(3,1); growing again keeps them.
    screen.resize_preserving(3, 2).expect("shrink");
    assert_eq!(screen.read_at(2, 1), 'A');
    assert_eq!(screen.read_at(3, 1), 'B');
    screen.resize_preserving(5, 4).expect("grow");
    assert_eq!(screen.read_at(2, 1), 'A');
    assert_eq!(screen.read_at(1, 3), ' ');

    // Refuses grids above MAX_SHADOW_CELLS instead of silently truncating.
    assert!(screen.resize_preserving(2000, 1000).is_err());

    screen.clear();
    assert_eq!(screen.read_at(2, 1), ' ');
}

#[test]
fn color_quantization_and_env_detection_cover_all_tiers() {
    assert_eq!(
        crate::terminal::num_colors_from_env(Some("1"), Some("truecolor"), Some("xterm-256color")),
        0
    );
    assert_eq!(
        crate::terminal::num_colors_from_env(None, Some("truecolor"), Some("xterm")),
        16_777_216
    );
    assert_eq!(
        crate::terminal::num_colors_from_env(None, None, Some("xterm-256color")),
        256
    );
    assert_eq!(
        crate::terminal::num_colors_from_env(None, None, Some("xterm")),
        16
    );
    assert_eq!(
        crate::terminal::num_colors_from_env(None, None, Some("dumb")),
        0
    );

    assert_eq!(render_sgr(0x00FF_0000, true, 0), "");
    assert_eq!(
        render_sgr(0x0012_3456, true, 16_777_216),
        "\x1b[38;2;18;52;86m"
    );
    assert_eq!(
        render_sgr(0x0012_3456, false, 16_777_216),
        "\x1b[48;2;18;52;86m"
    );
    assert_eq!(render_sgr(0x00FF_0000, true, 256), "\x1b[38;5;196m");
    assert_eq!(render_sgr(0x00FF_0000, true, 16), "\x1b[91m");

    // Verify O(1) ANSI-256 projection matches 240-entry brute force across grid + tie points.
    let samples = [
        0_u8, 4, 8, 18, 47, 48, 95, 115, 116, 135, 155, 156, 175, 195, 196, 215, 235, 236, 248, 255,
    ];
    for &r in &samples {
        for &g in &samples {
            for &b in &samples {
                assert_eq!(
                    nearest_ansi256(r, g, b),
                    brute_force_ansi256(r, g, b),
                    "ANSI-256 mismatch at ({r}, {g}, {b})"
                );
            }
        }
    }
}

#[test]
fn console_session_validates_color_range_and_restores_dirty_state() {
    let mut session = super::ConsoleSession::default();
    let mut out = Vec::new();
    assert!(matches!(
        session.cls_color(&mut out, 0x0100_0000),
        Err(ConsoleError::OutOfRange(0x0100_0000))
    ));
    assert!(matches!(
        session.set_foreground(&mut out, 0x0100_0000),
        Err(ConsoleError::OutOfRange(0x0100_0000))
    ));
    session.cls(&mut out).expect("plain cls");
    assert_eq!(String::from_utf8_lossy(&out), "\x1b[2J\x1b[H");
    out.clear();

    session.cls_color(&mut out, 0x0000_0000).expect("cls black");
    session
        .set_foreground(&mut out, 0x00FF_0000)
        .expect("fg red");
    let max_colors = super::ConsoleSession::effective_colors();
    let bg_seq = render_sgr(0x0000_0000, false, max_colors);
    let fg_seq = render_sgr(0x00FF_0000, true, max_colors);
    assert_eq!(session.needs_restore(), max_colors > 0);
    session.restore(&mut out).expect("restore");
    assert!(!session.needs_restore());
    let rendered = String::from_utf8_lossy(&out);
    assert!(
        rendered.contains(&format!("{bg_seq}\x1b[2J\x1b[H")),
        "missing cls bg sequence in {rendered:?}"
    );
    assert!(
        rendered.contains(&fg_seq),
        "missing fg sequence in {rendered:?}"
    );
    assert_eq!(
        rendered.ends_with("\x1b[0m"),
        max_colors > 0,
        "reset sequence mismatch in {rendered:?}"
    );

    // Keyboard C ABI out-slots reject null and unaligned pointers fail-closed.
    let unaligned = std::ptr::without_provenance_mut::<i32>(1);
    assert_eq!(crate::bn_rt_keyboard_key_available(std::ptr::null_mut()), 1);
    assert_eq!(crate::bn_rt_keyboard_poll_key(unaligned), 1);
    assert_eq!(crate::bn_rt_keyboard_is_down(65, std::ptr::null_mut()), 1);
}

use super::ConsoleError;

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
    assert_eq!(
        names(ConsoleError::OutOfRange),
        ("OUT_OF_RANGE", vec!["detail"])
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
    let mut screen = super::ShadowScreen::default();
    screen.resize_preserving(4, 3);
    screen.write_at(2, 1, "AB");
    screen.write_at(1, 3, "Z");
    assert_eq!(screen.read_at(1, 1), ' ');
    assert_eq!(screen.read_at(2, 1), 'A');
    assert_eq!(screen.read_at(3, 1), 'B');
    assert_eq!(screen.read_at(1, 3), 'Z');

    // Shrink removes row 3, keeps (2,1)..=(3,1); growing again keeps them.
    screen.resize_preserving(3, 2);
    assert_eq!(screen.read_at(2, 1), 'A');
    assert_eq!(screen.read_at(3, 1), 'B');
    screen.resize_preserving(5, 4);
    assert_eq!(screen.read_at(2, 1), 'A');
    assert_eq!(screen.read_at(1, 3), ' ');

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

    assert_eq!(super::format_sgr_color(0x00FF_0000, true, 0), "");
    assert_eq!(
        super::format_sgr_color(0x0012_3456, true, 16_777_216),
        "\x1b[38;2;18;52;86m"
    );
    assert_eq!(
        super::format_sgr_color(0x0012_3456, false, 16_777_216),
        "\x1b[48;2;18;52;86m"
    );
    assert_eq!(
        super::format_sgr_color(0x00FF_0000, true, 256),
        "\x1b[38;5;196m"
    );
    assert_eq!(super::format_sgr_color(0x00FF_0000, true, 16), "\x1b[91m");
}

#[test]
fn console_session_validates_color_range_and_restores_dirty_state() {
    let mut session = super::ConsoleSession::default();
    let mut out = Vec::new();
    assert!(matches!(
        session.cls_color(&mut out, 0x0100_0000),
        Err(ConsoleError::OutOfRange)
    ));
    assert!(matches!(
        session.set_foreground(&mut out, 0x0100_0000),
        Err(ConsoleError::OutOfRange)
    ));
    session.cls(&mut out).expect("plain cls");
    assert_eq!(String::from_utf8_lossy(&out), "\x1b[2J\x1b[H");
    out.clear();

    session.cls_color(&mut out, 0x0000_0000).expect("cls black");
    session
        .set_foreground(&mut out, 0x00FF_0000)
        .expect("fg red");
    let max_colors = super::ConsoleSession::effective_colors();
    let bg_seq = super::format_sgr_color(0x0000_0000, false, max_colors);
    let fg_seq = super::format_sgr_color(0x00FF_0000, true, max_colors);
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
}

use super::{native_to_uri, uri_to_native};

#[test]
fn unix_uris_decode_percent_escapes() {
    assert_eq!(
        uri_to_native("file:///home/a%20b/caf%C3%A9.bn", false).as_deref(),
        Some("/home/a b/café.bn")
    );
    assert_eq!(
        uri_to_native("file://localhost/tmp/x.bn", false).as_deref(),
        Some("/tmp/x.bn")
    );
}

#[test]
fn windows_verbatim_paths_become_plain_file_uris() {
    assert_eq!(
        native_to_uri(r"\\?\C:\Users\a b\main.bn", true),
        "file:///C:/Users/a%20b/main.bn"
    );
    assert_eq!(
        native_to_uri(r"\\?\UNC\host\share\x.bn", true),
        "file:////host/share/x.bn"
    );
    assert_eq!(native_to_uri(r"C:\x.bn", true), "file:///C:/x.bn");
}

#[test]
fn windows_uris_drop_the_slash_before_the_drive() {
    // VS Code lower-cases the drive and encodes the colon.
    assert_eq!(
        uri_to_native("file:///c%3A/Users/a%20b/main.bn", true).as_deref(),
        Some("c:/Users/a b/main.bn")
    );
    assert_eq!(
        uri_to_native("file:///C:/x.bn", true).as_deref(),
        Some("C:/x.bn")
    );
    // Off Windows the same text is an ordinary absolute path.
    assert_eq!(
        uri_to_native("file:///C:/x.bn", false).as_deref(),
        Some("/C:/x.bn")
    );
}

#[test]
fn non_file_or_remote_or_malformed_uris_are_rejected() {
    assert_eq!(uri_to_native("untitled:Untitled-1", false), None);
    assert_eq!(uri_to_native("file://server/share/x.bn", false), None);
    assert_eq!(uri_to_native("file:///bad%2", false), None);
    assert_eq!(uri_to_native("file:///bad%zz", false), None);
    assert_eq!(uri_to_native("file:///bad%FF", false), None);
}

#[test]
fn paths_encode_to_uris_that_decode_back() {
    assert_eq!(
        native_to_uri("/home/a b/x#1.bn", false),
        "file:///home/a%20b/x%231.bn"
    );
    assert_eq!(
        native_to_uri(r"C:\Users\a b\x.bn", true),
        "file:///C:/Users/a%20b/x.bn"
    );
    for (path, windows) in [("/tmp/a b/café %.bn", false), ("C:/Users/a b/x.bn", true)] {
        assert_eq!(
            uri_to_native(&native_to_uri(path, windows), windows).as_deref(),
            Some(path)
        );
    }
}

use super::capability;

#[test]
fn catalog_contains_every_public_host_capability() {
    for name in [
        "Args",
        "Console",
        "Keyboard",
        "Clock",
        "Random",
        "FileSystem",
        "Net",
        "Exec",
        "Env",
        "NumProcs",
    ] {
        assert!(capability(name).is_some(), "missing HOST capability {name}");
    }
}

#[test]
fn withdrawn_and_unknown_capabilities_are_not_catalogued() {
    assert_eq!(capability("Main"), None);
    assert_eq!(capability("Network"), None);
}

#[test]
fn member_catalog_loads_the_host_and_filesystem_namespaces() {
    let catalog = super::catalog();
    for owner in [
        "HOST.Clock",
        "HOST.Random",
        "HOST.FileSystem",
        "HOST.Console",
        "HOST.Keyboard",
        "HOST.Net",
        "HOST.Exec",
        "FS.File",
    ] {
        assert!(catalog.members.contains_key(owner), "missing {owner}");
    }
    assert_eq!(catalog.members["HOST.Clock"].len(), 2);
    assert_eq!(catalog.members["HOST.Random"].len(), 2);
    assert_eq!(catalog.members["HOST.Console"].len(), 11);
    for method in [
        "Cls",
        "Beep",
        "PrintAt",
        "NumCols",
        "NumRows",
        "NumColors",
        "HideCursor",
        "ShowCursor",
        "Flush",
        "ReadAt",
        "SetForeground",
    ] {
        assert!(
            catalog.members["HOST.Console"].contains_key(method),
            "missing HOST.Console.{method}"
        );
    }
    assert_eq!(
        catalog.overloads[&("HOST.Console".into(), "Cls".into())].len(),
        1
    );
    assert_eq!(
        catalog.overloads[&("HOST.Console".into(), "PrintAt".into())].len(),
        1
    );
    assert_eq!(super::host_member_names("HOST.Console").len(), 11);
    assert_eq!(catalog.members["HOST.Keyboard"].len(), 40);
    for member in [
        "KeyAvailable",
        "PollKey",
        "IsDown",
        "Flush",
        "KEY_NONE",
        "KEY_UP",
        "KEY_F12",
        "KEY_QUIT",
        "NOT_A_TTY",
        "UNSUPPORTED",
        "IO_ERROR",
        "POLICY_DENIED",
    ] {
        assert!(
            catalog.members["HOST.Keyboard"].contains_key(member),
            "missing HOST.Keyboard.{member}"
        );
    }
    assert!(catalog.members["HOST.Exec"].contains_key("Run"));
}

use super::*;

#[test]
fn invalid_name_checks() {
    let policy = Policy::default();
    for bad in ["", "FOO=BAR", "FOO\0BAR"] {
        let get_err = get(bad, &policy).unwrap_err();
        assert_eq!(get_err.code, INVALID_NAME);
        assert_eq!(get_err.operation, "HOST.Env.Get");
        assert_eq!(
            get_err.message,
            format!("cannot access environment variable with invalid name {bad:?}")
        );
        assert_eq!(get_err.cause, bn_catalog::text("env", "invalid_name.cause"));

        let has_err = has(bad, &policy).unwrap_err();
        assert_eq!(has_err.code, INVALID_NAME);
        assert_eq!(has_err.operation, "HOST.Env.Has");
    }
}

#[test]
fn policy_denied_checks() {
    let denied = Policy { allowed: false };
    let get_err = get("PATH", &denied).unwrap_err();
    assert_eq!(get_err.code, POLICY_DENIED);
    assert_eq!(get_err.operation, "HOST.Env.Get");
    assert_eq!(
        get_err.message,
        bn_catalog::text("env", "policy_denied.message")
    );
    assert_eq!(
        get_err.cause,
        bn_catalog::text("env", "policy_denied.cause")
    );

    let has_err = has("PATH", &denied).unwrap_err();
    assert_eq!(has_err.code, POLICY_DENIED);
    assert_eq!(has_err.operation, "HOST.Env.Has");
}

#[test]
fn not_set_and_has_false() {
    let policy = Policy::default();
    let name = "BN_DEFINITELY_NONEXISTENT_VAR_12345";
    let get_err = get(name, &policy).unwrap_err();
    assert_eq!(get_err.code, NOT_SET);
    assert_eq!(get_err.operation, "HOST.Env.Get");
    assert_eq!(
        get_err.cause,
        bn_catalog::text("env", "variable.unset.cause")
    );

    let has_res = has(name, &policy).unwrap();
    assert!(!has_res);
}

#[test]
fn get_returns_a_present_value() {
    // PATH is set on every supported host; the value itself varies.
    assert!(get("PATH", &Policy::default()).is_ok());
    assert_eq!(
        value_of("X", Some(OsString::from("value"))),
        Ok("value".to_string())
    );
    assert_eq!(value_of("X", Some(OsString::new())), Ok(String::new()));
}

#[test]
fn get_reports_a_value_that_is_not_utf8() {
    #[cfg(unix)]
    let value = {
        use std::os::unix::ffi::OsStringExt;
        OsString::from_vec(vec![b'a', 0xff, b'b'])
    };
    #[cfg(windows)]
    let value = {
        use std::os::windows::ffi::OsStringExt;
        // An unpaired surrogate is valid in a Windows environment block
        // and is not UTF-8.
        OsString::from_wide(&[0x61, 0xD800, 0x62])
    };
    let failure = value_of("BN_BAD", Some(value)).unwrap_err();
    assert_eq!(failure.code, INVALID_UTF8);
    assert_eq!(failure.operation, "HOST.Env.Get");
}

#[test]
fn name_is_checked_before_policy_and_policy_before_presence() {
    let denied = Policy { allowed: false };
    assert_eq!(get("", &denied).unwrap_err().code, INVALID_NAME);
    assert_eq!(has("A=B", &denied).unwrap_err().code, INVALID_NAME);
    assert_eq!(
        get("BN_DEFINITELY_NONEXISTENT_VAR_12345", &denied)
            .unwrap_err()
            .code,
        POLICY_DENIED
    );
}

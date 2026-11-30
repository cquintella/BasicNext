// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Portable `Error.Code` constants (language/0.6/error.md), one table per
//! capability. The frontend exposes them as members (`FS.NOT_FOUND`) and the
//! shared runtime cores produce them, so a value is written once.

/// `HOST.FileSystem` codes (language/0.6/host.md, "File system errors").
pub mod fs {
    pub const INVALID_ARGUMENT: i32 = 1;
    pub const NOT_FOUND: i32 = 2;
    pub const PERMISSION_DENIED: i32 = 3;
    pub const IS_DIRECTORY: i32 = 4;
    pub const CLOSED: i32 = 5;
    pub const WRONG_FAMILY: i32 = 6;
    pub const INVALID_UTF8: i32 = 7;
    pub const IO_FAILED: i32 = 8;
    pub const POLICY_DENIED: i32 = 9;
    pub const IS_NOT_DIRECTORY: i32 = 10;
    pub const DIRECTORY_NOT_EMPTY: i32 = 11;
    pub const ALREADY_EXISTS: i32 = 12;

    /// Member name and value of every code.
    pub const ALL: [(&str, i32); 12] = [
        ("INVALID_ARGUMENT", INVALID_ARGUMENT),
        ("NOT_FOUND", NOT_FOUND),
        ("PERMISSION_DENIED", PERMISSION_DENIED),
        ("IS_DIRECTORY", IS_DIRECTORY),
        ("CLOSED", CLOSED),
        ("WRONG_FAMILY", WRONG_FAMILY),
        ("INVALID_UTF8", INVALID_UTF8),
        ("IO_FAILED", IO_FAILED),
        ("POLICY_DENIED", POLICY_DENIED),
        ("IS_NOT_DIRECTORY", IS_NOT_DIRECTORY),
        ("DIRECTORY_NOT_EMPTY", DIRECTORY_NOT_EMPTY),
        ("ALREADY_EXISTS", ALREADY_EXISTS),
    ];
}

/// `HOST.Net` codes (language/0.6/host-net.md, "Errors").
pub mod net {
    pub const INVALID_ARGUMENT: i32 = 1;
    pub const TIMEOUT: i32 = 2;
    pub const UNREACHABLE: i32 = 3;
    pub const CONNECTION_REFUSED: i32 = 4;
    pub const CONNECTION_CLOSED: i32 = 5;
    pub const ADDRESS_IN_USE: i32 = 6;
    pub const PERMISSION_DENIED: i32 = 7;
    pub const NOT_FOUND: i32 = 8;
    pub const UNAVAILABLE: i32 = 9;
    pub const LIMIT: i32 = 10;
    pub const CLOSED: i32 = 11;
    pub const IO_FAILED: i32 = 12;
    pub const POLICY_DENIED: i32 = 13;

    /// Member name and value of every code.
    pub const ALL: [(&str, i32); 13] = [
        ("INVALID_ARGUMENT", INVALID_ARGUMENT),
        ("TIMEOUT", TIMEOUT),
        ("UNREACHABLE", UNREACHABLE),
        ("CONNECTION_REFUSED", CONNECTION_REFUSED),
        ("CONNECTION_CLOSED", CONNECTION_CLOSED),
        ("ADDRESS_IN_USE", ADDRESS_IN_USE),
        ("PERMISSION_DENIED", PERMISSION_DENIED),
        ("NOT_FOUND", NOT_FOUND),
        ("UNAVAILABLE", UNAVAILABLE),
        ("LIMIT", LIMIT),
        ("CLOSED", CLOSED),
        ("IO_FAILED", IO_FAILED),
        ("POLICY_DENIED", POLICY_DENIED),
    ];
}

/// `HOST.Exec` codes (language/0.6/0.6.md, "HOST.Exec Errors").
pub mod exec {
    pub const INVALID_ARGUMENT: i32 = 1;
    pub const PROGRAM_NOT_FOUND: i32 = 2;
    pub const PERMISSION_DENIED: i32 = 3;
    pub const SPAWN_FAILED: i32 = 4;
    pub const WAIT_FAILED: i32 = 5;
    pub const CAPTURE_FAILED: i32 = 6;
    pub const INVALID_UTF8: i32 = 7;
    pub const CAPTURE_LIMIT: i32 = 8;
    pub const TIMEOUT: i32 = 9;
    pub const TERMINATION_FAILED: i32 = 10;
    pub const POLICY_DENIED: i32 = 11;

    /// Member name and value of every code.
    pub const ALL: [(&str, i32); 11] = [
        ("INVALID_ARGUMENT", INVALID_ARGUMENT),
        ("PROGRAM_NOT_FOUND", PROGRAM_NOT_FOUND),
        ("PERMISSION_DENIED", PERMISSION_DENIED),
        ("SPAWN_FAILED", SPAWN_FAILED),
        ("WAIT_FAILED", WAIT_FAILED),
        ("CAPTURE_FAILED", CAPTURE_FAILED),
        ("INVALID_UTF8", INVALID_UTF8),
        ("CAPTURE_LIMIT", CAPTURE_LIMIT),
        ("TIMEOUT", TIMEOUT),
        ("TERMINATION_FAILED", TERMINATION_FAILED),
        ("POLICY_DENIED", POLICY_DENIED),
    ];
}

/// `HOST.Env` codes (language/0.6/host-env.md, "Errors").
pub mod env {
    pub const NOT_SET: i32 = 1;
    pub const INVALID_NAME: i32 = 2;
    pub const INVALID_UTF8: i32 = 3;
    pub const POLICY_DENIED: i32 = 4;

    /// Member name and value of every code.
    pub const ALL: [(&str, i32); 4] = [
        ("NOT_SET", NOT_SET),
        ("INVALID_NAME", INVALID_NAME),
        ("INVALID_UTF8", INVALID_UTF8),
        ("POLICY_DENIED", POLICY_DENIED),
    ];
}

/// HOST.Config registry errors.
pub mod config {
    pub const INVALID_KEY: i32 = 1;
    pub const NOT_FOUND: i32 = 2;
    pub const IO_ERROR: i32 = 3;
    pub const POLICY_DENIED: i32 = 4;

    /// Member name and value of every registry error.
    pub const ALL: [(&str, i32); 4] = [
        ("INVALID_KEY", INVALID_KEY),
        ("NOT_FOUND", NOT_FOUND),
        ("IO_ERROR", IO_ERROR),
        ("POLICY_DENIED", POLICY_DENIED),
    ];
}

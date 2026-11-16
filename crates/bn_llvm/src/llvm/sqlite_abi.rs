// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

// BNSqlite signatures for LLVM emission when BNSqlite is imported.

use crate::ir::{
    AbiType::{I32, I64, Ptr},
    Declaration, RuntimeFn,
};

macro_rules! signatures {
    ($($konst:ident = $name:literal ($($param:ident),*) -> $ret:ident;)*) => {
        $(pub(crate) const $konst: RuntimeFn<{ <[&str]>::len(&[$(stringify!($param)),*]) }> =
            RuntimeFn { name: $name, ret: $ret, params: [$($param),*] };)*
    };
}

macro_rules! declarations {
    ($($group:ident = $($konst:ident)*;)*) => {
        $(pub(crate) const $group: &[&dyn Declaration] = &[$(&$konst),*];)*
    };
}

signatures! {
    SQLITE_BEGIN = "bn_rt_sqlite_begin"(I64) -> I32;
    SQLITE_CHANGES = "bn_rt_sqlite_changes"(I64) -> I64;
    SQLITE_CLOSE = "bn_rt_sqlite_close"(I64) -> I32;
    SQLITE_COMMIT = "bn_rt_sqlite_commit"(I64) -> I32;
    SQLITE_EXEC = "bn_rt_sqlite_exec"(I64, Ptr) -> I32;
    SQLITE_LAST_INSERT_ROWID = "bn_rt_sqlite_last_insert_rowid"(I64) -> I64;
    SQLITE_OPEN = "bn_rt_sqlite_open"(Ptr, Ptr) -> I32;
    SQLITE_OPEN_EXISTING = "bn_rt_sqlite_open_existing"(Ptr, Ptr) -> I32;
    SQLITE_OPEN_READ_ONLY = "bn_rt_sqlite_open_read_only"(Ptr, Ptr) -> I32;
    SQLITE_QUERY = "bn_rt_sqlite_query"(I64, Ptr, Ptr) -> I32;
    SQLITE_RETAIN = "bn_rt_sqlite_retain"(I64) -> I32;
    SQLITE_ROLLBACK = "bn_rt_sqlite_rollback"(I64) -> I32;
}

declarations! {
    SQLITE_DECLARATIONS =
        SQLITE_OPEN SQLITE_OPEN_READ_ONLY SQLITE_OPEN_EXISTING SQLITE_CLOSE SQLITE_RETAIN
        SQLITE_EXEC SQLITE_QUERY SQLITE_BEGIN SQLITE_COMMIT SQLITE_ROLLBACK SQLITE_CHANGES
        SQLITE_LAST_INSERT_ROWID;
}

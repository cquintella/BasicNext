// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

// BNCompress signatures for LLVM emission when BNCompress is imported.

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
    COMPRESS_DEFLATE = "bn_rt_compress_deflate"(I64, Ptr) -> I32;
    COMPRESS_INFLATE = "bn_rt_compress_inflate"(I64, Ptr) -> I32;
    COMPRESS_GZIP = "bn_rt_compress_gzip"(I64, Ptr) -> I32;
    COMPRESS_GUNZIP = "bn_rt_compress_gunzip"(I64, Ptr) -> I32;
    COMPRESS_DEFLATE_TEXT = "bn_rt_compress_deflate_text"(Ptr, Ptr) -> I32;
    COMPRESS_INFLATE_TEXT = "bn_rt_compress_inflate_text"(I64, Ptr) -> I32;
    COMPRESS_GZIP_TEXT = "bn_rt_compress_gzip_text"(Ptr, Ptr) -> I32;
    COMPRESS_GUNZIP_TEXT = "bn_rt_compress_gunzip_text"(I64, Ptr) -> I32;
    COMPRESS_BYTES_FROM_HEX = "bn_rt_compress_bytes_from_hex"(Ptr, Ptr) -> I32;
    COMPRESS_BYTES_FROM_TEXT = "bn_rt_compress_bytes_from_text"(Ptr) -> I64;
    COMPRESS_BYTES_LENGTH = "bn_rt_compress_bytes_length"(I64) -> I64;
    COMPRESS_BYTES_RELEASE = "bn_rt_compress_bytes_release"(I64) -> I32;
    COMPRESS_BYTES_RETAIN = "bn_rt_compress_bytes_retain"(I64) -> I32;
    COMPRESS_BYTES_TO_HEX = "bn_rt_compress_bytes_to_hex"(I64) -> Ptr;
    COMPRESS_BYTES_TO_TEXT = "bn_rt_compress_bytes_to_text"(I64, Ptr) -> I32;
    ZIP_CREATE = "bn_rt_zip_create"(Ptr, Ptr) -> I32;
    ZIP_OPEN = "bn_rt_zip_open"(Ptr, Ptr) -> I32;
    ZIP_ADD_FILE = "bn_rt_zip_add_file"(I64, Ptr, Ptr) -> I32;
    ZIP_ADD_TEXT = "bn_rt_zip_add_text"(I64, Ptr, Ptr) -> I32;
    ZIP_ADD_STORED_TEXT = "bn_rt_zip_add_stored_text"(I64, Ptr, Ptr) -> I32;
    ZIP_ADD_BYTES = "bn_rt_zip_add_bytes"(I64, Ptr, I64) -> I32;
    ZIP_ADD_STORED_BYTES = "bn_rt_zip_add_stored_bytes"(I64, Ptr, I64) -> I32;
    ZIP_EXTRACT_ALL = "bn_rt_zip_extract_all"(I64, Ptr) -> I32;
    ZIP_EXTRACT_FILE = "bn_rt_zip_extract_file"(I64, Ptr, Ptr) -> I32;
    ZIP_EXTRACT_TEXT = "bn_rt_zip_extract_text"(I64, Ptr, Ptr) -> I32;
    ZIP_EXTRACT_BYTES = "bn_rt_zip_extract_bytes"(I64, Ptr, Ptr) -> I32;
    ZIP_ENTRY_COUNT = "bn_rt_zip_entry_count"(I64) -> I64;
    ZIP_ENTRY_NAME = "bn_rt_zip_entry_name"(I64, I64, Ptr) -> I32;
    ZIP_CLOSE = "bn_rt_zip_close"(I64) -> I32;
    ZIP_RETAIN = "bn_rt_zip_retain"(I64) -> I32;
    ZIP_RELEASE = "bn_rt_zip_release"(I64) -> I32;
}

declarations! {
    COMPRESS_DECLARATIONS =
        COMPRESS_DEFLATE COMPRESS_INFLATE COMPRESS_GZIP COMPRESS_GUNZIP
        COMPRESS_DEFLATE_TEXT COMPRESS_INFLATE_TEXT COMPRESS_GZIP_TEXT
        COMPRESS_GUNZIP_TEXT COMPRESS_BYTES_FROM_HEX COMPRESS_BYTES_FROM_TEXT
        COMPRESS_BYTES_LENGTH COMPRESS_BYTES_RELEASE COMPRESS_BYTES_RETAIN
        COMPRESS_BYTES_TO_HEX COMPRESS_BYTES_TO_TEXT ZIP_CREATE ZIP_OPEN
        ZIP_ADD_FILE ZIP_ADD_TEXT ZIP_ADD_STORED_TEXT ZIP_ADD_BYTES
        ZIP_ADD_STORED_BYTES ZIP_EXTRACT_ALL ZIP_EXTRACT_FILE ZIP_EXTRACT_TEXT
        ZIP_EXTRACT_BYTES ZIP_ENTRY_COUNT ZIP_ENTRY_NAME ZIP_CLOSE ZIP_RETAIN
        ZIP_RELEASE;
}

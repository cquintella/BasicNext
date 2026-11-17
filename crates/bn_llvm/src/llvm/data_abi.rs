// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

// BNData signatures for LLVM emission when BNData is imported.

use crate::ir::{
    AbiType::{Double, I8, I32, I64, Ptr},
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
    DATAFRAME_ADD_BOOLEAN = "bn_rt_dataframe_add_boolean"(I64, Ptr, Ptr, I32) -> I32;
    DATAFRAME_ADD_FLOAT = "bn_rt_dataframe_add_float"(I64, Ptr, Ptr, I32) -> I32;
    DATAFRAME_ADD_INTEGER_START = "bn_rt_dataframe_add_integer_start"(I64, Ptr, I32) -> I32;
    DATAFRAME_ADD_STRING = "bn_rt_dataframe_add_string"(I64, Ptr, Ptr, I32) -> I32;
    DATAFRAME_APPEND_COLUMNS = "bn_rt_dataframe_append_columns"(I64, I64, Ptr) -> I32;
    DATAFRAME_APPEND_ROWS = "bn_rt_dataframe_append_rows"(I64, I64, Ptr) -> I32;
    DATAFRAME_CLOSE = "bn_rt_dataframe_close"(I64) -> I32;
    DATAFRAME_COLUMN_COUNT = "bn_rt_dataframe_column_count"(I64, Ptr) -> I32;
    DATAFRAME_COLUMN_NAME_OWNED = "bn_rt_dataframe_column_name_owned"(I64, I32) -> Ptr;
    DATAFRAME_CONVERT_FLOAT = "bn_rt_dataframe_convert_float"(I64, Ptr) -> I32;
    DATAFRAME_COUNT_NA = "bn_rt_dataframe_count_na"(I64, Ptr, Ptr) -> I32;
    DATAFRAME_DROP_NA = "bn_rt_dataframe_drop_na"(I64, Ptr) -> I32;
    DATAFRAME_FILL_NA = "bn_rt_dataframe_fill_na"(I64, Ptr, Double) -> I32;
    DATAFRAME_CONVERT_INTEGER = "bn_rt_dataframe_convert_integer"(I64, Ptr) -> I32;
    DATAFRAME_COPY_FLOAT = "bn_rt_dataframe_copy_float"(I64, Ptr, Ptr, I32) -> I32;
    DATAFRAME_COPY_INTEGER = "bn_rt_dataframe_copy_integer"(I64, Ptr, Ptr, I32) -> I32;
    DATAFRAME_CREATE = "bn_rt_dataframe_create"(Ptr, I32, Ptr) -> I32;
    DATAFRAME_GET_BOOLEAN = "bn_rt_dataframe_get_boolean"(I64, I32, Ptr, Ptr, Ptr) -> I32;
    DATAFRAME_GET_FLOAT = "bn_rt_dataframe_get_float"(I64, I32, Ptr, Ptr, Ptr) -> I32;
    DATAFRAME_GET_INTEGER = "bn_rt_dataframe_get_integer"(I64, I32, Ptr, Ptr, Ptr) -> I32;
    DATAFRAME_GET_STRING = "bn_rt_dataframe_get_string"(I64, I32, Ptr, Ptr, Ptr) -> I32;
    DATAFRAME_JOIN = "bn_rt_dataframe_join"(I64, I64, Ptr, Ptr, I32, Ptr) -> I32;
    DATAFRAME_READ_CSV = "bn_rt_dataframe_read_csv"(I64, I8, Ptr, Ptr) -> I32;
    DATAFRAME_REDUCE = "bn_rt_dataframe_reduce"(I64, Ptr, I32, Ptr, Ptr) -> I32;
    DATAFRAME_RETAIN = "bn_rt_dataframe_retain"(I64) -> I32;
    DATAFRAME_ROW_COUNT = "bn_rt_dataframe_row_count"(I64, Ptr) -> I32;
    DATAFRAME_SELECT = "bn_rt_dataframe_select"(I64, Ptr, I32, Ptr, I32, Ptr) -> I32;
    DATAFRAME_SET_INTEGER_CELL = "bn_rt_dataframe_set_integer_cell"(I64, I32, I32, I64) -> I32;
    DATAFRAME_SET_LABEL = "bn_rt_dataframe_set_label"(I64, Ptr, Ptr) -> I32;
    DATAFRAME_SLICE = "bn_rt_dataframe_slice"(I64, I32, I32, I32, I32, Ptr) -> I32;
    DATAFRAME_TRANSPOSE = "bn_rt_dataframe_transpose"(I64, Ptr) -> I32;
    DATAFRAME_WRITE_CSV = "bn_rt_dataframe_write_csv"(I64, I64, I8, Ptr) -> I32;
    DATAFRAME_ZSCORE = "bn_rt_dataframe_zscore"(I64, Ptr, Ptr) -> I32;
}

declarations! {
    DATA_DECLARATIONS =
        DATAFRAME_CREATE DATAFRAME_ROW_COUNT DATAFRAME_COLUMN_COUNT DATAFRAME_ADD_INTEGER_START
        DATAFRAME_SET_INTEGER_CELL DATAFRAME_ADD_FLOAT DATAFRAME_ADD_BOOLEAN DATAFRAME_ADD_STRING
        DATAFRAME_GET_INTEGER DATAFRAME_GET_FLOAT DATAFRAME_GET_BOOLEAN DATAFRAME_GET_STRING
        DATAFRAME_SET_LABEL DATAFRAME_REDUCE DATAFRAME_ZSCORE DATAFRAME_COPY_INTEGER
        DATAFRAME_COPY_FLOAT DATAFRAME_SELECT DATAFRAME_SLICE DATAFRAME_TRANSPOSE
        DATAFRAME_APPEND_ROWS DATAFRAME_APPEND_COLUMNS DATAFRAME_JOIN DATAFRAME_CONVERT_INTEGER
        DATAFRAME_CONVERT_FLOAT DATAFRAME_COUNT_NA DATAFRAME_DROP_NA DATAFRAME_FILL_NA
        DATAFRAME_COLUMN_NAME_OWNED DATAFRAME_CLOSE DATAFRAME_RETAIN DATAFRAME_READ_CSV
        DATAFRAME_WRITE_CSV;
}

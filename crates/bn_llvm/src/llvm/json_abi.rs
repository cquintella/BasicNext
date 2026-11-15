// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

// BNJson signatures for LLVM emission when BNJson is imported.

use crate::ir::{
    AbiType::{Double, I32, I64, Ptr},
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
    JSON_APPEND_BOOLEAN = "bn_rt_json_append_boolean"(I64, I32) -> I32;
    JSON_APPEND_FLOAT = "bn_rt_json_append_float"(I64, Double) -> I32;
    JSON_APPEND_INTEGER = "bn_rt_json_append_integer"(I64, I64) -> I32;
    JSON_APPEND_JSON = "bn_rt_json_append_json"(I64, I64) -> I32;
    JSON_APPEND_NULL = "bn_rt_json_append_null"(I64) -> I32;
    JSON_APPEND_STRING = "bn_rt_json_append_string"(I64, Ptr) -> I32;
    JSON_ARRAY = "bn_rt_json_array"() -> I64;
    JSON_CLONE = "bn_rt_json_clone"(I64, Ptr) -> I32;
    JSON_GET_BOOLEAN = "bn_rt_json_get_boolean"(I64, Ptr, Ptr) -> I32;
    JSON_GET_BOOLEAN_AT = "bn_rt_json_get_boolean_at"(I64, I64, Ptr) -> I32;
    JSON_GET_FLOAT = "bn_rt_json_get_float"(I64, Ptr, Ptr) -> Double;
    JSON_GET_FLOAT_AT = "bn_rt_json_get_float_at"(I64, I64, Ptr) -> Double;
    JSON_GET_INTEGER = "bn_rt_json_get_integer"(I64, Ptr, Ptr) -> I64;
    JSON_GET_INTEGER_AT = "bn_rt_json_get_integer_at"(I64, I64, Ptr) -> I64;
    JSON_GET_JSON = "bn_rt_json_get_json"(I64, Ptr, Ptr) -> I32;
    JSON_GET_JSON_AT = "bn_rt_json_get_json_at"(I64, I64, Ptr) -> I32;
    JSON_GET_STRING = "bn_rt_json_get_string"(I64, Ptr, Ptr) -> Ptr;
    JSON_GET_STRING_AT = "bn_rt_json_get_string_at"(I64, I64, Ptr) -> Ptr;
    JSON_HAS = "bn_rt_json_has"(I64, Ptr) -> I32;
    JSON_KIND = "bn_rt_json_kind"(I64) -> Ptr;
    JSON_LENGTH = "bn_rt_json_length"(I64) -> I64;
    JSON_OBJECT = "bn_rt_json_object"() -> I64;
    JSON_PARSE = "bn_rt_json_parse"(Ptr, Ptr) -> I32;
    JSON_RELEASE = "bn_rt_json_release"(I64) -> I32;
    JSON_RETAIN = "bn_rt_json_retain"(I64) -> I32;
    JSON_SET_BOOLEAN = "bn_rt_json_set_boolean"(I64, Ptr, I32) -> I32;
    JSON_SET_BOOLEAN_AT = "bn_rt_json_set_boolean_at"(I64, I64, I32) -> I32;
    JSON_SET_FLOAT = "bn_rt_json_set_float"(I64, Ptr, Double) -> I32;
    JSON_SET_FLOAT_AT = "bn_rt_json_set_float_at"(I64, I64, Double) -> I32;
    JSON_SET_INTEGER = "bn_rt_json_set_integer"(I64, Ptr, I64) -> I32;
    JSON_SET_INTEGER_AT = "bn_rt_json_set_integer_at"(I64, I64, I64) -> I32;
    JSON_SET_JSON = "bn_rt_json_set_json"(I64, Ptr, I64) -> I32;
    JSON_SET_JSON_AT = "bn_rt_json_set_json_at"(I64, I64, I64) -> I32;
    JSON_SET_NULL = "bn_rt_json_set_null"(I64, Ptr) -> I32;
    JSON_SET_NULL_AT = "bn_rt_json_set_null_at"(I64, I64) -> I32;
    JSON_SET_STRING = "bn_rt_json_set_string"(I64, Ptr, Ptr) -> I32;
    JSON_SET_STRING_AT = "bn_rt_json_set_string_at"(I64, I64, Ptr) -> I32;
    JSON_STRINGIFY = "bn_rt_json_stringify"(I64, Ptr) -> Ptr;
}

declarations! {
    JSON_DECLARATIONS =
        JSON_OBJECT JSON_PARSE JSON_STRINGIFY JSON_SET_STRING JSON_GET_STRING
        JSON_RELEASE JSON_RETAIN JSON_ARRAY JSON_KIND JSON_HAS JSON_LENGTH
        JSON_SET_INTEGER JSON_SET_BOOLEAN JSON_SET_NULL JSON_GET_INTEGER
        JSON_GET_BOOLEAN JSON_SET_FLOAT JSON_GET_FLOAT JSON_SET_JSON
        JSON_GET_JSON JSON_CLONE JSON_APPEND_STRING JSON_APPEND_INTEGER
        JSON_APPEND_FLOAT JSON_APPEND_BOOLEAN JSON_APPEND_NULL JSON_APPEND_JSON
        JSON_GET_STRING_AT JSON_GET_INTEGER_AT JSON_GET_FLOAT_AT
        JSON_GET_BOOLEAN_AT JSON_GET_JSON_AT JSON_SET_STRING_AT
        JSON_SET_INTEGER_AT JSON_SET_FLOAT_AT JSON_SET_BOOLEAN_AT
        JSON_SET_NULL_AT JSON_SET_JSON_AT;
}

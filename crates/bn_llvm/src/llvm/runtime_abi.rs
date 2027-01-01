// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

// Every C function the backend declares (`bn_rt`, the C library and the
// LLVM intrinsics with C types) as one typed signature, and the groups a
// module declares together, in emission order. No `declare` is written as
// text anywhere else.

use crate::ir::{
    AbiType::{Double, I1, I32, I64, Ptr, Void},
    Declaration, Intrinsic, LlvmType, RuntimeFn, VariadicFn,
};

/// One `RuntimeFn` constant per line: `NAME = "symbol"(parameters) -> result;`.
macro_rules! signatures {
    ($($konst:ident = $name:literal ($($param:ident),*) -> $ret:ident;)*) => {
        $(pub(crate) const $konst: RuntimeFn<{ <[&str]>::len(&[$(stringify!($param)),*]) }> =
            RuntimeFn { name: $name, ret: $ret, params: [$($param),*] };)*
    };
}

/// One declaration group: the signatures a module declares together, in order.
macro_rules! declarations {
    ($($group:ident = $($konst:ident)*;)*) => {
        $(pub(crate) const $group: &[&dyn Declaration] = &[$(&$konst),*];)*
    };
}

signatures! {
    ALLOC_CHECKED = "bn_rt_alloc_checked"(I64) -> Ptr;
    ARC_ACCOUNT_STATIC = "bn_rt_arc_account_static"(I64) -> Void;
    ARC_ACCOUNT_VISIT = "bn_rt_arc_account_visit"(I64) -> I32;
    ARC_ADDRESS = "bn_rt_arc_address"(I64) -> Ptr;
    ARC_BOX_LIBRARY = "bn_rt_arc_box_library"(I64, Ptr) -> Ptr;
    ARC_IS_LIBRARY = "bn_rt_arc_is_library_handle"(I64) -> I32;
    ARC_FINISH_DESTROY = "bn_rt_arc_finish_destroy"(I64) -> I32;
    ARC_REGISTER = "bn_rt_arc_register"(Ptr, Ptr, I32, I32) -> I64;
    ARC_RELEASE = "bn_rt_arc_release"(I64, I32, I32) -> I32;
    ARC_RETAIN = "bn_rt_arc_retain"(I64, I32, I32) -> I32;
    AWAIT_RESULT_CHECK = "bn_rt_await_result_check"(I32, Ptr, I32) -> I32;
    BOXED_ALLOC = "bn_rt_boxed_alloc"(I64) -> Ptr;
    BOXED_RELEASE = "bn_rt_boxed_release"(Ptr) -> I32;
    BOXED_RETAIN = "bn_rt_boxed_retain"(Ptr) -> I32;
    ACRT_IOB_FUNC = "__acrt_iob_func"(I32) -> Ptr;
    CALLOC = "calloc"(I64, I64) -> Ptr;
    CLOCK_NOW = "bn_rt_clock_now"() -> I64;
    CLOCK_TIMER = "bn_rt_clock_timer"() -> I64;
    CONSOLE_BEEP = "bn_rt_console_beep"() -> I32;
    CONSOLE_CLS = "bn_rt_console_cls"() -> I32;
    CONSOLE_CLS_COLOR = "bn_rt_console_cls_color"(I32) -> I32;
    CONSOLE_FLUSH = "bn_rt_console_flush"() -> I32;
    CONSOLE_HIDE_CURSOR = "bn_rt_console_hide_cursor"() -> I32;
    CONSOLE_NUM_COLORS = "bn_rt_console_num_colors"() -> I32;
    CONSOLE_NUM_COLS = "bn_rt_console_num_cols"() -> I32;
    CONSOLE_NUM_ROWS = "bn_rt_console_num_rows"() -> I32;
    CONSOLE_PRINT_AT = "bn_rt_console_print_at"(I32, I32, Ptr) -> I32;
    CONSOLE_PRINT_AT_COLOR = "bn_rt_console_print_at_color"(I32, I32, Ptr, I32) -> I32;
    CONSOLE_READ_AT = "bn_rt_console_read_at"(I32, I32, Ptr) -> I32;
    CONSOLE_SET_FOREGROUND = "bn_rt_console_set_foreground"(I32) -> I32;
    CONSOLE_SHOW_CURSOR = "bn_rt_console_show_cursor"() -> I32;
    ENV_GET = "bn_rt_env_get"(Ptr, Ptr) -> I32;
    CONFIG_GET = "bn_rt_config_get"(Ptr, Ptr) -> I32;
    CONFIG_SET = "bn_rt_config_set"(Ptr, Ptr) -> I32;
    ENV_HAS = "bn_rt_env_has"(Ptr, Ptr) -> I32;
    ERROR_NEW = "bn_rt_error_new"(Ptr, I32, Ptr, Ptr, Ptr) -> Ptr;
    ERROR_CODE = "bn_rt_error_code"(Ptr) -> I64;
    ERROR_FIELD = "bn_rt_error_field"(Ptr, I32) -> Ptr;
    ERROR_OWNER = "bn_rt_error_owner"(I32, Ptr) -> Void;
    ERROR_PRINT = "bn_rt_error_print"(I64, Ptr) -> Void;
    ERROR_START = "bn_rt_start_error"(I64, Ptr) -> Void;
    RELEASE_CLOSE = "bn_rt_release_close"(I64) -> I64;
    RELEASE_DEFER = "bn_rt_release_defer"(Ptr, Ptr, I32, I32) -> Void;
    RELEASE_DRAIN = "bn_rt_release_drain"(I64) -> Void;
    RELEASE_OPEN = "bn_rt_release_open"() -> I64;
    REGION_LENGTH = "bn_rt_region_length"(I64, I64, I64) -> I32;
    ERROR_SET_REPORT = "bn_rt_error_set_report"(I32, Ptr, Ptr, Ptr) -> Void;
    ERROR_TAKE = "bn_rt_error_take"(I32, Ptr) -> Ptr;
    ERROR_WRAP = "bn_rt_error_wrap"(I1, Ptr, Ptr) -> Ptr;
    EXEC_RESULT_CLOSE = "bn_rt_exec_result_close"(I64) -> I32;
    EXEC_RESULT_RETAIN = "bn_rt_exec_result_retain"(I64) -> I32;
    EXEC_RESULT_RETURN_CODE = "bn_rt_exec_result_return_code"(I64) -> I64;
    EXEC_RESULT_STDERR = "bn_rt_exec_result_stderr"(I64) -> Ptr;
    EXEC_RESULT_STDOUT = "bn_rt_exec_result_stdout"(I64) -> Ptr;
    EXEC_RUN = "bn_rt_exec_run"(Ptr, Ptr, I32, Ptr) -> I32;
    EXIT = "exit"(I32) -> Void;
    FILE_CLOSE = "bn_rt_file_close"(I64) -> I32;
    FILE_NEW = "bn_rt_file_new"(Ptr) -> I32;
    FILE_OPEN = "bn_rt_file_open"(Ptr, I32, Ptr) -> I32;
    FILE_READ_ALL = "bn_rt_file_read_all"(I64, Ptr) -> I32;
    FILE_READ_BYTES = "bn_rt_file_read_bytes"(I64, Ptr, I64, Ptr) -> I32;
    FILE_READ_LINE = "bn_rt_file_read_line"(I64, Ptr) -> I32;
    FILE_RELEASE = "bn_rt_file_release"(I64) -> I32;
    FILE_RETAIN = "bn_rt_file_retain"(I64) -> I32;
    FILE_WRITE = "bn_rt_file_write"(I64, Ptr) -> I32;
    FILE_WRITE_BYTES = "bn_rt_file_write_bytes"(I64, Ptr, I64) -> I32;
    FILE_WRITE_LINE = "bn_rt_file_write_line"(I64, Ptr) -> I32;
    FLOCKFILE = "flockfile"(Ptr) -> Void;
    FREE = "free"(Ptr) -> Void;
    FS_COPY = "bn_rt_fs_copy"(Ptr, Ptr) -> I32;
    FS_CREATE_DIRECTORY = "bn_rt_fs_create_directory"(Ptr) -> I32;
    FS_DELETE_FILE = "bn_rt_fs_delete_file"(Ptr) -> I32;
    FS_EXISTS = "bn_rt_fs_exists"(Ptr, Ptr) -> I32;
    FS_GET_CURRENT_DIRECTORY = "bn_rt_fs_get_current_directory"(Ptr) -> I32;
    FS_IS_DIRECTORY = "bn_rt_fs_is_directory"(Ptr, Ptr) -> I32;
    FS_MOVE = "bn_rt_fs_move"(Ptr, Ptr) -> I32;
    FS_OPEN_NEW = "bn_rt_fs_open_new"(Ptr, Ptr) -> I32;
    FS_REMOVE_DIRECTORY = "bn_rt_fs_remove_directory"(Ptr) -> I32;
    FS_SET_CURRENT_DIRECTORY = "bn_rt_fs_set_current_directory"(Ptr) -> I32;
    FUNLOCKFILE = "funlockfile"(Ptr) -> Void;
    HOST_NUM_PROCS = "bn_rt_host_num_procs"(Ptr) -> I32;
    KEYBOARD_FLUSH = "bn_rt_keyboard_flush"() -> I32;
    KEYBOARD_IS_DOWN = "bn_rt_keyboard_is_down"(I32, Ptr) -> I32;
    KEYBOARD_KEY_AVAILABLE = "bn_rt_keyboard_key_available"(Ptr) -> I32;
    KEYBOARD_POLL_KEY = "bn_rt_keyboard_poll_key"(Ptr) -> I32;
    LLVM_MEMCPY_P0_P0_I64 = "llvm.memcpy.p0.p0.i64"(Ptr, Ptr, I64, I1) -> Void;
    LOCK_FILE = "_lock_file"(Ptr) -> Void;
    MALLOC = "malloc"(I64) -> Ptr;
    COPY_RELEASE = "bn_rt_copy_release"(Ptr, Ptr) -> Void;
    CALLBACK_ADOPT = "bn_rt_callback_adopt"(Ptr, I32, I64) -> I64;
    CALLBACK_COPY_ENTER = "bn_rt_callback_copy_enter"(Ptr, I32, I64) -> Ptr;
    CALLBACK_COPY_LEAVE = "bn_rt_callback_copy_leave"(Ptr) -> Void;
    CALLBACK_COPY_STATICS = "bn_rt_callback_copy_statics"(Ptr) -> Ptr;
    TASK_ADOPT = "bn_rt_task_adopt"(Ptr, I32) -> I64;
    TASK_COPY_ENTER = "bn_rt_task_copy_enter"() -> Ptr;
    TASK_COPY_LEAVE = "bn_rt_task_copy_leave"(Ptr) -> Void;
    TASK_FAILED = "bn_rt_task_failed"(Ptr) -> I32;
    TASK_OUTPUT_FORWARD = "bn_rt_task_output_forward"() -> Void;
    TASK_SHARE = "bn_rt_task_share"(Ptr, I32) -> Ptr;
    TASK_SHARE_DROP = "bn_rt_task_share_drop"(Ptr) -> Void;
    TASK_STOPPED = "bn_rt_task_stopped"(Ptr, I32) -> I32;
    TEMPORAL_DATE_PARSE = "bn_rt_temporal_date_parse"(Ptr) -> I32;
    TEMPORAL_TIME_PARSE = "bn_rt_temporal_time_parse"(Ptr) -> I32;
    TEMPORAL_TIMESTAMP_PARSE = "bn_rt_temporal_timestamp_parse"(Ptr) -> I64;
    TEMPORAL_TIMESTAMP_FORMAT = "bn_rt_temporal_timestamp_format"(I64) -> Ptr;
    TEMPORAL_TIMEZONE_OFFSET = "bn_rt_temporal_timezone_offset"(Ptr, I64) -> I32;
    TEMPORAL_TIMEZONE_IS_DST = "bn_rt_temporal_timezone_is_dst"(Ptr, I64) -> I32;
    TEMPORAL_TIMESTAMP_AT_ZONE = "bn_rt_temporal_timestamp_at_zone"(I64, Ptr) -> Ptr;
    TEMPORAL_TIMESTAMP_FROM_LOCAL = "bn_rt_temporal_timestamp_from_local"(I32, I32, Ptr) -> I64;
    NET_ADDRESS_IS_IPV4 = "bn_rt_net_address_is_ipv4"(Ptr) -> I32;
    NET_ADDRESS_IS_IPV6 = "bn_rt_net_address_is_ipv6"(Ptr) -> I32;
    NET_ADDRESS_IS_LINK_LOCAL = "bn_rt_net_address_is_link_local"(Ptr) -> I32;
    NET_ADDRESS_IS_LOOPBACK = "bn_rt_net_address_is_loopback"(Ptr) -> I32;
    NET_ADDRESS_IS_MULTICAST = "bn_rt_net_address_is_multicast"(Ptr) -> I32;
    NET_ADDRESS_IS_PRIVATE = "bn_rt_net_address_is_private"(Ptr) -> I32;
    NET_ADDRESS_PARSE = "bn_rt_net_address_parse"(Ptr, Ptr) -> I32;
    NET_ADDRESSES_COUNT = "bn_rt_net_addresses_count"(Ptr) -> I32;
    NET_ADDRESSES_FREE = "bn_rt_net_addresses_free"(Ptr) -> Void;
    NET_ADDRESSES_GET = "bn_rt_net_addresses_get"(Ptr, I32, Ptr) -> I32;
    NET_ADDRESSES_RETAIN = "bn_rt_net_addresses_retain"(Ptr) -> I32;
    NET_CIDR_CONTAINS = "bn_rt_net_cidr_contains"(Ptr, I32, Ptr) -> I32;
    NET_CIDR_PARSE = "bn_rt_net_cidr_parse"(Ptr, Ptr, Ptr) -> I32;
    NET_HANDLE_CLOSE = "bn_rt_net_handle_close"(I64) -> I32;
    NET_UDP_PACKET_RETAIN = "bn_rt_net_udp_packet_retain"(I64) -> I32;
    NET_UDP_PACKET_RELEASE = "bn_rt_net_udp_packet_release"(I64) -> I32;
    NET_NEIGHBOR = "bn_rt_net_neighbor"(Ptr, Ptr) -> I32;
    NET_PING = "bn_rt_net_ping"(Ptr, I32, Ptr, Ptr) -> I32;
    NET_RESOLVE = "bn_rt_net_resolve"(Ptr, I32, Ptr) -> I32;
    NET_REVERSE = "bn_rt_net_reverse"(Ptr, I32, Ptr) -> I32;
    NET_TCP_ACCEPT = "bn_rt_net_tcp_accept"(I64, I32, Ptr) -> I32;
    NET_TCP_CONNECT = "bn_rt_net_tcp_connect"(Ptr, I32, I32, Ptr) -> I32;
    NET_TCP_LISTEN_WITH_BACKLOG = "bn_rt_net_tcp_listen_with_backlog"(Ptr, I32, I32, Ptr) -> I32;
    NET_TCP_LISTENER_LOCAL_ENDPOINT = "bn_rt_net_tcp_listener_local_endpoint"(I64, Ptr, Ptr) -> I32;
    NET_TCP_READ = "bn_rt_net_tcp_read"(I64, Ptr, I32, Ptr) -> I32;
    NET_TCP_SET_TIMEOUTS = "bn_rt_net_tcp_set_timeouts"(I64, I32, I32) -> I32;
    NET_TCP_SHUTDOWN_READ = "bn_rt_net_tcp_shutdown_read"(I64) -> I32;
    NET_TCP_SHUTDOWN_WRITE = "bn_rt_net_tcp_shutdown_write"(I64) -> I32;
    NET_TCP_STREAM_LOCAL_ENDPOINT = "bn_rt_net_tcp_stream_local_endpoint"(I64, Ptr, Ptr) -> I32;
    NET_TCP_STREAM_REMOTE_ENDPOINT = "bn_rt_net_tcp_stream_remote_endpoint"(I64, Ptr, Ptr) -> I32;
    NET_TCP_WRITE = "bn_rt_net_tcp_write"(I64, Ptr, I32, Ptr) -> I32;
    NET_UDP_BIND = "bn_rt_net_udp_bind"(Ptr, I32, Ptr) -> I32;
    NET_UDP_LOCAL_ENDPOINT = "bn_rt_net_udp_local_endpoint"(I64, Ptr, Ptr) -> I32;
    NET_UDP_PACKET_COPY_TO = "bn_rt_net_udp_packet_copy_to"(I64, Ptr, I32, Ptr) -> I32;
    NET_UDP_PACKET_SIZE = "bn_rt_net_udp_packet_size"(I64) -> I32;
    NET_UDP_PACKET_SOURCE = "bn_rt_net_udp_packet_source"(I64, Ptr, Ptr) -> I32;
    NET_UDP_PACKET_TRUNCATED = "bn_rt_net_udp_packet_truncated"(I64) -> I32;
    NET_UDP_RECEIVE_HANDLE = "bn_rt_net_udp_receive_handle"(I64, I32, I32, Ptr) -> I32;
    NET_UDP_SEND_TO = "bn_rt_net_udp_send_to"(I64, Ptr, I32, Ptr, I32, Ptr) -> I32;
    POLICY_CHECK = "bn_rt_policy_check"(I32) -> Void;
    POLICY_FILESYSTEM_ROOT = "bn_rt_policy_filesystem_root"(I32, Ptr) -> I32;
    POLICY_FILESYSTEM_SANDBOXED = "bn_rt_policy_filesystem_sandboxed"() -> I32;
    POLICY_INIT = "bn_rt_policy_init"(I32, I64) -> I32;
    PRINT_BEGIN = "bn_rt_print_begin"(I32) -> Void;
    PRINT_BYTE = "bn_rt_print_byte"(I32) -> Void;
    PRINT_CLASS = "bn_rt_print_class"(Ptr) -> Void;
    PRINT_CSTR = "bn_rt_print_cstr"(Ptr) -> Void;
    PRINT_DATE = "bn_rt_print_date"(I32) -> Void;
    PRINT_END = "bn_rt_print_end"(Ptr) -> I32;
    PRINT_FLOAT = "bn_rt_print_float"(Double) -> Void;
    PRINT_FLOAT32 = "bn_rt_print_float32"(Double) -> Void;
    PRINT_INT = "bn_rt_print_int"(I64) -> Void;
    PRINT_STR = "bn_rt_print_str"(Ptr, I64) -> Void;
    PRINT_TIME = "bn_rt_print_time"(I32) -> Void;
    PRINT_UINT = "bn_rt_print_uint"(I64) -> Void;
    RANDOM_NEXT = "bn_rt_random_next"() -> Double;
    PROGRAM_RUN = "bn_rt_program_run"(Ptr, I32, Ptr, I64) -> I32;
    RANDOM_SEED = "bn_rt_random_seed"(I64) -> I32;
    SETMODE = "_setmode"(I32, I32) -> I32;
    STACK_CHECK = "bn_rt_stack_check"(Ptr, I64) -> I32;
    STR_ASC = "bn_rt_str_asc"(Ptr) -> I64;
    STR_CHAR_UTF8 = "bn_rt_str_char_utf8"(I64) -> I64;
    STR_CONCAT = "bn_rt_str_concat"(Ptr, I64, Ptr, I64) -> Ptr;
    STR_CONCAT_OWNED = "bn_rt_str_concat_owned"(Ptr, I64, Ptr, I64) -> Ptr;
    STR_CMP = "bn_rt_str_cmp"(Ptr, Ptr) -> I32;
    STR_EQ = "bn_rt_str_eq"(Ptr, Ptr) -> I32;
    STR_FROM_CHAR = "bn_rt_str_from_char"(I64) -> Ptr;
    STR_FROM_PACKED = "bn_rt_str_from_packed"(I64) -> Ptr;
    STR_INDEX_UTF8 = "bn_rt_str_index_utf8"(Ptr, I32, Ptr) -> I64;
    STR_CSTR_COPY = "bn_rt_cstr_copy"(Ptr) -> Ptr;
    STR_INPUT = "bn_rt_input_line"(Ptr) -> Ptr;
    STR_INPUT_FAILED = "bn_rt_input_failed"() -> I32;
    STR_LEN = "bn_rt_str_len"(Ptr) -> I32;
    STR_RELEASE = "bn_rt_str_release"(Ptr) -> I32;
    STR_RETAIN = "bn_rt_str_retain"(Ptr) -> I32;
    STR_VAL = "bn_rt_str_val"(Ptr) -> Double;
    TEXT_FLOAT = "bn_rt_text_float"(Double) -> Ptr;
    TEXT_FLOAT32 = "bn_rt_text_float32"(Double) -> Ptr;
    TEXT_INT = "bn_rt_text_int"(I64) -> Ptr;
    TEXT_UINT = "bn_rt_text_uint"(I64) -> Ptr;
    TRAP_REPORT = "bn_rt_trap_report"(Ptr, I64, I64, I64, I64) -> Void;
    TRAP_REPORT_FAILURE = "bn_rt_trap_report_failure"(Ptr) -> Void;
    FAILED = "bn_rt_failed"() -> I32;
    RUN_ENDED = "bn_rt_run_ended"() -> I32;
    RUN_ENTER = "bn_rt_run_enter"() -> Void;
    RUN_LEAVE = "bn_rt_run_leave"() -> Void;
    LIBRARY_CALL_SITE = "bn_rt_library_call_site"(Ptr) -> Ptr;
    LIBRARY_DESTRUCTOR = "bn_rt_library_destructor"(Ptr) -> Ptr;
    LIBRARY_TASK_ENTER = "bn_rt_library_task_enter"(Ptr) -> Void;
    UNLOCK_FILE = "_unlock_file"(Ptr) -> Void;
    VECTOR_DIMENSIONS = "bn_rt_vector_dimensions"(Ptr, I32, I32, Ptr) -> Void;
    VECTOR_GATHER = "bn_rt_vector_gather"(Ptr, Ptr, Ptr, I32, I64) -> Void;
    VECTOR_STORE = "bn_rt_vector_store"(Ptr, Ptr, Ptr, I32, I64) -> Void;
    VECTOR_NEST = "bn_rt_vector_nest"(Ptr, Ptr, Ptr, Ptr, I32, I64) -> Void;
}

/// `printf`, the one variadic function the backend calls.
pub(crate) const PRINTF: VariadicFn<1> = VariadicFn {
    name: "printf",
    ret: I32,
    params: [Ptr],
};

declarations! {
    BN_RT_DECLARATIONS =
    POLICY_INIT POLICY_CHECK POLICY_FILESYSTEM_SANDBOXED POLICY_FILESYSTEM_ROOT ENV_GET ENV_HAS CONFIG_GET CONFIG_SET
    EXEC_RUN EXEC_RESULT_RETURN_CODE EXEC_RESULT_STDOUT EXEC_RESULT_STDERR EXEC_RESULT_CLOSE
    EXEC_RESULT_RETAIN FILE_OPEN FILE_NEW
    FILE_CLOSE FILE_RELEASE FILE_RETAIN FILE_READ_ALL FILE_READ_LINE FILE_WRITE FILE_WRITE_LINE
    FILE_READ_BYTES FILE_WRITE_BYTES FS_EXISTS FS_DELETE_FILE FS_GET_CURRENT_DIRECTORY
    FS_SET_CURRENT_DIRECTORY FS_CREATE_DIRECTORY FS_REMOVE_DIRECTORY FS_IS_DIRECTORY FS_OPEN_NEW
    FS_COPY FS_MOVE STACK_CHECK PROGRAM_RUN VECTOR_NEST VECTOR_DIMENSIONS
    VECTOR_GATHER VECTOR_STORE CLOCK_NOW CLOCK_TIMER
    RANDOM_SEED RANDOM_NEXT CONSOLE_CLS CONSOLE_BEEP CONSOLE_PRINT_AT CONSOLE_NUM_COLS
    CONSOLE_NUM_ROWS STR_ASC STR_CONCAT PRINT_STR TEXT_INT TEXT_UINT TEXT_FLOAT
    TEXT_FLOAT32 STR_CHAR_UTF8
    STR_RELEASE STR_RETAIN
    NET_ADDRESS_PARSE NET_ADDRESS_IS_IPV4 NET_ADDRESS_IS_IPV6 NET_ADDRESS_IS_LOOPBACK
    NET_ADDRESS_IS_PRIVATE NET_ADDRESS_IS_LINK_LOCAL NET_ADDRESS_IS_MULTICAST NET_CIDR_PARSE
    NET_CIDR_CONTAINS NET_PING NET_REVERSE NET_NEIGHBOR NET_RESOLVE NET_ADDRESSES_COUNT
    NET_ADDRESSES_GET NET_ADDRESSES_FREE NET_ADDRESSES_RETAIN NET_UDP_BIND NET_TCP_CONNECT
    NET_TCP_LISTEN_WITH_BACKLOG NET_TCP_ACCEPT NET_TCP_LISTENER_LOCAL_ENDPOINT
    NET_UDP_LOCAL_ENDPOINT NET_TCP_STREAM_LOCAL_ENDPOINT NET_TCP_STREAM_REMOTE_ENDPOINT
    NET_TCP_WRITE NET_TCP_READ NET_TCP_SET_TIMEOUTS NET_TCP_SHUTDOWN_READ NET_TCP_SHUTDOWN_WRITE
    NET_HANDLE_CLOSE NET_UDP_SEND_TO NET_UDP_RECEIVE_HANDLE NET_UDP_PACKET_SIZE
    NET_UDP_PACKET_TRUNCATED NET_UDP_PACKET_COPY_TO NET_UDP_PACKET_SOURCE
    NET_UDP_PACKET_RETAIN NET_UDP_PACKET_RELEASE HOST_NUM_PROCS
    ;
    TEMPORAL_DECLARATIONS =
    TEMPORAL_DATE_PARSE TEMPORAL_TIME_PARSE TEMPORAL_TIMESTAMP_PARSE TEMPORAL_TIMESTAMP_FORMAT
    TEMPORAL_TIMEZONE_OFFSET TEMPORAL_TIMEZONE_IS_DST TEMPORAL_TIMESTAMP_AT_ZONE TEMPORAL_TIMESTAMP_FROM_LOCAL
    FAILED
    ;
    STRING_CONCAT_DECLARATIONS =
    STR_CONCAT STR_CONCAT_OWNED MALLOC LLVM_MEMCPY_P0_P0_I64
    ;
    ARC_DECLARATIONS = ARC_REGISTER ARC_RETAIN ARC_RELEASE ARC_FINISH_DESTROY ARC_ADDRESS RELEASE_OPEN RELEASE_CLOSE RELEASE_DRAIN;
    PRINT_DECLARATIONS = PRINTF PRINT_STR PRINT_BEGIN PRINT_END PRINT_CSTR PRINT_CLASS PRINT_INT PRINT_UINT PRINT_BYTE;
    PRINT_FLOAT_DECLARATIONS = PRINT_FLOAT PRINT_FLOAT32;
    PRINT_TEMPORAL_DECLARATIONS = PRINT_DATE PRINT_TIME;
    STRING_OPS_DECLARATIONS = STR_LEN STR_INDEX_UTF8 STR_CMP STR_EQ STR_FROM_CHAR STR_FROM_PACKED STR_CONCAT STR_CSTR_COPY STR_RELEASE STR_RETAIN;
    HEAP_COPY_DECLARATIONS = MALLOC LLVM_MEMCPY_P0_P0_I64;
    INPUT_DECLARATIONS = STR_INPUT STR_INPUT_FAILED;
    WINDOWS_STDIO_LOCK_DECLARATIONS = ACRT_IOB_FUNC LOCK_FILE UNLOCK_FILE;
    POSIX_STDIO_LOCK_DECLARATIONS = FLOCKFILE FUNLOCKFILE;
}

/// `memcmp`: byte equality of a long integer vector (`composite_compare`).
pub(crate) fn memcmp() -> Intrinsic {
    let params = vec![LlvmType::Ptr, LlvmType::Ptr, LlvmType::I64];
    Intrinsic {
        name: "memcmp",
        ret: LlvmType::I32,
        params,
    }
}

/// `llvm.memmove.p0.p0.i64`: the copy of a fixed vector's elements, a move
/// because a vector may be stored into the slot it came from.
pub(crate) fn memmove() -> Intrinsic {
    let params = vec![LlvmType::Ptr, LlvmType::Ptr, LlvmType::I64, LlvmType::I1];
    Intrinsic {
        name: "llvm.memmove.p0.p0.i64",
        ret: LlvmType::Void,
        params,
    }
}

/// `llvm.stacksave.p0`: the end of the stack in use, below the vectors of the
/// current frame, for the stack check. (`llvm.frameaddress` is above them.)
pub(crate) fn stack_pointer() -> Intrinsic {
    Intrinsic {
        name: "llvm.stacksave.p0",
        ret: LlvmType::Ptr,
        params: Vec::new(),
    }
}

/// `{ T, i1 } @name(T, T)`: an integer operation that reports overflow.
pub(crate) fn overflow(name: &'static str, ty: LlvmType) -> Intrinsic {
    let ret = LlvmType::Struct(vec![ty.clone(), LlvmType::I1]);
    Intrinsic {
        name,
        ret,
        params: vec![ty.clone(), ty],
    }
}

/// `T @name(T, T)`: a floating-point power.
pub(crate) fn float_power(name: &'static str, ty: LlvmType) -> Intrinsic {
    Intrinsic {
        name,
        ret: ty.clone(),
        params: vec![ty.clone(), ty],
    }
}

#[cfg(test)]
#[path = "runtime_abi_tests.rs"]
mod tests;

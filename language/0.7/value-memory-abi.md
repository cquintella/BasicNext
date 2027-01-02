# Value, memory, and ABI contract

> Canonical: `language/0.7/value-memory-abi.md`\
> Status: **0.6.5 object contract specified; implementation evidence remains per-wave.** The rows below are the normative ownership/lifetime invariants for ARC objects; they do not state which ones a backend serves.

## Why this exists

Extracting **`bn_value`** fixes *Rust* coupling (e.g. dataframe ↔ runtime), but it does **not** by itself establish **equivalence** between objects in the interpreter and objects in a native image linked with **`bn_rt`**.

`bn_rt` provides the native runtime interface. This contract specifies the
identity, lifetime, dispatch, layout, and error rules that keep interpreted
and compiled programs equivalent over their shared IR.

## Hierarchy

1. **Language specification** defines observable behaviour (including `Error`, traps, ARC lifetime, static init, and numeric rules).
2. **Executable reference** (`bn_runtime` + interpreter `Value`/`bn_value`) implements that behaviour for tests.
3. **Compiled path** (`bn_llvm` + **`bn_rt`** + layout) must match the specification on the supported subset. The [compiler capability inventory](../../tests/compiler-capabilities.json) records that subset and its executable evidence.

Internal representations **may differ** between interpret and native (tagged heap vs structs/pointers). **Observable** identity, aliasing, lifetime, dispatch, and ABI results must not.

## Sharing `bn_rt` with the interpreter

There is already useful sharing of **`bn_rt`** helpers from the interpreter (e.g. clock and console). That pattern should be **expanded when it clarifies a single HOST/ABI truth**, without forcing identical in-memory layouts:

| Prefer shared `bn_rt` (or thin wrappers) when… | Prefer distinct internals when… |
| --- | --- |
| Behaviour is a HOST/native boundary (time, console I/O, math that must match linked binaries) | Representation is an interpreter optimization (tagged `Value`, GC/arena details) |
| Conformance tests would otherwise fork two copies of the same syscall story | Layout is only meaningful after LLVM emission |

Sharing helpers ≠ claiming that interpreter `Value` bits equal native object bits.

The 0.6.5 plan moved interpreter special cases behind `bn_rt` or modules
exporting a C ABI. The current [native member contract](0.7.md#native-members-and-hostnativehandle-070)
defines how a binding descriptor, a bodyless declaration, and a provider
symbol form a native member. Modules that advertise native APIs must supply
the corresponding provider implementations. Core ABI symbols exercised by
compiled programs are catalogued below.

---

## Release-slice ABI rows (0.6.5)

The following rows are the concrete ABI slice currently exercised by compiled
programs. Fields marked “borrowed” are valid only for the duration stated by
the call; a callee must not retain them. A returned handle is opaque and is
closed by its owning `*_close` operation.

| Boundary | Representation | Ownership / lifetime | Failure class | Evidence |
| --- | --- | --- | --- | --- |
| BN integer `BYTE`/`INT8`/`INT16`/`INT32`/`INT64` and unsigned widths | LLVM `i8`/`i16`/`i32`/`i64`; signedness is an operation rule, not a different bit layout | Value copied; no pointer ownership | Checked language overflow/trap path, never LLVM poison | `src/llvm.rs`; `tests/codegen_tests.rs` numeric fixtures |
| BN `FLOAT32` / `FLOAT64` | LLVM `float` / `double` | Value copied | BN floating semantics; no `nsw`/`nuw` flags | `src/llvm.rs`; `tests/codegen_tests.rs` |
| BN `STRING` passed to `bn_rt` | LLVM `ptr` to a payload. A 16-byte header precedes it: atomic count, then byte length. A heap `STRING` also has 16 bytes before that header, private to `bn_rt`: no other code reads them or frees the block. A trailing NUL follows the payload. The length is authoritative | The buffer count is the value copy. `bn_rt_str_retain` / `bn_rt_str_release` adjust it. A count of `u64::MAX` is immortal. The callee borrows the payload for the call | A count past `i64::MAX`, or a release of zero, traps with a catalog sentence. A boundary that forbids U+0000 returns `Error` | `crates/bn_rt/src/string.rs`; `crates/bn_llvm/src/llvm/layout.rs` |
| `INPUT()` result stored in a local variable | Heap STRING from `bn_rt_input_line`, or the payload of the static `@.bn_eof` sentinel | The assignment releases the previous STRING. End of input does not free a buffer; the sentinel is immortal | A null return from the runtime selects the EOF payload; when `bn_rt_input_failed` reports a failed read instead, the program stops at the `INPUT` with `INPUT_ERROR`, as on `bni` | `crates/bn_llvm/src/llvm/input_runtime.rs`; `crates/bn_rt/src/string.rs` |
| `BNValue` dispatch argument/result | `#[repr(C)] { kind: u32, flags: u32, payload: union }`; byte payload is `(const u8*, u32)` | Task copies the value; pointer payload is borrowed for task duration; result storage is caller-owned | `BNDispatchStatus`, distinct from language `Error` | `crates/bn_rt/src/dispatch_abi.rs` layout tests |
| `BnCallbackError` | `#[repr(C)] { code: u32, message: char*, message_length: u32, domain: char*, operation: char*, cause: char* }`, 48 bytes | The receiver owns one reference to each non-null text and releases it with `string_release` | The `Error` a task or callback returned; null texts when it failed without returning one | `crates/bn_abi_layout/src/callback.rs` |
| Opaque network/dispatch handles | LLVM/C `i64` handle | Owning close operation invalidates the handle; use-after-close returns status/diagnostic | Runtime handle failure, never undefined behaviour | `src/llvm/runtime.rs`; `tests/runtime.rs` handle fixtures |
| BNData structural frame handles | `BNDataFrameHandle = u64`; borrowed `BNDataFrameColumnView` inputs are copied into the runtime registry | `create` copies names/values; `append_*`/`select` return new owning handles; `bn_rt_dataframe_close` invalidates exactly one handle; input views are never retained | `BNDataFrameStatus`: invalid argument, invalid handle, or contract error; no undefined behavior for rejected bounds/layout | `crates/bn_rt/src/dataframe_abi.rs` ABI test; empty-frame lifecycle lowered in `crates/bn_llvm/src/llvm/vectors.rs` |
| BNMath scalar and reduction ops | Scalar: `i64`/`double` values passed and returned by value; Vector reduction: borrowed buffer `ptr` + element count `i32` | Callee borrows array slice for duration of reduction call; does not retain or free buffer | Return status/NaN on empty or domain errors | `crates/bn_rt/src/stats.rs`; `crates/bn_llvm/src/llvm/math.rs` |
| Temporal and string helpers (`bn_rt_print_*`, `bn_rt_str_*`) | Dates/times passed as scalar `i32`/`i64`; strings passed as LLVM `ptr` to the payload (16-byte header with atomic count and length precedes it) | Callee borrows pointer for duration of query/print; does not free or mutate | Status or fallback representation | `crates/bn_llvm/src/llvm/functions.rs`; `crates/bn_rt/src/lib.rs` |
| `INTEGER OR NULL` | LLVM `{ i1, i32 }`: field 0 is `true` exactly for `NULL`; field 1 holds the integer payload and is zero when null | Passed and returned by value; no owned storage | `PRINT` emits `NULL` for a set tag and the signed integer otherwise | `examples/linear_collections.bn`; `tests/cli.rs` |

### Alternative values (0.6)

An alternative value holds exactly one of its declared members; `IS`
answers from what it holds, on both backends. Order of members does not
matter and widening keeps the value (0.7.md, "Alternative types: identity
and assignment"). Native layouts:

| Alternative | LLVM layout | Which member it holds | Status |
| --- | --- | --- | --- |
| `INTEGER OR NULL` | `{ i1, i32 }` | field 0 `true` for `NULL` | implemented |
| `FLOAT OR NA` | `{ i1, double }` | field 0 `true` for `NA` | implemented |
| `T OR Error` and the `HOST.Net` / `FS.File` results | `{ i1, ptr, i64 }`, `{ i1, ptr }`, `{ i1, ptr, i32 }` | field 0 `true` for `Error` (field 1: error record) | implemented |
| `Class OR NULL`, `STRUCT OR NULL` | `ptr` | `null` for `NULL` | implemented |
| `STRING OR NULL` | `{ i32 tag, ptr, i64 }` | `null` pointer for `NULL`; a STRING payload otherwise | implemented |
| `STRING OR EOF` | `ptr` | payload of the static `EOF` sentinel (`@.bn_eof`, offset 16) or a STRING payload | implemented |
| every other alternative | `{ i32, ptr, i64 }` | field 0: `bn_types::alternatives::member_code` of the member held | implemented |

In the general layout, a pointer payload (`STRING` buffer, object, `Error` record, function address,
vector data, STRUCT storage) is in field 1 and a scalar or length payload (`STRING` byte length) in field 2: integers extended
by their signedness, `FLOAT64` bit-cast, `FLOAT32` extended to `double`,
`BOOLEAN` as 0 or 1, a vector or string length. `NULL`, `NA` and `EOF` have no payload.
Member codes depend only on the member, and the code of a vector includes its
dimensions: `T[2]`, `T[3]` and `T[2][3]` have three codes, and every dimension
known only at run time has one. Moving a value between general layouts
keeps its tag when the destination has the same member. It takes the tag of the
member that receives it otherwise: a `T[3]` in an alternative whose only vector
of `T` that takes it is `T[n]`, or a typed pointer in one with `POINTER TO VOID`. Two class members share the object code; `IS`
compares the class name the object carries, as virtual dispatch does.
Function members share the function tag and compare by function address.

The payload of a fixed vector or STRUCT points to storage of its own when
kept in a binding, parameter, or field. A native function returning such
an alternative receives a pointer to result storage from the caller. It
copies the active aggregate there before returning the alternative value.

A local alternative may have a vector of computed dimensions as a member. Its
field 1 then points at the heap buffer of the copy that the declaration or the
assignment made, freed when that instruction has copied twice more or when the
function ends: the content that a store replaces stays readable until its
references are released.
References within that aggregate transfer with the returned value. A
STRUCT in the existing native status layout uses its counted heap box.

The compiler sets the destructor name with `bn_rt_library_destructor(member)`
and receives the previous name for restoration. It starts a worker run with
`bn_rt_library_task_enter(context)`, which restores the originating call
from that task's context. The names and call-site pointers are borrowed from
constants in the compiled program. The context lives until the worker
finishes or the task is cancelled.

### ARC object ownership rows

| Boundary | Representation | Ownership / lifetime invariant | Invalid operation | Evidence required |
| --- | --- | --- | --- | --- |
| Strong class binding | Interpreter `Value::Object { handle, class }`; native opaque object handle | Assignment, parameter passing, and return retain one strong reference. Scope exit and reassignment release exactly that binding. The object is destroyed only when the strong count reaches zero. | Use after the binding has been released is a language diagnostic; no force-dispose. | F1–F3, F10 on interpret and native support rows where implemented |
| Weak class binding | `AS WEAK ClassName [OR NULL]`; native weak handle or nullable object pointer | Creating a weak binding never increments the strong count. When the last strong reference is released, reads produce `NULL`; weak storage is cleared without running the destructor twice. | Dereferencing a dead weak value is `NULL`, not undefined memory. | F4 |
| Explicit `RELEASE` | Binding identity, never an element removal operation | `RELEASE x` releases one strong binding (or ends a primary/aggregate binding). It never invalidates aliases that still hold a strong reference. `RELEASE a[i]` is invalid for fixed vectors. | Releasing an already released binding reports `DOUBLE_RELEASE`; using it reports `USE_AFTER_RELEASE`. | F5–F10 |
| Struct/vector aggregate | Inline aggregate containing nested values | Releasing the aggregate releases nested strong fields/elements in language order. The aggregate storage remains structurally valid until its binding ends; fixed-vector indices are never punched into holes. | Element release as removal is rejected. | F7–F9 |
| Destructor boundary | Private interpreter callback / native destructor entry | Destructor runs exactly once at strong count zero, before storage is reclaimed. Reentrant release observes a destroying state and cannot run the destructor again. | Reentrant or repeated destruction reports a stable double-release diagnostic. | F2, F3, F10, M4 matrix |
| ABI object handle | Opaque `u64`/pointer plus runtime type metadata; layout is target-owned | ABI calls borrow object pointers for the duration of the call unless the symbol explicitly says retain/transfer. Returned handles are owned by the caller and must be closed/released exactly once. | Stale or wrong-generation handles return a runtime status/diagnostic, never UB. | `bn_rt` layout tests and support-matrix fixtures |

Object fields use the target ABI size and natural alignment of their LLVM
representation. In particular, the vector/pointer fat value `{ ptr, i32 }`
occupies 16 bytes at 8-byte alignment on the supported native ABI; a following
field cannot overlap its pointer, length, or padding. Class allocation follows
the validated `Module.field_layouts` base-first field sequence and rounds the
complete instance size to its maximum field alignment. `FieldSlot` is a
language-IR positional address, not an ABI byte offset: LLVM derives byte
offsets from the slot's declared type and target alignment, while the
interpreter uses the same validated slot to address its private positional
record storage. `FieldId` and its interned spelling are IR/diagnostic metadata;
they never cross a native ABI boundary or appear in an interpreter record.

### Complete `bn_rt` Symbol Ownership for LLVM-Emitted Symbols

The table below catalogs ownership and lifetime for all symbols declared in `BN_RT_DECLS` and `BN_RT_MATH_DECLS`:

| Symbol Group | Symbols | Parameter Ownership | Return / Out-Parameter Ownership | Invalidation / Lifetime |
| --- | --- | --- | --- | --- |
| **Execution Policy** | `bn_rt_policy_init(version, ceiling)`, `bn_rt_policy_check(status)` (emitted `Start` stops the process on a non-zero init status), `bn_rt_policy_filesystem_sandboxed()`, `bn_rt_policy_filesystem_root(write, path)` | `version`, `ceiling`, and `write` scalars copied; `path` is a NUL-terminated borrowed UTF-8 pointer for the call | Return code `i32` (0 = OK) | Process-wide policy can only narrow. Sandboxing clears prior roots; each accepted root is pinned by the runtime and remains owned until process exit. |
| **DataFrame Lifecycle & Transforms** | `bn_rt_dataframe_create`, `bn_rt_dataframe_close`, `bn_rt_dataframe_row_count`, `bn_rt_dataframe_column_count`, `bn_rt_dataframe_add_*`, `bn_rt_dataframe_append_*`, `bn_rt_dataframe_convert_*`, `bn_rt_dataframe_count_na`, `bn_rt_dataframe_drop_na`, `bn_rt_dataframe_fill_na`, `bn_rt_dataframe_copy_*`, `bn_rt_dataframe_get_*`, `bn_rt_dataframe_join`, `bn_rt_dataframe_read_csv`, `bn_rt_dataframe_write_csv`, `bn_rt_dataframe_reduce`, `bn_rt_dataframe_retain`, `bn_rt_dataframe_select`, `bn_rt_dataframe_set_*`, `bn_rt_dataframe_slice`, `bn_rt_dataframe_transpose`, `bn_rt_dataframe_zscore`, `bn_rt_dataframe_column_name_owned` | Column names, string views, CSV paths borrowed `ptr` for duration of call; handle `u64` copied | Out pointer receives owned `u64` handle or count/value scalar; status `i32` (0 = OK) | `bn_rt_dataframe_close` destroys frame in registry; subsequent calls on closed handle fail with invalid handle status |
| **Console & Clock** | `bn_rt_clock_now`, `bn_rt_clock_timer`, `bn_rt_console_cls`, `bn_rt_console_cls_color`, `bn_rt_console_beep`, `bn_rt_console_print_at`, `bn_rt_console_print_at_color`, `bn_rt_console_hide_cursor`, `bn_rt_console_show_cursor`, `bn_rt_console_flush`, `bn_rt_console_set_foreground`, `bn_rt_console_num_cols`, `bn_rt_console_num_rows`, `bn_rt_console_num_colors`, `bn_rt_console_read_at`, `bn_rt_keyboard_key_available`, `bn_rt_keyboard_poll_key`, `bn_rt_keyboard_is_down`, `bn_rt_keyboard_flush` | Scalars copied; string `ptr` in `print_at` / `print_at_color` borrowed; `read_at` and keyboard out-pointers caller-allocated | Timestamp `i64`, count `i32` (`< 0` on error), or status `i32` (`0 = OK`, `1 = Error` with report recorded); `read_at` writes an owned BN `STRING` `ptr` to its out-pointer | Console session buffers output until `flush` / `PRINT` / `EPRINT` / `INPUT` / `beep` / exit and restores cursor, SGR, and keyboard terminal state on trap or exit; `read_at` result follows normal `STRING` ownership |
| **Network Endpoints & Handles** | `bn_rt_net_address_parse`, `bn_rt_net_address_is_*`, `bn_rt_net_cidr_parse`, `bn_rt_net_cidr_contains`, `bn_rt_net_tcp_set_timeouts`, `bn_rt_net_tcp_shutdown_*`, `bn_rt_net_ping`, `bn_rt_net_reverse`, `bn_rt_net_neighbor`, `bn_rt_net_resolve`, `bn_rt_net_addresses_*`, `bn_rt_net_handle_close` | String `ptr` borrowed; out pointers caller-allocated | Out pointer populated; handles returned by value | Address lists are counted handles: `bn_rt_net_addresses_retain` adds a holder per binding, `bn_rt_net_addresses_free` removes one and the last frees the list; socket handles closed by `bn_rt_net_handle_close` |
| **TCP / UDP Streams** | `bn_rt_net_tcp_accept`, `bn_rt_net_tcp_connect`, `bn_rt_net_tcp_listen_with_backlog`, `bn_rt_net_tcp_listener_local_endpoint`, `bn_rt_net_tcp_read`, `bn_rt_net_tcp_stream_*_endpoint`, `bn_rt_net_tcp_write`, `bn_rt_net_udp_bind`, `bn_rt_net_udp_local_endpoint`, `bn_rt_net_udp_packet_*`, `bn_rt_net_udp_receive_handle`, `bn_rt_net_udp_send_to` | For write/send: buffer `ptr` borrowed read-only; for `tcp_read` and `udp_packet_copy_to`: buffer `ptr` is caller-allocated storage populated by callee; handles copied | Out pointer receives bytes transferred or new stream handle | Streams/listeners invalidated by `bn_rt_net_handle_close`; UDP packet views invalidated by next receive on same handle |
| **Dispatch & Concurrency** | `bn_rt_dispatch_queue_*`, `bn_rt_dispatch_submit`, `bn_rt_dispatch_await`, `bn_rt_dispatch_cancel`, `bn_rt_dispatch_ticket_*`, `bn_rt_dispatch_group_*`, `bn_rt_dispatch_barrier_*`, `bn_rt_dispatch_semaphore_*`, `bn_rt_dispatch_mutex_*` | Function pointer and context `ptr` borrowed; queue/ticket handles copied | Ticket handle or completion status returned | Tickets closed by `bn_rt_dispatch_ticket_close`; synchronization primitives closed by matching `*_close`. Note: `bn_rt_dispatch_error_free` is exported by `bn_rt` for freeing error structs, pending emitted call generation |
| **BNMath Scalars & Temporal** | `bn_rt_math_iabs`, `bn_rt_math_isign`, `bn_rt_math_imin`, `bn_rt_math_imax`, `bn_rt_math_fabs`, `bn_rt_math_fsign`, `bn_rt_math_floor`, `bn_rt_math_ceil`, `bn_rt_math_trunc`, `bn_rt_math_exp`, `bn_rt_math_log*`, `bn_rt_math_sin`, `bn_rt_math_cos`, `bn_rt_math_tan`, `bn_rt_math_asin`, `bn_rt_math_acos`, `bn_rt_math_atan*`, `bn_rt_math_sqrt`, `bn_rt_math_degree_to_rad`, `bn_rt_math_rad_to_degree`, `bn_rt_math_pow`, `bn_rt_math_hypot`, `bn_rt_math_gcd`, `bn_rt_math_fmin`, `bn_rt_math_fmax`, `bn_rt_math_round`, `bn_rt_math_fma`, `bn_rt_math_todate`, `bn_rt_math_totime`, `bn_rt_math_totimestamp`, `bn_rt_math_tohour`, `bn_rt_math_toweekday`, `bn_rt_math_val`, `bn_rt_math_vector_statistic`, `bn_rt_math_vector_quantile`, `bn_rt_math_vector_covariance`, `bn_rt_math_vector_correlation`, `bn_rt_math_vector_mode`, `bn_rt_math_vector_min_integer`, `bn_rt_math_vector_max_integer`, `bn_rt_math_vector_min_float`, `bn_rt_math_vector_max_float`, `bn_rt_math_student_t`, `bn_rt_math_student_t_pvalue`, `bn_rt_math_student_t_quantile`, `bn_rt_math_vector_sum`, `bn_rt_math_vector_product`, `bn_rt_math_vector_dot`, `bn_rt_temporal_date_parse`, `bn_rt_temporal_time_parse`, `bn_rt_temporal_timestamp_parse`, `bn_rt_temporal_timestamp_format`, `bn_rt_temporal_timezone_offset`, `bn_rt_temporal_timezone_is_dst`, `bn_rt_temporal_timestamp_at_zone`, `bn_rt_temporal_timestamp_from_local` | Scalars copied by value | Return value computed and returned by value | Pure mathematical and temporal functions; no heap or persistent lifetime |
| **BNMath Vector Reductions** | `bn_rt_math_vmin_*`, `bn_rt_math_vmax_*`, `bn_rt_math_mean_*`, `bn_rt_math_median_*`, `bn_rt_math_quartile1_*`, `bn_rt_math_quartile3_*`, `bn_rt_math_range_*`, `bn_rt_math_stdev_*`, `bn_rt_math_variance_*`, `bn_rt_math_mode_*` | Array `ptr` borrowed for call; length `i32` copied | Scalar reduction value returned; mode writes into caller-owned buffer | Read-only slice access; callee neither mutates nor frees the buffer |
| **String Operations** | `bn_rt_str_len`, `bn_rt_str_index_utf8`, `bn_rt_str_char_utf8`, `bn_rt_str_from_packed`, `bn_rt_str_asc`, `bn_rt_str_cmp`, `bn_rt_str_eq`, `bn_rt_str_concat`, `bn_rt_str_concat_owned`, `bn_rt_str_val`, `bn_rt_print_str`, `bn_rt_print_date`, `bn_rt_print_time`, `bn_rt_print_float`, `bn_rt_print_float32` | `ptr` borrowed for call duration | Scalar result; an indexed character is a fresh STRING built from the packed scalar (`bn_rt_str_from_packed`) | Operations on immutable string buffers. `PRINT` of a STRING uses the header length. `bn_rt_str_cmp` returns `-1`, `0` or `1` in UTF-8 byte order, which is Unicode scalar order; `bn_rt_str_concat_owned` consumes a uniquely owned left operand whose binding/temporary ends at the concatenation |
| **Scalar Text (`AS STRING`)** | `bn_rt_text_int(i64)`, `bn_rt_text_uint(i64)`, `bn_rt_text_float(double)`, `bn_rt_text_float32(double)` | Scalars copied; narrower integers sign- or zero-extended to 64 bits; `FLOAT32` widened to `double` | Owned STRING `ptr` (16-byte header with count 1 and length, payload, trailing NUL), same allocation as `bn_rt_str_concat` | Text is `bn_types::text`, shared with the interpreter and `PRINT`; `BOOLEAN` selects the `TRUE`/`FALSE` constants without a call |
| **BNCrypto Operations** | `bn_rt_crypto_bytes_*`, `bn_rt_crypto_key_*`, `bn_rt_crypto_random_bytes`, `bn_rt_crypto_generate_nonce`, `bn_rt_crypto_generate_key`, `bn_rt_crypto_import_key`, `bn_rt_crypto_slice`, `bn_rt_crypto_sha256`, `bn_rt_crypto_sha512`, `bn_rt_crypto_hmac`, `bn_rt_crypto_hmac_verify`, `bn_rt_crypto_argon2id`, `bn_rt_crypto_seal`, `bn_rt_crypto_open`, `bn_rt_crypto_sign`, `bn_rt_crypto_verify`, `bn_rt_crypto_public_key`, `bn_rt_crypto_dsa_*`, `bn_rt_crypto_kem_*`, `bn_rt_crypto_to_pem`, `bn_rt_crypto_from_pem`, `bn_rt_crypto_crc32*`, `bn_rt_crypto_adler32`, `bn_rt_crypto_xxhash64`, `bn_rt_crypto_verify_file_checksum` | Buffer `ptr` borrowed with length for call duration; key/byte handles `u64` copied | Status `i32` (0 = OK); out-pointer receives newly allocated `u64` byte/key handle or string | Byte buffers and keys allocated in crypto handle registries; caller owns handle and must release via `bn_rt_crypto_bytes_release` / `bn_rt_crypto_key_release` |
| **BNCompress Operations** | `bn_rt_compress_deflate`, `bn_rt_compress_inflate`, `bn_rt_compress_gzip`, `bn_rt_compress_gunzip`, `bn_rt_compress_deflate_text`, `bn_rt_compress_inflate_text`, `bn_rt_compress_gzip_text`, `bn_rt_compress_gunzip_text`, `bn_rt_compress_bytes_*`, `bn_rt_zip_*` | Buffer `ptr` borrowed; handles `u64` copied | Status `i32` (0 = OK); out-pointer receives newly allocated `u64` byte/zip handle or string | Byte buffers and ZipArchive handles allocated in compress registries; caller owns handle and must release via `bn_rt_compress_bytes_release` / `bn_rt_zip_release` |
| **BNJson Document & DOM Operations** | `bn_rt_json_object`, `bn_rt_json_array`, `bn_rt_json_parse`, `bn_rt_json_stringify`, `bn_rt_json_release`, `bn_rt_json_retain`, `bn_rt_json_clone`, `bn_rt_json_get_*`, `bn_rt_json_set_*`, `bn_rt_json_append_*`, `bn_rt_json_has`, `bn_rt_json_kind`, `bn_rt_json_length` | Key and JSON text `ptr` borrowed with length; scalars copied; child handles passed to `set_json` / `append_json` are moved (ownership transferred) | Status `i32`; out-pointer receives new handle `u64` or scalar; `stringify` returns owned STRING `ptr` (16-byte header with count 1 and length) | Handlers registered in runtime registry; `bn_rt_json_release`, `bn_rt_json_retain` recursively destroys entire DOM tree and invalidates handle |
| **BNLog Logging Operations** | `bn_rt_log_logger_new`, `bn_rt_log_logger_retain`, `bn_rt_log_logger_close`, `bn_rt_log_logger_delete`, `bn_rt_log_logger_write`, `bn_rt_log_logger_access`, `bn_rt_log_logger_flush`, `bn_rt_log_logger_set_level`, `bn_rt_log_logger_set_defaults`, `bn_rt_log_logger_set_access_defaults`, `bn_rt_log_client_access` | Logger target/name/message `ptr` borrowed for call duration; level and config scalars copied; handle `u64` copied. `bn_rt_log_client_access` borrows method, URL and `name\nvalue\n` header text for the call | Status `i32`; `logger_new` writes owned handle `u64` to out-pointer. `bn_rt_log_client_access` writes one access record and does not take the logger | Loggers managed via reference counting; `delete` removes logger from registry and releases underlying resources |
| **HOST.Exec Process Execution** | `bn_rt_exec_run`, `bn_rt_exec_result_retain`, `bn_rt_exec_result_close`, `bn_rt_exec_result_return_code`, `bn_rt_exec_result_stdout`, `bn_rt_exec_result_stderr` | Command, args, and stdin string buffers borrowed for call duration; handle `u64` copied | Status `i32`; out-pointer receives a result handle `u64` with one holder; `stdout`/`stderr` lend the STRING `ptr` the result owns (a binding that keeps it retains it) | A counted handle: `retain` adds a holder for each binding, `close` removes one and the last frees the result and its STRINGs; a released id is `USE_AFTER_RELEASE`, never another result |
| **HOST Environment & Platform Query** | `bn_rt_env_get`, `bn_rt_env_has`, `bn_rt_host_num_procs`, `bn_rt_random_seed`, `bn_rt_random_next` | Environment key `ptr` borrowed for call; seed scalar `i64` copied | `env_get` writes owned STRING `ptr` (16-byte header with count 1 and length) or null sentinel; others return scalar `i32`/`i64` by value | Ephemeral queries; no retained state or persistent handles |
| **HOST Configuration Registry** | `bn_rt_config_get(key, out)` | Borrowed BN STRING key and caller-owned output slot | Writes an owned BN STRING to the output slot on success, or null on error; returns status `i32` | Reads the selected registry without transferring any file handle |
| **HOST Configuration Registry Update** | `bn_rt_config_set(key, value)` | Borrowed BN STRING key and value | Status `i32` | Commits one authorized registry update without transferring any handle |
| **File System** | `bn_rt_file_new` (`NEW FS.File()`, a never-opened file), `bn_rt_file_open`, `bn_rt_file_close`, `bn_rt_file_retain`, `bn_rt_file_release`, `bn_rt_file_read_all`, `bn_rt_file_read_line`, `bn_rt_file_write`, `bn_rt_file_write_line`, `bn_rt_file_read_bytes`, `bn_rt_file_write_bytes`, `bn_rt_fs_exists`, `bn_rt_fs_delete_file`, `bn_rt_fs_get_current_directory`, `bn_rt_fs_set_current_directory`, `bn_rt_fs_create_directory`, `bn_rt_fs_remove_directory`, `bn_rt_fs_is_directory`, `bn_rt_fs_open_new` (0.6.12: a handle of a new owner-only file), `bn_rt_fs_copy`, `bn_rt_fs_move` | Path/text `ptr` borrowed for the call; byte buffers borrowed with an explicit length; handles `u64` copied | Status `u32` (0 OK, 1 invalid, 2 error, 3 capability denied, 4 `EOF`); out pointers receive the handle, an owned string, a byte count, or a flag | Semantics are `bn_rt::file`, shared with the interpreter. `Close` keeps the handle as a closed file. The handle starts at one strong reference; `bn_rt_file_retain` adds one and `bn_rt_file_release` drops one, closing the file when the last reference goes. Note: `bn_rt_file_string_free` is exported by `bn_rt` for libc free of read strings, pending emitted call generation |
| **Runtime diagnostics** | `bn_rt_trap_report`, `bn_rt_trap_report_failure` | Text `ptr` to a constant `bnc` rendered at compile time (`@.bn_trap_*` / `@.bn_trapset_*`), borrowed; runtime facts as two `i128`, each passed as `i64` low and high halves (`i128` has no portable C ABI) | None; they print to stderr and the emitted code then leaves through its trap exit | The program embeds no catalog: slots in the text take the runtime facts, or the named facts a runtime function recorded (`RuntimeFailure`) |
| **Diagnostics of one run** (0.7.md, "Isolation and conformance") | `bn_rt_run_enter()`, `bn_rt_run_leave()`, `bn_rt_run_ended()`, `bn_rt_failed()`, `bn_rt_task_failed(out_error)` | None but `out_error`, the caller-owned error record of a task or callback | `bn_rt_run_ended` is `1` when the diagnostic just reported ended the task or callback under way on the thread, else `0`, and the emitted code leaves through its trap exit; `bn_rt_failed` is `1` when a runtime function recorded a failure its site has still to report; `bn_rt_task_failed` writes code 6 with a `Cause` the record's reader releases, and returns that status | Per thread, between `enter` and `leave`, which nest; `leave` makes the diagnostic of the outer run, if one ends it, current again. A run that ends this way releases the temporaries its frames own, runs no `DESTRUCTOR`, and leaves its counted objects to the end of its program copy. `INVALID_IR` and `LIBRARY_CONTRACT_BROKEN` always end the program |
| **Program copy of a callback** (0.7.md, "Isolation and conformance") | `bn_rt_callback_copy_enter(arguments, count, statics_bytes)`, `bn_rt_callback_copy_statics(token)`, `bn_rt_callback_adopt(token, index, id)`, `bn_rt_callback_copy_leave(token)`, `bn_rt_copy_release(statics, fields)` | The token owns the copy, one reference to each library object among the arguments, and the block that keeps the caller's `STATIC` fields | A callback may run on the thread of the program that called the library, whose fields and objects are current again after `leave`. `bn_rt_callback_adopt` gives the id of an argument in the copy, or `id` itself when only the library reads it. A copy does not begin while a diagnostic ends the run under way on the thread, nor while a finished copy is taken down: a native destructor may call then (0.7.md, "Zero strong → destructor"). `bn_rt_copy_release` ends a task's copy too: every live object is held while the emitted `statics` and `fields` release what the copy owns, so no `DESTRUCTOR` runs | Null token: the callback fails with status 1 |
| **Stack depth** (0.7.md, "Recursion depth") | `bn_rt_stack_check(frame, bytes)`, `bn_rt_program_run(start, argc, argv, thread_storage)` | `frame` is the end of the stack in use by the caller, below its vectors (`llvm.stacksave`), borrowed; `bytes`, the size of the largest frame the call may enter; `start`, the entry of the program, runs once, on a thread with the stack of the program; `thread_storage`, the bytes of the thread-local globals of the program, is added to the stack asked for, because some systems take it from there | `bn_rt_program_run` returns the exit status of `start`; `bn_rt_stack_check` returns `1` when a BN call from `frame` would exhaust the running thread's stack, else `0`; the emitted code then reports `STACK_OVERFLOW` and leaves through its trap exit | On a program thread the count starts at its entry; on another, and as the last bound, the bounds come from the operating system, once per thread |
| **Release of what an object held** (0.7.md, "Zero strong → destructor") | `bn_rt_release_open()`, `bn_rt_release_defer(step, payload, line, column)`, `bn_rt_release_close(from)`, `bn_rt_release_drain(from)` | `step`, an emitted function `void(ptr, i32, i32)` that gives one reference up; `payload`, the object header or the handle it gives up; `line` and `column`, the place of the release; `from`, a position `open` or `close` returned | `open` returns where the entries of an object start; `close` returns the same position, or `-1` when the object held nothing; the others return nothing | The queue belongs to the thread and owns each deferred reference until `drain` runs its step, the first one of the newest object first. Every `open` is followed by its `close` on the same thread, and the release that started the destruction calls `drain`. An object is freed before what it held is released, so a chain of any length takes the stack of one object |
| **Nested fixed vectors** | `bn_rt_vector_nest(rows, leaves, source, dimensions, rank, element_bytes)` | `rows`, `leaves`: the row and element areas of the target's storage block (`{ [rows x { ptr, i32 }], [elements x T], [rank x i32] }`); `source`: the outermost rows of a vector of the same shape, or null; `dimensions`: `rank` (≥ 2) `i32`s inside the block | None; it links every row of the target to its own storage, then copies the elements of `source` (nothing when `source` is null or the target itself) | A copy never shares a row: each binding, argument, return buffer and `STATIC` owns its block |
| **Vectors of computed dimensions** | `bn_rt_vector_dimensions(rows, length, rank, dimensions)`, `bn_rt_vector_gather(leaves, source, dimensions, rank, element_bytes)`, `bn_rt_vector_store(target, source, dimensions, rank, element_bytes)` | `rows`, `source`, `target`: the outermost rows of a vector; `length`: how many there are; `dimensions`: `rank` `i32`s on the caller's stack, written by the first and read by the others; `leaves`: room for every element | None; `dimensions` writes what the vector holds (`0` below a level without rows), `gather` copies the elements of `source` one after the other, `store` copies them over those of `target`, whose rows stay | The declaration owns the buffers of its rows (linked by `bn_rt_vector_nest`) and elements, and an assignment never moves them |
| **`Error` records** | `bn_rt_error_new(domain, code, operation, message, cause)`, `bn_rt_error_owner(status, owner)`, `bn_rt_error_take(failed, operation)`, `bn_rt_error_wrap(failed, value, operation)`, `bn_rt_error_field(error, field)`, `bn_rt_error_code`, `bn_rt_error_print`, `bn_rt_error_set_report`, `bn_rt_start_error(code, error)` | The constructor retains its four STRING operands. A failed native call supplies its canonical module through `owner` independently of the report. Status/flag copied; `operation` and `value` borrowed; the three texts of `set_report` are plain NUL-terminated strings a library built, borrowed for the call, never STRING payloads | A native `Error` is `{ i1 true, ptr, i64 code }` whose pointer is a refcounted runtime record (`Message`, `Operation`, `Cause`, `Domain`): `take` builds it from the failing call's recorded message and cause, `wrap` builds one from a plain message or retains and returns an existing record, and `field` reads 0 `Message`, 1 `Operation`, 2 `Cause`, 3 `Domain`, treating a non-record pointer as a plain message; `start_error` records the `START_ERROR` failure of an `Error` that `Start` returned, which the `Start` site reports (`bn_rt_trap_report_failure`) before the process ends with status 1, as on `bni` | Records share the refcount lifecycle (`bn_rt_str_retain` / `bn_rt_str_release`) and are freed when their last reference drops; `bn_rt` tracks live record addresses so a field read never misreads a plain string |
| **Region size rule** | `bn_rt_region_length(low, high, element_bytes)` | The element count of `NEW T[n]` as an `i128` split into its low (`u64`) and high (`i64`) halves, and the element size in bytes, copied | `0` when the region may be allocated; `1` after recording `ALLOCATION_SIZE_INVALID` or `ALLOCATION_TOO_LARGE`, which the `NEW` site reports (`bn_rt_trap_report_failure`) | The same rule `bni` applies (`bn_rt::region_length`); no allocation is made here |
| **ARC core** (emitted by `bnc`) | `bn_rt_arc_register(class, object, line, column)`, `bn_rt_arc_retain(id, line, column)`, `bn_rt_arc_release(id, line, column)`, `bn_rt_arc_finish_destroy(id)`, `bn_rt_arc_address(id)`, `bn_rt_arc_account_static(id)`, `bn_rt_arc_box_library(id, class)`, `bn_rt_arc_is_library_handle(id)`, `bn_rt_alloc_checked(bytes)`, `bn_rt_boxed_alloc(bytes)`, `bn_rt_boxed_retain(rc)`, `bn_rt_boxed_release(rc)` | `class` is a borrowed `'static` NUL-terminated class-name constant; `object` is the object's address, kept as an opaque number; `line` and `column` (`u32`) are the source position of the operation, written only by `BN_ARC_TRACE`; an object id is one `u64` (slot index in the high 32 bits, generation in the low 32), copied; `rc` is the base pointer of a refcounted boxed aggregate (`[i64 rc][payload]`) | `register` returns the new id with one strong reference, or traps and exits non-zero on invalid class name, slot exhaustion, or unavailable thread core; `retain` returns `0`, `release` `1` when it dropped the last reference (the object is being destroyed: run its destruction, then `finish_destroy`) or `0`; while it is being destroyed, `release` does nothing and `retain` returns `-1` after recording `DESTRUCTOR_RECEIVER_ESCAPE` (BDFL decision, 2026-12-09); `finish_destroy` returns `0`; these return `-1` after recording an `INVALID_IR` failure for a dead id; `address` returns the registered address while the object is alive (or the header box pointer for a boxed library handle), else null; `account_static` records an object id as intentionally rooted in a `STATIC` binding at normal `Start` exit so exit-time leak checks do not misreport it; `box_library` returns the unique 16-byte `[class_ptr, core_id]` header box for a live library handle whose registered class matches `class` (allocating it on first use, freed when the slot ends), else null; `is_library_handle` returns `1` when `id` names a live library handle in the thread's ARC core and `0` otherwise (zero, released, or an ordinary Basic Next `CLASS`); `alloc_checked` allocates `bytes` (at least 1) or traps with `ALLOCATION_TOO_LARGE`; `boxed_alloc` allocates and tracks a thread-local refcounted box (`rc = 1`), `boxed_retain` returns `0` or `-1`, and `boxed_release` returns `1` (retiring the box before the caller destroys and frees it), `0`, or `-1` | One core per process (`bn_rt::arc::ArcCore`, the same type `bni` uses per interpreter), plus a thread-local live-box set for boxed aggregates so forged, freed, or cross-thread box pointers fail closed before dereferencing. The core never reads or writes object memory. A weak binding stores only the id (8 bytes, as a pointer) and reads the object through `address`, so it reads `NULL` from the start of the destruction on; a slot reused by a later object gets a new generation, so an old id never reaches an object again. Note: `bn_rt_arc_dump` and `bn_rt_arc_info` are runtime diagnostic helpers, not emitted by `bnc` compiler passes |
| **BNSqlite Database Operations** | `bn_rt_sqlite_open`, `bn_rt_sqlite_open_read_only`, `bn_rt_sqlite_open_existing`, `bn_rt_sqlite_close`, `bn_rt_sqlite_retain`, `bn_rt_sqlite_exec`, `bn_rt_sqlite_query`, `bn_rt_sqlite_begin`, `bn_rt_sqlite_commit`, `bn_rt_sqlite_rollback`, `bn_rt_sqlite_changes`, `bn_rt_sqlite_last_insert_rowid` | Path/SQL `ptr` borrowed NUL-terminated UTF-8; connection handle `u64` copied | Status code `i32` (0 = OK); out pointer receives `u64` connection handle or `u64` DataFrame handle; `changes`/`last_insert_rowid` return `i64` | `bn_rt_sqlite_close`, `bn_rt_sqlite_retain` closes SQLite connection and releases file locks; operations on closed handles fail with `Sqlite.CLOSED`; query returns registered `BNDataFrameHandle` owned by caller |
| **BNFfi Foreign Function Interface** | `bn_rt_ffi_new_record`, `bn_rt_ffi_release`, `bn_rt_ffi_set_*`, `bn_rt_ffi_get_*`, `bn_rt_ffi_args_new`, `bn_rt_ffi_args_add`, `bn_rt_ffi_args_count`, `bn_rt_ffi_call`, `bn_rt_ffi_handle_result_value`, `bn_rt_ffi_handle_read_string`, `bn_rt_ffi_array_read_from`, `bn_rt_ffi_array_write_to` | Record handles `u64`, values scalar or string/array `ptr` | Status code `i32` (0 = OK) or scalar result; out pointers populated for strings | Zero leaks: records freed on `bn_rt_ffi_release`; dynamic calls executed via `libffi` without holding runtime locks |

The layout assertions cover the release slice on every supported target by
checking field offsets and alignment rather than baking a host pointer width
into the language contract. Interpreter `Value` remains a private tagged
representation; it is not ABI-visible.

## Scope of this contract

This document, the ABI records of `bn_abi.h` and the section on native
libraries of [0.7.md](0.7.md#capabilities-a-native-library-uses-077) are the
contract between a program and a native library. `bn_abi.h` is installed in
`share/bn/include`.

A native library is **trusted code**. It runs inside the process, with the
rights of the process, and nothing isolates it: the `uses` records are what the
library states about itself, and they bind the host services below, not calls
that the library makes to the operating system. `--sandbox` confines
Basic Next code, not native code.

### ABI versions

A host of ABI version *H* serves a library built for version *L* when *L* is
*H*, or when *L* is at least 1 and below *H*: a later version only appends
fields and services. Version 0 is not stable, and only a host of version 0
serves it. Any other library is refused before its code runs. The current
version is 0.

### Host services

`bn_ctx` leads to one table, `bn_host_v1`. A library checks `abi_version` and
the readable `size` before it calls a service (`BN_HOST_HAS_SLOT`). "Status"
means 0 for success and a negative `BN_HOST_ERR_*` code for a failure. A file
handle belongs to the library that opened it.

| Service | Arguments after the host | Owner of the result | Policy | Failure |
| --- | --- | --- | --- | --- |
| `allows` | capability name | none | answers from the policy | 0 when granted, 1 when refused |
| `console_write` | bytes, length | none | `Console` | status |
| `console_flush` | none | none | `Console` | status |
| `file_write` | file, bytes, length | none | checked at the open | status |
| `file_close` | file | ends the handle | a staged file: the write policy, again | status |
| `timestamp_ms` | none | none | none | none |
| `arc_register` | class, payload, destructor | the program holds one reference | none | 0 |
| `arc_resolve` | handle, class | the library's own payload | none | null |
| `arc_retain` | handle | adds one reference | none | -1 |
| `arc_release` | handle | ends one reference | none | -1 |
| `string_bytes` | text, out bytes, out length | borrowed for the call | none | status |
| `string_new` | bytes, length, out text | one reference, given to the library | none | status |
| `string_release` | text | ends one reference | none | status |
| `file_open` | path, mode, out file | handle of the library | `FileSystem`, roots, read-only | status |
| `file_read` | file, buffer, length, out count | none | checked at the open | status |
| `file_create_private` | path, out file | handle of the library | `FileSystem`, write | status |
| `file_discard` | file | ends the handle, removes the file | none | status |
| `path_authorize` | path, write | none | answers from the `FileSystem` policy | status |
| `file_seek` | file, offset, origin, out position | none | checked at the open | status |
| `dir_create_all` | path | none | `FileSystem`, write | status |
| `file_create_staged` | path, replace, out file | handle of the library | `FileSystem`, write | status |
| `ffi_path` | index, out text | one reference, given to the library | none | status |
| `copy_at_end` | action, word | the host keeps the action until the copy ends | none | status |
| `program_directory` | out text | one reference, given to the library | none | status |
| `socket_reserve` | none | one place in the socket quota | socket quota | status |
| `socket_release` | none | ends one place | none | status |
| `borrowed_region_id` | parameter index | none | none | 0 |

## Required contract areas (normative checklist)

The toolchain **must** document and test the following. Gaps here are architecture defects, not “implementation detail.”

### 1. Identity, copy, and aliasing

For objects, vectors, strings, and other language values:

- When two names / handles refer to the **same** object (aliasing) vs a **copy**.
- What assignment, parameter passing, and return do (share vs copy) per `language/0.7/0.7.md`.
- How vectors/strings behave under index update, concatenation, and slice-like operations the language defines.
- Equality vs identity where the language distinguishes them.

Interpret and compile must agree on these observables for the support subset.

### 2. Construction, destruction, `RELEASE`, and handle validity

- How values are **constructed** (defaults, constructors, static fields).
- How **`RELEASE`** (and scope/reassignment) affects binding and handle validity.
- When using a handle after delete / move is a **language trap** vs undefined/internal failure.
- Interaction with HOST resources (files, sockets) if a handle wraps them — deny/use-after-close rules.
- **Library host files** (BDFL decision, 2026-12-11). A file a native library opens through the host table (`file_open` of `bn_host_v1`) stays open until the library closes it with `file_close`, across library calls and on both backends; the host closes every file still open when the program ends. A handle belongs to the library that opened it: the native library a binding names, identified by its archive (BDFL decision, 2026-12-11); every member of that library, in any call and in any task, may use it. A handle that is unknown, already closed or opened by another library is refused alike: `file_write` and `file_read` return `HOST_ERR_BROKEN_PIPE`, `file_close` returns `HOST_ERR_BROKEN_PIPE`, and the file stays as it was. A program holds at most 256 open library files, all libraries together (BDFL decision, 2026-12-11): `file_open` and `file_open` past that bound return `HOST_ERR_OTHER` with no handle in the out slot, before any file is opened or created; closing a file frees its place. A call to these slots that belongs to no library call, as from a thread a library started, owns no file: it opens none (`HOST_ERR_PERMISSION_DENIED`) and every handle is unknown to it.
- **Library private files** (BDFL decision, 2026-12-17). The slots `file_create_private` and `file_discard` let a native library build an output privately and take it back if the work fails. Publication occurs on close (BDFL decision, 2026-12-19).
  - `file_create_private(host, path, out_file) -> i32` prepares a new regular file in owner-only storage on the destination filesystem. It does not create the destination entry. An existing entry at the destination, a symbolic link included, is `HOST_ERR_ALREADY_EXISTS`. A path the write policy refuses, or any path under a read-only policy, is `HOST_ERR_PERMISSION_DENIED`. A null, empty or invalid path or a null `out_file` is `HOST_ERR_INVALID_INPUT`. `*out_file` is set to `0` before any check. The handle is open for `file_write` and `file_read`, belongs to the calling library and counts in the bound of 256. Past that bound the call returns `HOST_ERR_OTHER` before the file is created.
  - An explicit successful `file_close` publishes the completed file atomically without replacing any destination entry. A destination that appears before publication is `HOST_ERR_ALREADY_EXISTS`. An unsuccessful close consumes the handle and takes back only the private output. If the host cannot establish private storage or guarantee publication without replacement, the operation fails with the applicable `HOST_ERR_*` status.
  - `file_discard(host, file) -> i32` takes back only the private output and consumes the handle. An unknown, closed or ordinary handle, or one that belongs to another library, is `HOST_ERR_BROKEN_PIPE` and nothing is closed or removed. If the entry in the private storage is no longer the file the host created, `file_close` publishes nothing, `file_discard` leaves that entry where it is, and both return `HOST_ERR_PERMISSION_DENIED`. An output still open during shutdown is discarded. No slot removes an arbitrary path.
  - A library checks the table's `abi_version` and readable `size` for each slot before calling it.
- **Library path authorization** (BDFL decision, 2026-12-19). One slot appended to `bn_host_v1` after `file_discard` lets a native library that opens a file itself, with its own engine (an embedded database that keeps its own journal and lock files), ask the host whether the file policy allows that file before it opens it.
  - `path_authorize(host, path, write) -> i32` answers with the live file policy for `path`, read access when `write` is `0` and write access when `write` is `1`: `BN_OK` when the policy allows it; `HOST_ERR_PERMISSION_DENIED` when the program has no file-system access, when the read or write roots exclude the path, or, for `write` `1`, under a read-only policy. The path is resolved as `HOST.FileSystem` resolves it, the current directory and symbolic links in its directories included. A null, empty or invalid path, or a `write` other than `0` or `1`, is `HOST_ERR_INVALID_INPUT`. The slot opens, creates and keeps nothing, and an answer is not a handle: the file is not counted in the bound of 256.
  - The answer holds for the moment of the call. A library that opens the file afterwards passes the same resolved path, opens it without following a final symbolic link, and accepts that the file system may change between the two steps; a library that needs no such window uses `file_open` or `file_create_private` instead.
  - A library checks the table's `abi_version` and readable `size` before calling the slot.
- **Library file seeking, directory creation, and staged replacement** (BDFL decision, 2026-12-21). Three slots appended to `bn_host_v1` after `path_authorize` let a native library stream random-access formats (such as ZIP archives) and extract directory trees entirely through the host policy without buffering files in memory or bypassing `HOST.FileSystem`:
  - `file_seek(host, file, offset, whence, out_pos) -> i32` repositions an open library file handle: `whence` is `BN_SEEK_START` (`0`), `BN_SEEK_CURRENT` (`1`), or `BN_SEEK_END` (`2`). `*out_pos` is set to `0` before any check. A null or unaligned `out_pos`, a `whence` outside `0..=2`, or a negative `offset` with `BN_SEEK_START` returns `HOST_ERR_INVALID_INPUT`. An unknown, closed, or another library's handle returns `HOST_ERR_BROKEN_PIPE`. On success, `*out_pos` receives the new byte offset from the start of the file and the call returns `BN_OK`.
  - `dir_create_all(host, path) -> i32` creates `path` and any missing parent directories under the live host write policy without traversing symbolic links (identical to `HOST.FileSystem.CreateDirectory`). A null, empty, or invalid path returns `HOST_ERR_INVALID_INPUT`. A path refused by policy or under a read-only/deny policy returns `HOST_ERR_PERMISSION_DENIED`. An existing directory returns `BN_OK`. The slot consumes no file handle.
  - `file_create_staged(host, path, replace, out_file) -> i32` stages an owner-only regular file on the destination filesystem for atomic publication on explicit `file_close` and rollback on `file_discard` or shutdown, with `replace = 0` matching `file_create_private` (refusing any existing destination with `HOST_ERR_ALREADY_EXISTS`) and `replace = 1` atomically replacing an existing regular file while still refusing symbolic links and directories (`HOST_ERR_PERMISSION_DENIED` / `HOST_ERR_ALREADY_EXISTS`). `*out_file` is set to `0` before any check. A null/empty/invalid path, a null `out_file`, or a `replace` other than `0` or `1` returns `HOST_ERR_INVALID_INPUT`. The handle counts in the 256-file bound and supports `file_read`, `file_write`, `file_seek`, `file_close`, and `file_discard`.
  - A library checks the table's `abi_version` and readable `size` for each slot before calling it.
- **C library directories** (BDFL decision, 2026-12-23). One slot appended to `bn_host_v1` after `file_create_staged` gives a native library that loads C shared objects by name the directories to search, in order: the `--ffi-path` options of `bni run`, then `host.libraries.ffi_paths` ([0.7.md](0.7.md#c-library-directories)).
  - `ffi_path(host, index, out) -> i32` writes the directory at `index`, counted from `0`, into `*out` as a host-owned `STRING` the library releases with `string_release`; the empty text marks the end of the list. A null `out`, or a directory whose name is not valid UTF-8, returns `HOST_ERR_INVALID_INPUT` with nothing to release.
  - A library checks the table's `abi_version` and readable `size` before calling the slot; a host without it has no such directories.
- **End of a module copy** (BDFL decision, 2026-12-23). A library whose state belongs to the program that holds it (a lock, for example) names the holder by its module copy, never by its thread: one thread runs many copies ([0.7.md](0.7.md), "Isolation and conformance").
  - `bn_ctx.copy` is the id of the module copy that makes the call, carried as an address nobody may read: every call of one copy has the same id, and no other copy of the process ever has it. Null means a host without module copies.
  - `copy_at_end(host, action, data) -> i32`, the slot after `ffi_path`, runs `action(data)` once when the module copy of this call ends: a task or a library callback when it returns, stops, or fails; the last action registered runs first, on the thread of the copy, after its code. `data` is a word the host only hands back. A null `action` returns `HOST_ERR_INVALID_INPUT`.
  - A library checks the table's `abi_version` and readable `size` before calling the slot; without it, a library must refuse what depends on the end of a copy.
- **Program directory and socket quota.** Three slots appended to `bn_host_v1` after `copy_at_end` give a native library two facts only the host has.
  - `program_directory(host, out) -> i32` writes the directory of the program into `*out` as a host-owned `STRING` the library releases with `string_release`: that of the entry `.bn` file under `bni`, that of the executable a `bnc` build produced. The empty text means a program with no file (source given on the command line, an interactive session). A null `out`, or a directory whose name is not valid UTF-8, returns `HOST_ERR_INVALID_INPUT` with nothing to release.
  - `socket_reserve(host) -> i32` takes one place in the socket-handle quota of the process ([0.7.md](0.7.md)) for a socket the library is about to open, or returns `HOST_ERR_OTHER` when none is free. `socket_release(host) -> i32` gives the place back once the socket is closed. A library image has a counter of its own, so a library that opens sockets itself counts them here and nowhere else.
  - A library may keep `socket_reserve` and `socket_release` and call them with a null `host`, on any thread and outside a library call: they are valid for the life of the process.
  - A library checks the table's `abi_version` and readable `size` before calling a slot.

- **Borrowed region identity** (BDFL decision, 2026-12-28). The optional `borrowed_region_id(host, parameter) -> u64` slot follows `socket_release` in `bn_host_v1`. In an interpreter library call, the zero-based binding parameter index identifies a region only when a constructor is receiving a pinned buffer for that region. The slot returns the region's ARC identity, or `0` if there is none. It neither retains the region nor exposes its address. The library checks the table's version and size before calling the slot. A library that needs a borrow to outlive the call refuses it if the host cannot supply its identity. Compiled regions already carry their ARC identity in their allocation header.

### 3. Method dispatch, interfaces, and static initialization

- How method / interface dispatch selects the implementation (vtable, dictionary, IR-level call targets).
- Obligations of `IMPLEMENTS` / interface conformance at runtime for both backends.
- **Static initialization** order, cycles (`STATIC_INITIALIZATION_CYCLE` and related), and when init runs relative to `Start` / module load — same story for interpret and linked binaries.

### 4. Layout, alignment, and representation at native boundaries

For the compile path (and any FFI/`bn_rt` surface):

- Documented **layout and alignment** of BN values that cross into native code (structs, vectors headers, string representation, fat pointers, etc.).
- Which IR types map to which C/LLVM types in `bn_rt`.
- What is **ABI-visible** vs private to the interpreter heap.

Interpret need not use the same layout *internally*, but any value that is defined to be ABI-visible must round-trip / observe consistently when both paths exercise the same HOST/ABI helper.

### 5. Ownership of ABI arguments and results

For every `bn_rt` / extern entry used by lowering:

- Who **owns** pointer arguments (borrow vs transfer).
- Who frees results; aliasing with callee-stored pointers.
- Thread-/reentrancy constraints where relevant.
- No silent double-free or leak that the language model would forbid.

The “known extern call set” in the LLVM ↔ `bn_rt` row is the **index**; each entry needs these ownership rules, not only a symbol name.

### 6. `Error` vs language trap vs internal runtime failure

Three distinct classes (names may map to diagnostic codes / exit paths):

| Class | Meaning | Typical handling |
| --- | --- | --- |
| **`Error` (language)** | First-class / documented error value or `OR Error` result | Program-visible; may be returned/propagated per language rules |
| **Language trap** | Violation of a language dynamic rule (e.g. invalid handle use, banned operation) | Abort or documented trap semantics — **not** silently turned into `poison` or UB |
| **Internal runtime / toolchain failure** | Bug or invariant break inside interpreter, `bn_rt`, or linker glue | Toolchain diagnostic / abort; must not be confused with a normal `Error` value |

Compile must not map language traps to LLVM undefined behaviour without an explicit, tested lowering that preserves the language meaning.

### 7. Native member result statuses (0.7.7)

A native member whose result can fail or be `NA` returns an `i32` status;
the value, and the `NA` flag when there is one, travel through
out-parameters that the caller initialises and passes last, in this order.
One rule holds for every such member: **a non-zero status is never data**
(BDFL decision, 2026-12-16).

| Declared result | Out-parameters | Status `0` | Non-zero status |
| --- | --- | --- | --- |
| `T OR Error` | value | the value | an `Error` built from the call's report |
| `T` with a `stop` record in the descriptor | value | the value | a stop at the call: the declared diagnostic the report names, otherwise `LIBRARY_CONTRACT_BROKEN` |
| `FLOAT OR NA` | value, then `NA` flag (`u8`) | `NA` when the flag is non-zero, otherwise the value | a stop at the call: the declared diagnostic the report names (the descriptor may declare `stop` lines for the member), otherwise `LIBRARY_CONTRACT_BROKEN` |
| `T OR NA OR Error` | value, then `NA` flag (`u8`) | `NA` when the flag is non-zero, otherwise the value | an `Error` built from the call's report |
| `Error OR NA` | none | `NA` | an `Error` built from the call's report |

- `NA` is reported through the flag, or by status `0` for `Error OR NA`;
  a provider never signals `NA` with a non-zero status.
- A member that declares no `Error` alternative cannot return one: every
  non-zero status of `FLOAT OR NA` stops the program, so a broken provider
  contract is never read as `NA` or as a value.
- `FLOAT OR NA` is the only `T OR NA` result a native member may have (BDFL
  decision, 2026-12-26). `OR NA` over any other type, `FLOAT32` included, is
  `BINDING_INVALID` before the program runs, declared by the module signature
  or by a `native` record, with or without a `stop` record; `T OR NA OR Error`
  is not restricted by this rule.
- A `stop` record names the member and, optionally, the diagnostics it may
  stop with (`stop<TAB>Member<TAB>ID+ID`). Without diagnostics
  (`stop<TAB>Member`) the member still crosses with a status: its failures
  stop with `LIBRARY_CONTRACT_BROKEN`, so a provider never has to answer a
  failure with a value (BDFL decision, 2026-12-16). Its result word in the
  `bn-interface-3` hash is `T|stop:` with no ids. A `VOID` member with a `stop` record
  crosses with the status alone, no out-parameter; its result word is
  `void|stop:` followed by its declared ids.
- Both backends and both loading modes (static archive, shared object)
  apply the same reading. The result word of a `FLOAT OR NA` member in the
  `bn-interface-3` hash is `f64|na|stop:` followed by its declared stop ids
  joined by `+` (possibly none), so a provider built for an earlier result
  layout fails the interface check when it loads.

---

## Numeric lowering obligations (interpret ↔ LLVM)

Numeric behaviour is part of the language contract (`language/0.7/0.7.md`, "Arithmetic expressions and numeric conversions"). Lowering to LLVM must state, for each op:

- Whether overflow/underflow is a **language error/trap**, wrapping, saturating, or unspecified — **as the BN spec says**.
- How that maps to LLVM instructions and flags.

### Example (non-negotiable warning): `add nsw` ≠ BN overflow error

LLVM’s `add` with the **`nsw`** (no signed wrap) flag means: if signed overflow occurs, the result is **poison** — not a structured BN `Error`, and not a defined trap by itself. See the official LangRef:

- [LLVM Language Reference — `add` instruction](https://llvm.org/docs/LangRef.html#add-instruction)

Therefore:

- Emitting `add nsw` (or `nuw`) **does not** automatically implement “BN integer overflow → language error.”
- If BN requires a checked overflow, lowering must emit an **explicit** check / intrinsic / `bn_rt` helper whose failure path matches the language (`Error` or trap), and conformance tests must cover it on **both** backends.
- If BN defines wrapping, lowering must use ops that match wrapping — not `nsw` “and hope.”

Poison, `undef`, and similar LLVM concepts are **toolchain hazards**; they are not synonyms for BN `Error`.

---

## Relation to crates

| Crate | Role under this contract |
| --- | --- |
| **`bn_value`** | Interpreter-facing value/handle payloads; extract breaks Rust cycles — **not** a substitute for ABI equivalence docs |
| **`bn_runtime`** | Executable reference heap/dispatch; may call shared `bn_rt` helpers |
| **`bn_rt`** | Native helpers / ABI surface for linked images; documented ownership + layout |
| **`bn_llvm`** | Must lower IR respecting this contract and the numeric obligations above |
| **`bn_ir`** | IR ops that imply value semantics must be interpretable under this contract |

## Conformance expectation

Fixtures for identity and aliasing, `DELETE` and handles, dispatch and static
initialization, ABI round-trips, and numeric overflow must run on the
interpreter and on the compiler's supported subset. Compare observable
results across both backends where both apply. See the [ARC conformance checklist](arc-conformance.md)
for ownership and lifetime fixtures.

An unauthorized `HOST` operation is an [execution-policy](0.7.md#execution-policy)
failure. It is a language `Error` value when the operation's contract defines
that result.

## See also

- [Integration test index](../../tests/INDEX.md)
- [Compiler capability verification](../../tests/codegen/compiler_capabilities.rs)
- [BN IR model, validation, and backend handoff](../../crates/bn_ir/src/lib.rs)
- [Core contracts and their authority](README.md)
- [LLVM LangRef — `add`](https://llvm.org/docs/LangRef.html#add-instruction)

## Json document handles (0.6.1c)

| Group | Symbols (representative) | Ownership | Fail-closed |
| --- | --- | --- | --- |
| Lifecycle | `bn_rt_json_object`, `bn_rt_json_array`, `bn_rt_json_parse`, `bn_rt_json_stringify`, `bn_rt_json_release`, `bn_rt_json_retain`, `bn_rt_json_clone` | handle `i64`/`u64` in the single `bn_rt` table; `release` invalidates exactly one handle | invalid handle / bounds → status / null sentinel per entry point |
| Object DOM | `bn_rt_json_set_*`, `bn_rt_json_get_*`, `bn_rt_json_has`, `bn_rt_json_kind`, `bn_rt_json_length`, `bn_rt_json_set_json`, `bn_rt_json_get_json` | `set_json` **moves** child; `get_json` allocates a fresh handle | missing key / wrong kind / depth → error status |
| Array DOM | `bn_rt_json_append_*`, `bn_rt_json_*_at` | `append_json` / `set_json_at` **move** | OOB / wrong kind / depth → error status |

Full llvm-declared list is in the index below (every `bn_rt_json_*` declared in `crates/bn_llvm/src/llvm/runtime.rs`).

## LLVM-declared runtime symbol index (0.6.5)

The exact declaration index below complements the ownership groups above.
`tests/codegen/compiler_capabilities.rs` verifies each symbol against the built core runtime archive (`libbn_rt.a` on Unix or `bn_rt.lib` on Windows), rather than treating source text as proof
of an exported ABI. This index does not expand the advertised language subset.

```text llvm-emitted-bn-rt-symbols
bn_rt_dataframe_add_boolean
bn_rt_dataframe_add_float
bn_rt_dataframe_add_string
bn_rt_dataframe_append_columns
bn_rt_dataframe_append_rows
bn_rt_dataframe_convert_float
bn_rt_dataframe_count_na
bn_rt_dataframe_drop_na
bn_rt_dataframe_fill_na
bn_rt_dataframe_convert_integer
bn_rt_dataframe_copy_float
bn_rt_dataframe_copy_integer
bn_rt_dataframe_get_boolean
bn_rt_dataframe_get_float
bn_rt_dataframe_get_integer
bn_rt_dataframe_get_string
bn_rt_dataframe_join
bn_rt_dataframe_read_csv
bn_rt_dataframe_reduce
bn_rt_dataframe_retain
bn_rt_dataframe_select
bn_rt_dataframe_set_label
bn_rt_dataframe_slice
bn_rt_dataframe_transpose
bn_rt_dataframe_write_csv
bn_rt_dataframe_zscore
bn_rt_env_get
bn_rt_env_has
bn_rt_config_get
bn_rt_config_set
bn_rt_exec_result_close
bn_rt_exec_result_retain
bn_rt_exec_result_return_code
bn_rt_exec_result_stderr
bn_rt_exec_result_stdout
bn_rt_exec_run
bn_rt_ffi_args_add
bn_rt_ffi_args_count
bn_rt_ffi_args_new
bn_rt_ffi_array_read_from
bn_rt_ffi_array_write_to
bn_rt_ffi_call
bn_rt_ffi_get_bool
bn_rt_ffi_get_double
bn_rt_ffi_get_float
bn_rt_ffi_get_int16
bn_rt_ffi_get_int32
bn_rt_ffi_get_int64
bn_rt_ffi_get_int8
bn_rt_ffi_get_uint16
bn_rt_ffi_get_uint32
bn_rt_ffi_get_uint64
bn_rt_ffi_get_uint8
bn_rt_ffi_handle_read_string
bn_rt_ffi_handle_result_value
bn_rt_ffi_new_record
bn_rt_ffi_release
bn_rt_ffi_set_array
bn_rt_ffi_set_bool
bn_rt_ffi_set_double
bn_rt_ffi_set_float
bn_rt_ffi_set_int16
bn_rt_ffi_set_int32
bn_rt_ffi_set_int64
bn_rt_ffi_set_int8
bn_rt_ffi_set_string
bn_rt_ffi_set_uint16
bn_rt_ffi_set_uint32
bn_rt_ffi_set_uint64
bn_rt_ffi_set_uint8
bn_rt_file_close
bn_rt_file_release
bn_rt_file_retain
bn_rt_file_read_all
bn_rt_file_read_line
bn_rt_file_write
bn_rt_file_write_line
bn_rt_file_read_bytes
bn_rt_file_write_bytes
bn_rt_fs_exists
bn_rt_fs_delete_file
bn_rt_fs_get_current_directory
bn_rt_fs_set_current_directory
bn_rt_fs_create_directory
bn_rt_fs_remove_directory
bn_rt_fs_is_directory
bn_rt_fs_open_new
bn_rt_fs_copy
bn_rt_fs_move
bn_rt_file_open
bn_rt_file_new
bn_rt_trap_report
bn_rt_trap_report_failure
bn_rt_library_destructor
bn_rt_library_task_enter
bn_rt_program_run
bn_rt_stack_check
bn_rt_vector_dimensions
bn_rt_vector_gather
bn_rt_vector_nest
bn_rt_vector_store
bn_rt_alloc_checked
bn_rt_arc_account_static
bn_rt_arc_account_visit
bn_rt_arc_address
bn_rt_arc_box_library
bn_rt_arc_is_library_handle
bn_rt_arc_finish_destroy
bn_rt_arc_register
bn_rt_arc_release
bn_rt_arc_retain
bn_rt_boxed_alloc
bn_rt_boxed_release
bn_rt_boxed_retain
bn_rt_error_code
bn_rt_error_new
bn_rt_error_owner
bn_rt_error_print
bn_rt_error_set_report
bn_rt_start_error
bn_rt_region_length
bn_rt_release_close
bn_rt_release_defer
bn_rt_release_drain
bn_rt_release_open
bn_rt_print_begin
bn_rt_print_byte
bn_rt_print_class
bn_rt_print_cstr
bn_rt_print_date
bn_rt_print_end
bn_rt_print_float
bn_rt_print_float32
bn_rt_print_int
bn_rt_print_str
bn_rt_print_time
bn_rt_print_uint
bn_rt_str_cmp
bn_rt_str_concat
bn_rt_str_concat_owned
bn_rt_str_eq
bn_rt_str_len
bn_rt_library_call_site
bn_rt_log_client_access
bn_rt_log_logger_access
bn_rt_log_logger_close
bn_rt_log_logger_delete
bn_rt_log_logger_flush
bn_rt_log_logger_new
bn_rt_log_logger_retain
bn_rt_log_logger_set_access_defaults
bn_rt_log_logger_set_defaults
bn_rt_log_logger_set_level
bn_rt_log_logger_write
bn_rt_clock_now
bn_rt_clock_timer
bn_rt_console_beep
bn_rt_console_cls
bn_rt_console_cls_color
bn_rt_console_flush
bn_rt_console_hide_cursor
bn_rt_console_num_colors
bn_rt_console_num_cols
bn_rt_console_num_rows
bn_rt_console_print_at
bn_rt_console_print_at_color
bn_rt_console_read_at
bn_rt_console_set_foreground
bn_rt_console_show_cursor
bn_rt_keyboard_flush
bn_rt_keyboard_is_down
bn_rt_keyboard_key_available
bn_rt_keyboard_poll_key
bn_rt_host_num_procs
bn_rt_input_line
bn_rt_input_failed
bn_rt_cstr_copy
bn_rt_dataframe_close
bn_rt_dataframe_column_count
bn_rt_dataframe_create
bn_rt_dataframe_row_count
bn_rt_dispatch_await
bn_rt_dispatch_barrier_close
bn_rt_dispatch_barrier_create
bn_rt_dispatch_barrier_wait
bn_rt_dispatch_cancel
bn_rt_dispatch_group_close
bn_rt_dispatch_group_create
bn_rt_dispatch_group_enter
bn_rt_dispatch_group_leave
bn_rt_dispatch_group_wait
bn_rt_dispatch_mutex_close
bn_rt_dispatch_mutex_create
bn_rt_dispatch_mutex_lock
bn_rt_dispatch_mutex_unlock
bn_rt_dispatch_queue_close
bn_rt_dispatch_queue_create
bn_rt_dispatch_queue_create_auto
bn_rt_dispatch_queue_join
bn_rt_dispatch_semaphore_acquire
bn_rt_dispatch_semaphore_close
bn_rt_dispatch_semaphore_create
bn_rt_dispatch_semaphore_release
bn_rt_dispatch_submit
bn_rt_dispatch_ticket_cancel
bn_rt_dispatch_ticket_close
bn_rt_dispatch_ticket_error
bn_rt_dispatch_ticket_id
bn_rt_dispatch_ticket_is_done
bn_rt_dispatch_ticket_status
bn_rt_math_acos
bn_rt_math_asin
bn_rt_math_atan
bn_rt_math_atan2
bn_rt_math_ceil
bn_rt_math_cos
bn_rt_math_degree_to_rad
bn_rt_math_exp
bn_rt_math_fabs
bn_rt_math_floor
bn_rt_math_fma
bn_rt_math_fmax
bn_rt_math_fmin
bn_rt_math_fsign
bn_rt_math_hypot
bn_rt_math_gcd
bn_rt_math_iabs
bn_rt_math_imax
bn_rt_math_imin
bn_rt_math_isign
bn_rt_math_log
bn_rt_math_log10
bn_rt_math_log2
bn_rt_math_mean_f64
bn_rt_math_mean_i32
bn_rt_math_median_f64
bn_rt_math_median_i32
bn_rt_math_mode_f64
bn_rt_math_mode_i32
bn_rt_math_pow
bn_rt_math_quartile1_f64
bn_rt_math_quartile1_i32
bn_rt_math_quartile3_f64
bn_rt_math_quartile3_i32
bn_rt_math_rad_to_degree
bn_rt_math_range_f64
bn_rt_math_range_i32
bn_rt_math_round
bn_rt_math_sin
bn_rt_math_sqrt
bn_rt_math_student_t
bn_rt_math_student_t_pvalue
bn_rt_math_student_t_quantile
bn_rt_math_stdev_f64
bn_rt_math_stdev_i32
bn_rt_math_tan
bn_rt_math_todate
bn_rt_math_tohour
bn_rt_math_totime
bn_rt_math_totimestamp
bn_rt_math_toweekday
bn_rt_math_trunc
bn_rt_math_val
bn_rt_math_variance_f64
bn_rt_math_variance_i32
bn_rt_math_vector_max_float
bn_rt_math_vector_max_integer
bn_rt_math_vector_min_float
bn_rt_math_vector_min_integer
bn_rt_math_vector_mode
bn_rt_math_vector_statistic
bn_rt_math_vector_quantile
bn_rt_math_vector_covariance
bn_rt_math_vector_correlation
bn_rt_math_vector_dot
bn_rt_math_vector_product
bn_rt_math_vector_sum
bn_rt_math_vmax_f64
bn_rt_math_vmax_i32
bn_rt_math_vmin_f64
bn_rt_math_vmin_i32
bn_rt_dataframe_add_integer_start
bn_rt_dataframe_column_name_owned
bn_rt_dataframe_set_integer_cell
bn_rt_net_address_parse
bn_rt_net_address_is_ipv4
bn_rt_net_address_is_ipv6
bn_rt_net_address_is_loopback
bn_rt_net_address_is_private
bn_rt_net_address_is_link_local
bn_rt_net_address_is_multicast
bn_rt_net_cidr_parse
bn_rt_net_cidr_contains
bn_rt_net_addresses_count
bn_rt_net_addresses_free
bn_rt_net_addresses_get
bn_rt_net_addresses_retain
bn_rt_net_handle_close
bn_rt_net_neighbor
bn_rt_net_ping
bn_rt_net_resolve
bn_rt_net_reverse
bn_rt_net_tcp_accept
bn_rt_net_tcp_connect
bn_rt_net_tcp_listen_with_backlog
bn_rt_net_tcp_listener_local_endpoint
bn_rt_net_tcp_read
bn_rt_net_tcp_set_timeouts
bn_rt_net_tcp_shutdown_read
bn_rt_net_tcp_shutdown_write
bn_rt_net_tcp_stream_local_endpoint
bn_rt_net_tcp_stream_remote_endpoint
bn_rt_net_tcp_write
bn_rt_net_udp_bind
bn_rt_net_udp_local_endpoint
bn_rt_net_udp_packet_copy_to
bn_rt_net_udp_packet_size
bn_rt_net_udp_packet_source
bn_rt_net_udp_packet_retain
bn_rt_net_udp_packet_release
bn_rt_net_udp_packet_truncated
bn_rt_net_udp_receive_handle
bn_rt_net_udp_send_to
bn_rt_policy_check
bn_rt_policy_init
bn_rt_policy_filesystem_root
bn_rt_policy_filesystem_sandboxed
bn_rt_random_next
bn_rt_random_seed
bn_rt_str_asc
bn_rt_str_char_utf8
bn_rt_str_from_char
bn_rt_str_from_packed
bn_rt_str_index_utf8
bn_rt_str_release
bn_rt_str_retain
bn_rt_str_val
bn_rt_text_float
bn_rt_text_float32
bn_rt_text_int
bn_rt_text_uint
bn_rt_json_append_boolean
bn_rt_json_append_float
bn_rt_json_append_integer
bn_rt_json_append_json
bn_rt_json_append_null
bn_rt_json_append_string
bn_rt_json_array
bn_rt_json_clone
bn_rt_json_get_boolean
bn_rt_json_get_boolean_at
bn_rt_json_get_float
bn_rt_json_get_float_at
bn_rt_json_get_integer
bn_rt_json_get_integer_at
bn_rt_json_get_json
bn_rt_json_get_json_at
bn_rt_json_get_string
bn_rt_json_get_string_at
bn_rt_json_has
bn_rt_json_kind
bn_rt_json_length
bn_rt_json_object
bn_rt_json_parse
bn_rt_json_release
bn_rt_json_retain
bn_rt_json_set_boolean
bn_rt_json_set_boolean_at
bn_rt_json_set_float
bn_rt_json_set_float_at
bn_rt_json_set_integer
bn_rt_json_set_integer_at
bn_rt_json_set_json
bn_rt_json_set_json_at
bn_rt_json_set_null
bn_rt_json_set_null_at
bn_rt_json_set_string
bn_rt_json_set_string_at
bn_rt_json_stringify
bn_rt_crypto_adler32
bn_rt_crypto_argon2id
bn_rt_crypto_bytes_concat
bn_rt_crypto_bytes_constant_time_equals
bn_rt_crypto_bytes_from_base64
bn_rt_crypto_bytes_from_base64url
bn_rt_crypto_bytes_from_hex
bn_rt_crypto_bytes_from_text
bn_rt_crypto_bytes_length
bn_rt_crypto_bytes_release
bn_rt_crypto_bytes_retain
bn_rt_crypto_bytes_to_base64
bn_rt_crypto_bytes_to_base64url
bn_rt_crypto_bytes_to_hex
bn_rt_crypto_bytes_to_text
bn_rt_crypto_bytes_zeroize
bn_rt_crypto_crc32
bn_rt_crypto_crc32c
bn_rt_crypto_decrypt_file
bn_rt_crypto_decrypt_file_with_password
bn_rt_crypto_decrypt_status
bn_rt_crypto_decrypt_text_status
bn_rt_crypto_decrypt_with
bn_rt_crypto_derive_key
bn_rt_crypto_derive_subkey
bn_rt_crypto_dsa_keypair
bn_rt_crypto_dsa_sign
bn_rt_crypto_dsa_verify
bn_rt_crypto_encrypt_file
bn_rt_crypto_encrypt_file_with_password
bn_rt_crypto_encrypt_status
bn_rt_crypto_encrypt_text_status
bn_rt_crypto_encrypt_with
bn_rt_crypto_from_pem
bn_rt_crypto_generate_key
bn_rt_crypto_generate_nonce
bn_rt_crypto_hash_file
bn_rt_crypto_hash_handle
bn_rt_crypto_hash_password
bn_rt_crypto_hash_password_with
bn_rt_crypto_hash_text
bn_rt_crypto_hash_with
bn_rt_crypto_hasher_finish
bn_rt_crypto_hasher_new
bn_rt_crypto_hasher_new_with
bn_rt_crypto_hasher_release
bn_rt_crypto_hasher_update_handle
bn_rt_crypto_hkdf
bn_rt_crypto_hmac
bn_rt_crypto_hmac_verify
bn_rt_crypto_import_key
bn_rt_crypto_kem_decapsulate
bn_rt_crypto_kem_encapsulate
bn_rt_crypto_kem_keypair
bn_rt_crypto_key_algorithm
bn_rt_crypto_key_length
bn_rt_crypto_key_release
bn_rt_crypto_key_retain
bn_rt_crypto_key_zeroize
bn_rt_crypto_keypair_generate
bn_rt_crypto_keypair_generate_with
bn_rt_crypto_load_private_key
bn_rt_crypto_load_public_key
bn_rt_crypto_mac_stream_finish
bn_rt_crypto_mac_stream_new
bn_rt_crypto_mac_stream_new_with
bn_rt_crypto_mac_stream_release
bn_rt_crypto_mac_stream_update_handle
bn_rt_crypto_mac_stream_verify
bn_rt_crypto_mac_verify_handle
bn_rt_crypto_mac_with
bn_rt_crypto_needs_rehash
bn_rt_crypto_open
bn_rt_crypto_private_export_pem
bn_rt_crypto_private_export_pem_plain
bn_rt_crypto_private_key_algorithm
bn_rt_crypto_private_key_id
bn_rt_crypto_private_key_public_key
bn_rt_crypto_private_key_release
bn_rt_crypto_private_key_retain
bn_rt_crypto_private_key_zeroize
bn_rt_crypto_private_sign
bn_rt_crypto_public_export_pem
bn_rt_crypto_public_fingerprint
bn_rt_crypto_public_key
bn_rt_crypto_public_key_algorithm
bn_rt_crypto_public_key_id
bn_rt_crypto_public_key_release
bn_rt_crypto_public_key_retain
bn_rt_crypto_public_verify
bn_rt_crypto_random_bytes
bn_rt_crypto_random_int
bn_rt_crypto_random_password
bn_rt_crypto_random_token
bn_rt_crypto_random_uuid_v4
bn_rt_crypto_seal
bn_rt_crypto_secret_constant_time_equals
bn_rt_crypto_secret_from_text
bn_rt_crypto_secret_key_algorithm
bn_rt_crypto_secret_key_bits
bn_rt_crypto_secret_key_export
bn_rt_crypto_secret_key_from_bytes
bn_rt_crypto_secret_key_generate
bn_rt_crypto_secret_key_id
bn_rt_crypto_secret_key_length
bn_rt_crypto_secret_key_purpose
bn_rt_crypto_secret_key_release
bn_rt_crypto_secret_key_retain
bn_rt_crypto_secret_key_unwrap
bn_rt_crypto_secret_key_wrap
bn_rt_crypto_secret_key_zeroize
bn_rt_crypto_secret_length
bn_rt_crypto_secret_release
bn_rt_crypto_secret_retain
bn_rt_crypto_secret_to_bytes
bn_rt_crypto_secret_zeroize
bn_rt_crypto_sha256
bn_rt_crypto_sha512
bn_rt_crypto_sign
bn_rt_crypto_sign_file
bn_rt_crypto_slice
bn_rt_crypto_to_pem
bn_rt_crypto_uuid_v7
bn_rt_crypto_verify
bn_rt_crypto_verify_file
bn_rt_crypto_verify_file_checksum
bn_rt_crypto_verify_password
bn_rt_crypto_xxhash64
bn_rt_error_field
bn_rt_error_take
bn_rt_error_wrap
bn_rt_sqlite_begin
bn_rt_sqlite_changes
bn_rt_sqlite_close
bn_rt_sqlite_retain
bn_rt_sqlite_commit
bn_rt_sqlite_exec
bn_rt_sqlite_last_insert_rowid
bn_rt_sqlite_open
bn_rt_sqlite_open_existing
bn_rt_sqlite_open_read_only
bn_rt_sqlite_query
bn_rt_sqlite_rollback
bn_rt_callback_adopt
bn_rt_callback_copy_enter
bn_rt_callback_copy_leave
bn_rt_callback_copy_statics
bn_rt_copy_release
bn_rt_await_result_check
bn_rt_task_adopt
bn_rt_task_copy_enter
bn_rt_task_copy_leave
bn_rt_task_output_forward
bn_rt_task_share
bn_rt_task_share_drop
bn_rt_task_stopped
bn_rt_task_failed
bn_rt_run_enter
bn_rt_run_leave
bn_rt_run_ended
bn_rt_failed
bn_rt_temporal_date_parse
bn_rt_temporal_time_parse
bn_rt_temporal_timestamp_format
bn_rt_temporal_timestamp_parse
bn_rt_temporal_timezone_offset
bn_rt_temporal_timezone_is_dst
bn_rt_temporal_timestamp_at_zone
bn_rt_temporal_timestamp_from_local
bn_rt_compress_bytes_from_hex
bn_rt_compress_bytes_from_text
bn_rt_compress_bytes_length
bn_rt_compress_bytes_release
bn_rt_compress_bytes_retain
bn_rt_compress_bytes_to_hex
bn_rt_compress_bytes_to_text
bn_rt_compress_deflate
bn_rt_compress_deflate_text
bn_rt_compress_gunzip
bn_rt_compress_gunzip_text
bn_rt_compress_gzip
bn_rt_compress_gzip_text
bn_rt_compress_inflate
bn_rt_compress_inflate_text
bn_rt_zip_add_bytes
bn_rt_zip_add_file
bn_rt_zip_add_stored_bytes
bn_rt_zip_add_stored_text
bn_rt_zip_add_text
bn_rt_zip_close
bn_rt_zip_create
bn_rt_zip_entry_count
bn_rt_zip_entry_name
bn_rt_zip_extract_all
bn_rt_zip_extract_bytes
bn_rt_zip_extract_file
bn_rt_zip_extract_text
bn_rt_zip_open
bn_rt_zip_release
bn_rt_zip_retain
```

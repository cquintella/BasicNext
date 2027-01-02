/* Generated from crates/bn_abi_layout/src/lib.rs. Do not edit. */
#ifndef BN_ABI_H
#define BN_ABI_H

#include <stddef.h>
#include <stdint.h>

#define BN_HOST_ERR_NOT_FOUND (-1)
#define BN_HOST_ERR_PERMISSION_DENIED (-2)
#define BN_HOST_ERR_INVALID_INPUT (-3)
#define BN_HOST_ERR_ALREADY_EXISTS (-4)
#define BN_HOST_ERR_IS_A_DIRECTORY (-5)
#define BN_HOST_ERR_BROKEN_PIPE (-6)
#define BN_HOST_ERR_TIMED_OUT (-7)
#define BN_HOST_ERR_INTERRUPTED (-8)
#define BN_HOST_ERR_WRITE_ZERO (-9)
#define BN_HOST_ERR_OTHER (-10)
#define BN_FILE_OPEN_READ (0)
#define BN_FILE_OPEN_WRITE (1)
#define BN_FILE_OPEN_APPEND (2)
#define BN_ABI_VERSION 0u
#define BN_OK (0)
#define BN_NULL_ARGUMENT (1)
#define BN_TEXT_UNTERMINATED (2)
#define BN_PANICKED (2)
#define BN_STOP (3)
#define BN_REPORT_FALLBACK_CODE (1)
#define BN_SEEK_START (0)
#define BN_SEEK_CURRENT (1)
#define BN_SEEK_END (2)

typedef void (*BnLibraryDestructor)(void *);
typedef void (*BnCopyEndAction)(uint64_t);

typedef struct bn_report {
    int32_t code;
    char * operation;
    char * message;
    char * cause;
    char * domain;
} bn_report;

typedef struct bn_library_info {
    uint32_t abi_version;
    uint8_t interface_hash[32];
} bn_library_info;

typedef struct bn_host_v1 {
    uint32_t abi_version;
    uint32_t size;
    int32_t (*allows)(void *, const char *);
    int32_t (*console_write)(void *, const uint8_t *, int64_t);
    int32_t (*console_flush)(void *);
    int32_t (*file_write)(void *, uint64_t, const uint8_t *, int64_t);
    int32_t (*file_close)(void *, uint64_t);
    int64_t (*timestamp_ms)(void *);
    uint64_t (*arc_register)(void *, const char *, void *, BnLibraryDestructor);
    void * (*arc_resolve)(void *, uint64_t, const char *);
    int32_t (*arc_retain)(void *, uint64_t);
    int32_t (*arc_release)(void *, uint64_t);
    int32_t (*string_bytes)(void *, const char *, const uint8_t **, uint64_t *);
    int32_t (*string_new)(void *, const uint8_t *, int64_t, char **);
    int32_t (*string_release)(void *, char *);
    int32_t (*file_open)(void *, const char *, int32_t, uint64_t *);
    int32_t (*file_read)(void *, uint64_t, uint8_t *, int64_t, int64_t *);
    int32_t (*file_create_private)(void *, const char *, uint64_t *);
    int32_t (*file_discard)(void *, uint64_t);
    int32_t (*path_authorize)(void *, const char *, int32_t);
    int32_t (*file_seek)(void *, uint64_t, int64_t, int32_t, uint64_t *);
    int32_t (*dir_create_all)(void *, const char *);
    int32_t (*file_create_staged)(void *, const char *, int32_t, uint64_t *);
    int32_t (*ffi_path)(void *, uint32_t, char **);
    int32_t (*copy_at_end)(void *, BnCopyEndAction, uint64_t);
    int32_t (*program_directory)(void *, char **);
    int32_t (*socket_reserve)(void *);
    int32_t (*socket_release)(void *);
    uint64_t (*borrowed_region_id)(void *, uint32_t);
} bn_host_v1;

typedef struct bn_ctx {
    uint32_t abi_version;
    uint32_t size;
    const bn_host_v1 * host;
    void * host_context;
    void * copy;
    bn_report * report;
} bn_ctx;

/* Whether a host of ABI version `host` serves a library built for `library`. */
#define BN_ABI_SERVED_BY(host, library) \
    ((library) == (host) || ((library) >= 1u && (library) <= (host)))
#define BN_HOST_SLOT_END(field) \
    ((uint32_t)(offsetof(bn_host_v1, field) + sizeof(((const bn_host_v1 *)0)->field)))
#define BN_HOST_HAS_SLOT(ctx, field) \
    ((ctx) != NULL && BN_ABI_SERVED_BY((ctx)->abi_version, BN_ABI_VERSION) && \
     (ctx)->size >= (uint32_t)sizeof(bn_ctx) && (ctx)->host != NULL && \
     BN_ABI_SERVED_BY((ctx)->host->abi_version, BN_ABI_VERSION) && \
     (ctx)->host->size >= BN_HOST_SLOT_END(field) && (ctx)->host->field != NULL)

int32_t bn_report_set(const bn_ctx *ctx, int32_t code, const char *operation, const char *message, const char *cause);
int32_t bn_abi_verify_layout(const bn_ctx *ctx, const uint32_t *c_values, uint32_t count);

struct bn_align_bn_report { char byte; bn_report value; };
struct bn_align_bn_library_info { char byte; bn_library_info value; };
struct bn_align_bn_host_v1 { char byte; bn_host_v1 value; };
struct bn_align_bn_ctx { char byte; bn_ctx value; };

#define BN_ABI_LAYOUT_COUNT 50u
#define BN_ABI_C_LAYOUT_VALUES \
    (uint32_t)sizeof(bn_report), \
    (uint32_t)offsetof(struct bn_align_bn_report, value), \
    (uint32_t)offsetof(bn_report, code), \
    (uint32_t)offsetof(bn_report, operation), \
    (uint32_t)offsetof(bn_report, message), \
    (uint32_t)offsetof(bn_report, cause), \
    (uint32_t)offsetof(bn_report, domain), \
    (uint32_t)sizeof(bn_library_info), \
    (uint32_t)offsetof(struct bn_align_bn_library_info, value), \
    (uint32_t)offsetof(bn_library_info, abi_version), \
    (uint32_t)offsetof(bn_library_info, interface_hash), \
    (uint32_t)sizeof(bn_host_v1), \
    (uint32_t)offsetof(struct bn_align_bn_host_v1, value), \
    (uint32_t)offsetof(bn_host_v1, abi_version), \
    (uint32_t)offsetof(bn_host_v1, size), \
    (uint32_t)offsetof(bn_host_v1, allows), \
    (uint32_t)offsetof(bn_host_v1, console_write), \
    (uint32_t)offsetof(bn_host_v1, console_flush), \
    (uint32_t)offsetof(bn_host_v1, file_write), \
    (uint32_t)offsetof(bn_host_v1, file_close), \
    (uint32_t)offsetof(bn_host_v1, timestamp_ms), \
    (uint32_t)offsetof(bn_host_v1, arc_register), \
    (uint32_t)offsetof(bn_host_v1, arc_resolve), \
    (uint32_t)offsetof(bn_host_v1, arc_retain), \
    (uint32_t)offsetof(bn_host_v1, arc_release), \
    (uint32_t)offsetof(bn_host_v1, string_bytes), \
    (uint32_t)offsetof(bn_host_v1, string_new), \
    (uint32_t)offsetof(bn_host_v1, string_release), \
    (uint32_t)offsetof(bn_host_v1, file_open), \
    (uint32_t)offsetof(bn_host_v1, file_read), \
    (uint32_t)offsetof(bn_host_v1, file_create_private), \
    (uint32_t)offsetof(bn_host_v1, file_discard), \
    (uint32_t)offsetof(bn_host_v1, path_authorize), \
    (uint32_t)offsetof(bn_host_v1, file_seek), \
    (uint32_t)offsetof(bn_host_v1, dir_create_all), \
    (uint32_t)offsetof(bn_host_v1, file_create_staged), \
    (uint32_t)offsetof(bn_host_v1, ffi_path), \
    (uint32_t)offsetof(bn_host_v1, copy_at_end), \
    (uint32_t)offsetof(bn_host_v1, program_directory), \
    (uint32_t)offsetof(bn_host_v1, socket_reserve), \
    (uint32_t)offsetof(bn_host_v1, socket_release), \
    (uint32_t)offsetof(bn_host_v1, borrowed_region_id), \
    (uint32_t)sizeof(bn_ctx), \
    (uint32_t)offsetof(struct bn_align_bn_ctx, value), \
    (uint32_t)offsetof(bn_ctx, abi_version), \
    (uint32_t)offsetof(bn_ctx, size), \
    (uint32_t)offsetof(bn_ctx, host), \
    (uint32_t)offsetof(bn_ctx, host_context), \
    (uint32_t)offsetof(bn_ctx, copy), \
    (uint32_t)offsetof(bn_ctx, report)

#endif

/* A C library on the version-0 ABI with one export per thunk shape
 * (fixtures/abi_shapes.binding). Not a standard library: the core tests use
 * it to check that bni and bnc pass and return every shape alike. */
#include <stddef.h>
#include <stdlib.h>
#include <string.h>

#include "bn_abi.h"

/* Exported by the core (bn_rt); every bni and every compiled program links them. */
char *bn_rt_cstr_copy(const char *text);
uint32_t bn_rt_file_read_all(uint64_t handle, char **out);
int32_t bn_rt_str_len(const char *text);
uint64_t bn_rt_str_live_count(void);
int32_t bn_rt_str_release(const char *text);

/* Element codes of a numeric vector (bn_types::numeric_abi). */
#define ELEMENT_INT32 3
#define ELEMENT_FLOAT64 9

#define SHAPES_ERROR 7
#define PICK_VALUE 0
#define PICK_NA 1
#define COUNTERS 8

static int64_t touches = 0;

typedef struct counter {
    int64_t value;
    int64_t count;
} counter;

static counter counters[COUNTERS];

static int32_t fail(const bn_ctx *ctx, const char *operation) {
    (void)bn_report_set(ctx, SHAPES_ERROR, operation, "shapes probe failure", "");
    return SHAPES_ERROR;
}

int32_t bn_abi_shapes_add_int32(const bn_ctx *ctx, int32_t a, int32_t b) {
    (void)ctx;
    return a + b;
}

int64_t bn_abi_shapes_add_int64(const bn_ctx *ctx, int64_t a, int64_t b) {
    (void)ctx;
    return a + b;
}

double bn_abi_shapes_half(const bn_ctx *ctx, double x) {
    (void)ctx;
    return x / 2.0;
}

int32_t bn_abi_shapes_negate(const bn_ctx *ctx, int32_t flag) {
    (void)ctx;
    return flag == 0 ? 1 : 0;
}

/* ASCII uppercase of a fresh runtime copy (the copy stops at the first NUL):
 * the copy is owned by this call until it is returned, so its bytes may
 * change in place. */
char *bn_abi_shapes_shout(const bn_ctx *ctx, const char *text) {
    (void)ctx;
    char *copy = bn_rt_cstr_copy(text);
    if (copy == NULL) {
        return NULL;
    }
    for (char *cursor = copy; *cursor != '\0'; ++cursor) {
        if (*cursor >= 'a' && *cursor <= 'z') {
            *cursor = (char)(*cursor - ('a' - 'A'));
        }
    }
    return copy;
}

void bn_abi_shapes_touch(const bn_ctx *ctx) {
    (void)ctx;
    touches += 1;
}

int64_t bn_abi_shapes_touches(const bn_ctx *ctx) {
    (void)ctx;
    return touches;
}

int64_t bn_abi_shapes_sum_int32(const bn_ctx *ctx, const void *values, int32_t length,
                                int32_t element) {
    (void)ctx;
    if (element != ELEMENT_INT32 || length < 0 || (length > 0 && values == NULL)) {
        return -1;
    }
    const int32_t *items = (const int32_t *)values;
    int64_t sum = 0;
    for (int32_t i = 0; i < length; i++) {
        sum += items[i];
    }
    return sum;
}

double bn_abi_shapes_sum_float(const bn_ctx *ctx, const void *values, int32_t length,
                               int32_t element) {
    (void)ctx;
    if (element != ELEMENT_FLOAT64 || length < 0 || (length > 0 && values == NULL)) {
        return -1.0;
    }
    const double *items = (const double *)values;
    double sum = 0.0;
    for (int32_t i = 0; i < length; i++) {
        sum += items[i];
    }
    return sum;
}

int64_t bn_abi_shapes_count_true(const bn_ctx *ctx, const void *values, int32_t length,
                                 int32_t element) {
    (void)ctx;
    (void)element;
    if (length < 0 || (length > 0 && values == NULL)) {
        return -1;
    }
    const uint8_t *items = (const uint8_t *)values;
    int64_t count = 0;
    for (int32_t i = 0; i < length; i++) {
        count += items[i] != 0 ? 1 : 0;
    }
    return count;
}

int64_t bn_abi_shapes_total_length(const bn_ctx *ctx, const void *values, int32_t length,
                                   int32_t element) {
    (void)ctx;
    (void)element;
    if (length < 0 || (length > 0 && values == NULL)) {
        return -1;
    }
    const char *const *items = (const char *const *)values;
    int64_t total = 0;
    for (int32_t i = 0; i < length; i++) {
        if (items[i] == NULL) {
            return -1;
        }
        total += (int64_t)strlen(items[i]);
    }
    return total;
}

int32_t bn_abi_shapes_ratio(const bn_ctx *ctx, double a, double b, double *out) {
    if (out == NULL || b == 0.0) {
        return fail(ctx, "BNAbiShapes.Shapes.Ratio");
    }
    *out = a / b;
    return 0;
}

int32_t bn_abi_shapes_parse(const bn_ctx *ctx, const char *text, int64_t *out) {
    if (out == NULL || text == NULL || *text == '\0') {
        return fail(ctx, "BNAbiShapes.Shapes.Parse");
    }
    int64_t value = 0;
    for (const char *c = text; *c != '\0'; c++) {
        if (*c < '0' || *c > '9') {
            return fail(ctx, "BNAbiShapes.Shapes.Parse");
        }
        value = value * 10 + (*c - '0');
    }
    *out = value;
    return 0;
}

int32_t bn_abi_shapes_is_even(const bn_ctx *ctx, int64_t n, int32_t *out) {
    if (out == NULL || n < 0) {
        return fail(ctx, "BNAbiShapes.Shapes.IsEven");
    }
    *out = n % 2 == 0 ? 1 : 0;
    return 0;
}

/* The status a member whose failures stop returns to stop the program
 * (bn_abi::BN_STOP); the report's message names the run-time diagnostic. */
#define SHAPES_STOP 3

/* Inputs of PositiveHalf that exercise its failures (`FLOAT OR NA`). */
#define HALF_DECLARED_STOP (-1000.0)
#define HALF_BROKEN_STATUS (-2000.0)

/* `FLOAT OR NA`: NA through the flag for a negative x, a declared stop for
 * HALF_DECLARED_STOP, and for HALF_BROKEN_STATUS a status that is neither 0
 * nor a stop, which the host reads as a broken contract. */
int32_t bn_abi_shapes_positive_half(const bn_ctx *ctx, double x, double *out, uint8_t *na) {
    if (out == NULL || na == NULL) {
        return 1;
    }
    if (x == HALF_DECLARED_STOP) {
        (void)bn_report_set(ctx, SHAPES_STOP, "", "NUMERIC_OVERFLOW", "");
        return SHAPES_STOP;
    }
    if (x == HALF_BROKEN_STATUS) {
        return 1;
    }
    if (x < 0.0) {
        *na = 1;
        return 0;
    }
    *out = x / 2.0;
    return 0;
}

/* `VOID` whose failures stop, with no declared diagnostic: a negative x is a
 * non-zero status the host reads as a broken contract. */
int32_t bn_abi_shapes_guarded_check(const bn_ctx *ctx, double x) {
    (void)ctx;
    return x < 0.0 ? 1 : 0;
}

/* `FLOAT` whose failures stop, with no declared diagnostic: a negative x is
 * a status that is neither 0 nor a stop, HALF_DECLARED_STOP a stop naming an
 * id the record does not declare; the host reads both as a broken contract. */
int32_t bn_abi_shapes_guarded_half(const bn_ctx *ctx, double x, double *out) {
    if (out == NULL) {
        return 1;
    }
    if (x == HALF_DECLARED_STOP) {
        (void)bn_report_set(ctx, SHAPES_STOP, "", "NUMERIC_OVERFLOW", "");
        return SHAPES_STOP;
    }
    if (x < 0.0) {
        return 1;
    }
    *out = x / 2.0;
    return 0;
}

/* `T OR NA OR Error`: mode 0 is a value, 1 is NA, anything else an error. */
static int32_t pick(const bn_ctx *ctx, int64_t mode, uint8_t *na, const char *operation) {
    if (na == NULL || (mode != PICK_VALUE && mode != PICK_NA)) {
        return fail(ctx, operation);
    }
    *na = mode == PICK_NA ? 1 : 0;
    return 0;
}

int32_t bn_abi_shapes_pick_int(const bn_ctx *ctx, int64_t mode, int64_t *out, uint8_t *na) {
    int32_t status = pick(ctx, mode, na, "BNAbiShapes.Shapes.PickInt");
    if (status == 0 && mode == PICK_VALUE && out != NULL) {
        *out = 42;
    }
    return status;
}

int32_t bn_abi_shapes_pick_float(const bn_ctx *ctx, int64_t mode, double *out, uint8_t *na) {
    int32_t status = pick(ctx, mode, na, "BNAbiShapes.Shapes.PickFloat");
    if (status == 0 && mode == PICK_VALUE && out != NULL) {
        *out = 0.25;
    }
    return status;
}

int32_t bn_abi_shapes_pick_text(const bn_ctx *ctx, int64_t mode, char **out, uint8_t *na) {
    int32_t status = pick(ctx, mode, na, "BNAbiShapes.Shapes.PickText");
    if (status == 0 && mode == PICK_VALUE && out != NULL) {
        *out = bn_rt_cstr_copy("picked");
    }
    return status;
}

int32_t bn_abi_shapes_pick_flag(const bn_ctx *ctx, int64_t mode, int32_t *out, uint8_t *na) {
    int32_t status = pick(ctx, mode, na, "BNAbiShapes.Shapes.PickFlag");
    if (status == 0 && mode == PICK_VALUE && out != NULL) {
        *out = 1;
    }
    return status;
}

void bn_abi_shapes_counter_destroy(void *payload) {
    if (payload == NULL) {
        return;
    }
    ((counter *)payload)->count = 0;
}

uint64_t bn_abi_shapes_counter_new(const bn_ctx *ctx, int64_t start) {
    if (ctx == NULL || ctx->host == NULL || ctx->host->arc_register == NULL) {
        return 0;
    }
    for (uint64_t slot = 0; slot < COUNTERS; slot++) {
        if (counters[slot].count == 0) {
            counters[slot].value = start;
            counters[slot].count = 1;
            return ctx->host->arc_register(
                ctx->host_context,
                "BNAbiShapes.Counter",
                &counters[slot],
                bn_abi_shapes_counter_destroy);
        }
    }
    return 0;
}

int64_t bn_abi_shapes_counter_value(const bn_ctx *ctx, uint64_t handle) {
    if (ctx == NULL || ctx->host == NULL || ctx->host->arc_resolve == NULL || handle == 0) {
        return -1;
    }
    counter *found = (counter *)ctx->host->arc_resolve(
        ctx->host_context, handle, "BNAbiShapes.Counter");
    return found == NULL ? -1 : found->value;
}

int64_t bn_abi_shapes_live_counters(const bn_ctx *ctx) {
    (void)ctx;
    int64_t live = 0;
    for (int slot = 0; slot < COUNTERS; slot++) {
        live += counters[slot].count > 0 ? 1 : 0;
    }
    return live;
}

/* A program's FS.File crosses as a handle of the runtime's file table: the
 * library reads it as a compiled program would, under the program's policy. */
int32_t bn_abi_shapes_file_length(const bn_ctx *ctx, uint64_t file, int64_t *out) {
    char *text = NULL;
    if (out == NULL || bn_rt_file_read_all(file, &text) != 0 || text == NULL) {
        return fail(ctx, "BNAbiShapes.Shapes.FileLength");
    }
    *out = bn_rt_str_len(text);
    (void)bn_rt_str_release(text);
    return 0;
}

/* A writable region: the library writes into the program's elements. */
int32_t bn_abi_shapes_fill_squares(const bn_ctx *ctx, uint8_t *values, int32_t length,
                                   int32_t element) {
    if (element != ELEMENT_INT32 || length < 0 || (length > 0 && values == NULL)) {
        return fail(ctx, "BNAbiShapes.Shapes.FillSquares");
    }
    int32_t *items = (int32_t *)values;
    for (int32_t i = 0; i < length; i++) {
        items[i] = i * i;
    }
    return 0;
}

int32_t bn_abi_shapes_fill_halves(const bn_ctx *ctx, uint8_t *values, int32_t length,
                                  int32_t element) {
    if (element != ELEMENT_FLOAT64 || length < 0 || (length > 0 && values == NULL)) {
        return fail(ctx, "BNAbiShapes.Shapes.FillHalves");
    }
    double *items = (double *)values;
    for (int32_t i = 0; i < length; i++) {
        items[i] = (double)i / 2.0;
    }
    return 0;
}

/* DATE and TIME cross as int32_t: the library sees the same number the
 * program's value holds on both backends. */
static int32_t identity(const bn_ctx *ctx, int32_t value) {
    (void)ctx;
    return value;
}

int32_t bn_abi_shapes_make_date(const bn_ctx *ctx, int32_t days) { return identity(ctx, days); }

int32_t bn_abi_shapes_date_days(const bn_ctx *ctx, int32_t date) { return identity(ctx, date); }

int32_t bn_abi_shapes_make_time(const bn_ctx *ctx, int32_t seconds) { return identity(ctx, seconds); }

int32_t bn_abi_shapes_time_seconds(const bn_ctx *ctx, int32_t time) { return identity(ctx, time); }

/* A vector arrives with its own element code, the argument's element type,
 * whatever the parameter declares (BNMath reads INTEGER[] for FLOAT[]). */
double bn_abi_shapes_sum_any(const bn_ctx *ctx, const void *values, int32_t length,
                             int32_t element) {
    (void)ctx;
    if (length < 0 || (length > 0 && values == NULL)) {
        return -1.0;
    }
    double sum = 0.0;
    for (int32_t i = 0; i < length; i++) {
        if (element == ELEMENT_INT32) {
            sum += (double)((const int32_t *)values)[i];
        } else if (element == ELEMENT_FLOAT64) {
            sum += ((const double *)values)[i];
        } else {
            return -1.0;
        }
    }
    return sum;
}

/* Returns its argument: the module declares a narrower integer result
 * (INT8, INTEGER), so the host checks that the value fits. */
int64_t bn_abi_shapes_narrow8(const bn_ctx *ctx, int64_t value) {
    (void)ctx;
    return value;
}

int64_t bn_abi_shapes_narrow32(const bn_ctx *ctx, int64_t value) {
    (void)ctx;
    return value;
}

/* Stops with NUMERIC_OVERFLOW for -1 and VECTOR_LENGTH_MISMATCH for -2, the
 * two ids its record declares; any other value comes back unchanged. */
int32_t bn_abi_shapes_stop_declared(const bn_ctx *ctx, int64_t value, int64_t *out) {
    if (value == -1) {
        (void)bn_report_set(ctx, SHAPES_STOP, "", "NUMERIC_OVERFLOW", "");
        return SHAPES_STOP;
    }
    if (value == -2) {
        (void)bn_report_set(ctx, SHAPES_STOP, "", "VECTOR_LENGTH_MISMATCH", "");
        return SHAPES_STOP;
    }
    *out = value;
    return 0;
}

/* Breaks its contract: stops with an id its record does not declare. */
int32_t bn_abi_shapes_stop_undeclared(const bn_ctx *ctx, int64_t value, int64_t *out) {
    (void)value;
    (void)out;
    (void)bn_report_set(ctx, SHAPES_STOP, "", "INDEX_OUT_OF_BOUNDS", "");
    return SHAPES_STOP;
}

/* Breaks its contract: returns the stop status without naming a diagnostic. */
int32_t bn_abi_shapes_stop_silent(const bn_ctx *ctx, int64_t value, int64_t *out) {
    (void)ctx;
    (void)value;
    (void)out;
    return SHAPES_STOP;
}

/* Synthetic library objects registered in the core ARC via bn_host_v1. */
typedef struct {
    int64_t value;
} ArcBoxPayload;

static int64_t arc_box_destructions = 0;

static void arc_box_destroy(void *payload) {
    arc_box_destructions += 1;
    free(payload);
}

static void arc_other_destroy(void *payload) {
    free(payload);
}

int64_t bn_abi_shapes_arc_box_new(const bn_ctx *ctx, int64_t value) {
    ArcBoxPayload *box = (ArcBoxPayload *)malloc(sizeof(ArcBoxPayload));
    if (box == NULL) {
        return 0;
    }
    box->value = value;
    uint64_t id = ctx->host->arc_register(ctx->host_context, "BNAbiShapes.ArcBox", box,
                                          arc_box_destroy);
    return (int64_t)id;
}

int64_t bn_abi_shapes_arc_box_read(const bn_ctx *ctx, int64_t handle) {
    ArcBoxPayload *box = (ArcBoxPayload *)ctx->host->arc_resolve(
        ctx->host_context, (uint64_t)handle, "BNAbiShapes.ArcBox");
    if (box == NULL) {
        return -1;
    }
    return box->value;
}

int64_t bn_abi_shapes_arc_box_retain(const bn_ctx *ctx, int64_t handle) {
    return (int64_t)ctx->host->arc_retain(ctx->host_context, (uint64_t)handle);
}

int64_t bn_abi_shapes_arc_box_release(const bn_ctx *ctx, int64_t handle) {
    return (int64_t)ctx->host->arc_release(ctx->host_context, (uint64_t)handle);
}

int64_t bn_abi_shapes_arc_box_destructions(const bn_ctx *ctx) {
    (void)ctx;
    return arc_box_destructions;
}

int64_t bn_abi_shapes_arc_other_new(const bn_ctx *ctx, int64_t value) {
    ArcBoxPayload *other = (ArcBoxPayload *)malloc(sizeof(ArcBoxPayload));
    if (other == NULL) {
        return 0;
    }
    other->value = value;
    uint64_t id = ctx->host->arc_register(ctx->host_context, "BNAbiShapes.ArcOther", other,
                                          arc_other_destroy);
    return (int64_t)id;
}

/* Descriptor `handle ArcHandleBox bn_abi_shapes_arc_handle_destroy`. */
static int64_t arc_handle_live = 0;
static int64_t arc_handle_destructions = 0;

void bn_abi_shapes_arc_handle_destroy(void *payload) {
    if (payload == NULL) {
        return;
    }
    arc_handle_live -= 1;
    arc_handle_destructions += 1;
    free(payload);
}

uint64_t bn_abi_shapes_arc_handle_new(const bn_ctx *ctx, int64_t value) {
    if (!BN_HOST_HAS_SLOT(ctx, arc_register)) {
        return 0;
    }
    ArcBoxPayload *box = (ArcBoxPayload *)malloc(sizeof(ArcBoxPayload));
    if (box == NULL) {
        return 0;
    }
    box->value = value;
    uint64_t id = ctx->host->arc_register(ctx->host_context, "BNAbiShapes.ArcHandleBox", box,
                                          bn_abi_shapes_arc_handle_destroy);
    if (id == 0) {
        free(box);
        return 0;
    }
    arc_handle_live += 1;
    return id;
}

int64_t bn_abi_shapes_arc_handle_value(const bn_ctx *ctx, uint64_t handle) {
    if (!BN_HOST_HAS_SLOT(ctx, arc_resolve)) {
        return -1;
    }
    ArcBoxPayload *box = (ArcBoxPayload *)ctx->host->arc_resolve(
        ctx->host_context, handle, "BNAbiShapes.ArcHandleBox");
    if (box == NULL) {
        return -1;
    }
    return box->value;
}

int64_t bn_abi_shapes_arc_handle_live(const bn_ctx *ctx) {
    (void)ctx;
    return arc_handle_live;
}

int64_t bn_abi_shapes_arc_handle_destructions(const bn_ctx *ctx) {
    (void)ctx;
    return arc_handle_destructions;
}

int64_t bn_abi_shapes_arc_handle_combine(const bn_ctx *ctx, uint64_t handle, int64_t delta) {
    int64_t value = bn_abi_shapes_arc_handle_value(ctx, handle);
    if (value < 0) {
        return -1;
    }
    return value + delta;
}

/* Host-table STRING services: length-delimited view, host-owned allocation,
 * and error-path release without mutating STRING headers directly. */
static int32_t check_invalid_string_new(const bn_ctx *ctx) {
    const uint8_t bad_utf8[2] = {0xFFu, 0xFEu};
    char *probe = NULL;
    if (ctx->host->string_new(ctx->host_context, bad_utf8, 2, &probe) == 0 || probe != NULL) {
        return 0;
    }
    if (ctx->host->string_new(ctx->host_context, bad_utf8, -1, &probe) == 0 || probe != NULL) {
        return 0;
    }
    if (ctx->host->string_new(ctx->host_context, NULL, 1, &probe) == 0 || probe != NULL) {
        return 0;
    }
    if (ctx->host->string_new(ctx->host_context, (const uint8_t *)"ok", 2, NULL) == 0) {
        return 0;
    }
    return 1;
}

int64_t bn_abi_shapes_live_strings(const bn_ctx *ctx) {
    (void)ctx;
    return (int64_t)bn_rt_str_live_count();
}

int64_t bn_abi_shapes_string_byte_at(const bn_ctx *ctx, const char *text, int64_t index) {
    const uint8_t *bytes = NULL;
    uint64_t len = 0;
    if (!BN_HOST_HAS_SLOT(ctx, string_bytes) || index < 0) {
        return -1;
    }
    if (ctx->host->string_bytes(ctx->host_context, text, &bytes, &len) != 0) {
        return -1;
    }
    if ((uint64_t)index >= len || bytes == NULL) {
        return -1;
    }
    return (int64_t)bytes[index];
}

char *bn_abi_shapes_string_round_trip(const bn_ctx *ctx, const char *text) {
    static uint8_t scratch[256];
    const uint8_t *bytes = NULL;
    uint64_t len = 0;
    char *out = NULL;
    if (!BN_HOST_HAS_SLOT(ctx, string_bytes) || !BN_HOST_HAS_SLOT(ctx, string_new)) {
        return NULL;
    }
    if (ctx->host->string_bytes(ctx->host_context, text, &bytes, &len) != 0) {
        return NULL;
    }
    uint8_t *copy_buf = scratch;
    uint8_t *heap_buf = NULL;
    if (len > sizeof(scratch)) {
        heap_buf = (uint8_t *)malloc((size_t)len);
        if (heap_buf == NULL) {
            return NULL;
        }
        copy_buf = heap_buf;
    }
    if (len > 0 && bytes != NULL) {
        memcpy(copy_buf, bytes, (size_t)len);
    }
    int32_t status = ctx->host->string_new(
        ctx->host_context, len > 0 ? copy_buf : NULL, (int64_t)len, &out);
    if (len > 0) {
        memset(copy_buf, 'X', (size_t)len);
    }
    free(heap_buf);
    return status == 0 ? out : NULL;
}

int32_t bn_abi_shapes_string_round_trip_or_error(const bn_ctx *ctx, const char *text,
                                                 int32_t fail_flag, char **out) {
    const uint8_t *bytes = NULL;
    uint64_t len = 0;
    char *candidate = NULL;
    if (out != NULL) {
        *out = NULL;
    }
    if (out == NULL || !BN_HOST_HAS_SLOT(ctx, string_bytes) || !BN_HOST_HAS_SLOT(ctx, string_new) ||
        !BN_HOST_HAS_SLOT(ctx, string_release)) {
        return fail(ctx, "BNAbiShapes.Shapes.StringRoundTripOrError");
    }
    if (ctx->host->string_bytes(ctx->host_context, text, &bytes, &len) != 0) {
        return fail(ctx, "BNAbiShapes.Shapes.StringRoundTripOrError");
    }
    uint64_t live_before = bn_rt_str_live_count();
    if (ctx->host->string_new(ctx->host_context, len > 0 ? bytes : NULL, (int64_t)len,
                              &candidate) != 0 ||
        candidate == NULL) {
        return fail(ctx, "BNAbiShapes.Shapes.StringRoundTripOrError");
    }
    if (fail_flag != 0) {
        int32_t invalid_ok = check_invalid_string_new(ctx);
        (void)ctx->host->string_release(ctx->host_context, candidate);
        if (!invalid_ok || bn_rt_str_live_count() != live_before) {
            (void)bn_report_set(ctx, 9, "BNAbiShapes.Shapes.StringRoundTripOrError",
                                "live string count mismatch on failure", "");
            return 9;
        }
        (void)bn_report_set(ctx, SHAPES_ERROR, "BNAbiShapes.Shapes.StringRoundTripOrError",
                            "string round trip failed", "");
        return SHAPES_ERROR;
    }
    *out = candidate;
    return 0;
}

int32_t bn_abi_shapes_string_round_trip_or_na_or_error(const bn_ctx *ctx, const char *text,
                                                       int64_t mode, char **out, uint8_t *na) {
    const uint8_t *bytes = NULL;
    uint64_t len = 0;
    char *candidate = NULL;
    if (out != NULL) {
        *out = NULL;
    }
    if (na != NULL) {
        *na = 0;
    }
    if (out == NULL || na == NULL || !BN_HOST_HAS_SLOT(ctx, string_bytes) ||
        !BN_HOST_HAS_SLOT(ctx, string_new) || !BN_HOST_HAS_SLOT(ctx, string_release)) {
        return fail(ctx, "BNAbiShapes.Shapes.StringRoundTripOrNaOrError");
    }
    if (ctx->host->string_bytes(ctx->host_context, text, &bytes, &len) != 0) {
        return fail(ctx, "BNAbiShapes.Shapes.StringRoundTripOrNaOrError");
    }
    uint64_t live_before = bn_rt_str_live_count();
    if (ctx->host->string_new(ctx->host_context, len > 0 ? bytes : NULL, (int64_t)len,
                              &candidate) != 0 ||
        candidate == NULL) {
        return fail(ctx, "BNAbiShapes.Shapes.StringRoundTripOrNaOrError");
    }
    if (mode == PICK_VALUE) {
        *out = candidate;
        *na = 0;
        return 0;
    }
    int32_t invalid_ok = check_invalid_string_new(ctx);
    (void)ctx->host->string_release(ctx->host_context, candidate);
    if (!invalid_ok || bn_rt_str_live_count() != live_before) {
        (void)bn_report_set(ctx, 9, "BNAbiShapes.Shapes.StringRoundTripOrNaOrError",
                            "live string count mismatch on failure", "");
        return 9;
    }
    if (mode == PICK_NA) {
        *na = 1;
        return 0;
    }
    return fail(ctx, "BNAbiShapes.Shapes.StringRoundTripOrNaOrError");
}

/* Host-table policy-governed file operations. */
#define HOST_FS_DENIED_CODE 13
#define HOST_FS_CLOSED_CODE 32
#define HOST_FS_HANDLE_LEAK_CODE 99

static int32_t report_host_fs_error(const bn_ctx *ctx, const char *operation, int32_t status,
                                    uint64_t handle) {
    if (handle != 0) {
        (void)bn_report_set(ctx, HOST_FS_HANDLE_LEAK_CODE, operation,
                            "host left non-zero handle on refusal", "");
        return HOST_FS_HANDLE_LEAK_CODE;
    }
    if (ctx->host->file_close(ctx->host_context, 0) == 0) {
        (void)bn_report_set(ctx, HOST_FS_HANDLE_LEAK_CODE, operation,
                            "zero handle unexpectedly closed", "");
        return HOST_FS_HANDLE_LEAK_CODE;
    }
    if (status == BN_HOST_ERR_PERMISSION_DENIED) {
        (void)bn_report_set(ctx, HOST_FS_DENIED_CODE, operation, "permission denied", "");
        return HOST_FS_DENIED_CODE;
    }
    if (status == BN_HOST_ERR_NOT_FOUND) {
        (void)bn_report_set(ctx, 2, operation, "not found", "");
        return 2;
    }
    return fail(ctx, operation);
}

static int32_t copy_bn_path(const bn_ctx *ctx, const char *text, char *buf, size_t cap) {
    const uint8_t *bytes = NULL;
    uint64_t len = 0;
    if (!BN_HOST_HAS_SLOT(ctx, string_bytes)) {
        return 0;
    }
    if (ctx->host->string_bytes(ctx->host_context, text, &bytes, &len) != 0) {
        return 0;
    }
    if (len == 0 || len >= cap || bytes == NULL) {
        return 0;
    }
    for (uint64_t i = 0; i < len; i++) {
        if (bytes[i] == 0) {
            return 0;
        }
    }
    memcpy(buf, bytes, (size_t)len);
    buf[len] = '\0';
    return 1;
}

int32_t bn_abi_shapes_host_file_read(const bn_ctx *ctx, const char *path_str, char **out) {
    char path_buf[1024];
    uint8_t content[4096];
    if (out != NULL) {
        *out = NULL;
    }
    if (out == NULL || !BN_HOST_HAS_SLOT(ctx, file_open) || !BN_HOST_HAS_SLOT(ctx, file_read) ||
        !BN_HOST_HAS_SLOT(ctx, file_close) || !BN_HOST_HAS_SLOT(ctx, string_new)) {
        return fail(ctx, "BNAbiShapes.Shapes.HostFileRead");
    }
    if (!copy_bn_path(ctx, path_str, path_buf, sizeof(path_buf))) {
        return fail(ctx, "BNAbiShapes.Shapes.HostFileRead");
    }
    uint64_t handle = 777;
    int32_t status = ctx->host->file_open(ctx->host_context, path_buf, BN_FILE_OPEN_READ, &handle);
    if (status != 0) {
        return report_host_fs_error(ctx, "BNAbiShapes.Shapes.HostFileRead", status, handle);
    }
    size_t total = 0;
    for (;;) {
        int64_t read_now = 0;
        size_t avail = sizeof(content) - total;
        if (avail == 0) {
            (void)ctx->host->file_close(ctx->host_context, handle);
            return fail(ctx, "BNAbiShapes.Shapes.HostFileRead");
        }
        int32_t rstatus = ctx->host->file_read(ctx->host_context, handle, content + total,
                                               (int64_t)avail, &read_now);
        if (rstatus != 0) {
            (void)ctx->host->file_close(ctx->host_context, handle);
            return report_host_fs_error(ctx, "BNAbiShapes.Shapes.HostFileRead", rstatus, 0);
        }
        if (read_now <= 0) {
            break;
        }
        total += (size_t)read_now;
    }
    (void)ctx->host->file_close(ctx->host_context, handle);
    char *result = NULL;
    if (ctx->host->string_new(ctx->host_context, total > 0 ? content : NULL, (int64_t)total,
                              &result) != 0 ||
        result == NULL) {
        return fail(ctx, "BNAbiShapes.Shapes.HostFileRead");
    }
    *out = result;
    return 0;
}

static int32_t host_file_write_with_mode(const bn_ctx *ctx, const char *path_str,
                                         const char *text_str, int32_t mode,
                                         const char *operation) {
    char path_buf[1024];
    const uint8_t *bytes = NULL;
    uint64_t len = 0;
    if (!BN_HOST_HAS_SLOT(ctx, file_open) || !BN_HOST_HAS_SLOT(ctx, file_write) ||
        !BN_HOST_HAS_SLOT(ctx, file_close) || !BN_HOST_HAS_SLOT(ctx, string_bytes)) {
        return fail(ctx, operation);
    }
    if (!copy_bn_path(ctx, path_str, path_buf, sizeof(path_buf))) {
        return fail(ctx, operation);
    }
    if (ctx->host->string_bytes(ctx->host_context, text_str, &bytes, &len) != 0) {
        return fail(ctx, operation);
    }
    uint64_t handle = 777;
    int32_t status = ctx->host->file_open(ctx->host_context, path_buf, mode, &handle);
    if (status != 0) {
        return report_host_fs_error(ctx, operation, status, handle);
    }
    int32_t wstatus =
        ctx->host->file_write(ctx->host_context, handle, len > 0 ? bytes : NULL, (int64_t)len);
    (void)ctx->host->file_close(ctx->host_context, handle);
    if (wstatus != 0) {
        return report_host_fs_error(ctx, operation, wstatus, 0);
    }
    return 0;
}

int32_t bn_abi_shapes_host_file_write(const bn_ctx *ctx, const char *path_str,
                                      const char *text_str) {
    return host_file_write_with_mode(ctx, path_str, text_str, BN_FILE_OPEN_WRITE,
                                     "BNAbiShapes.Shapes.HostFileWrite");
}

int32_t bn_abi_shapes_host_file_append(const bn_ctx *ctx, const char *path_str,
                                       const char *text_str) {
    return host_file_write_with_mode(ctx, path_str, text_str, BN_FILE_OPEN_APPEND,
                                     "BNAbiShapes.Shapes.HostFileAppend");
}

/* A host file handle lives until file_close, across library calls: one call
 * opens it and hands it to the program, later calls write to and close it. */
int32_t bn_abi_shapes_host_handle_open(const bn_ctx *ctx, const char *path_str, int64_t *out) {
    const char *op = "BNAbiShapes.Shapes.HostHandleOpen";
    char path_buf[1024];
    if (out == NULL || !BN_HOST_HAS_SLOT(ctx, file_open) ||
        !copy_bn_path(ctx, path_str, path_buf, sizeof(path_buf))) {
        return fail(ctx, op);
    }
    uint64_t handle = 0;
    int32_t status =
        ctx->host->file_open(ctx->host_context, path_buf, BN_FILE_OPEN_APPEND, &handle);
    if (status != 0) {
        return report_host_fs_error(ctx, op, status, handle);
    }
    *out = (int64_t)handle;
    return 0;
}

int32_t bn_abi_shapes_host_handle_write(const bn_ctx *ctx, int64_t file, const char *text_str) {
    const char *op = "BNAbiShapes.Shapes.HostHandleWrite";
    const uint8_t *bytes = NULL;
    uint64_t len = 0;
    if (!BN_HOST_HAS_SLOT(ctx, file_write) || !BN_HOST_HAS_SLOT(ctx, string_bytes) ||
        ctx->host->string_bytes(ctx->host_context, text_str, &bytes, &len) != 0) {
        return fail(ctx, op);
    }
    int32_t status = ctx->host->file_write(ctx->host_context, (uint64_t)file,
                                           len > 0 ? bytes : NULL, (int64_t)len);
    if (status == BN_HOST_ERR_BROKEN_PIPE) {
        (void)bn_report_set(ctx, HOST_FS_CLOSED_CODE, op, "closed handle", "");
        return HOST_FS_CLOSED_CODE;
    }
    if (status != 0) {
        return fail(ctx, op);
    }
    return 0;
}

int32_t bn_abi_shapes_host_handle_close(const bn_ctx *ctx, int64_t file) {
    const char *op = "BNAbiShapes.Shapes.HostHandleClose";
    if (!BN_HOST_HAS_SLOT(ctx, file_close) ||
        ctx->host->file_close(ctx->host_context, (uint64_t)file) != 0) {
        return fail(ctx, op);
    }
    return 0;
}

/* Exercises BN_HOST_HAS_SLOT against the live host table, a legacy prefix-only
 * table (stopping at arc_release), an unsupported ABI version, and a truncated
 * bn_ctx without dereferencing past the readable table size. */
typedef struct bn_legacy_host_prefix {
    uint32_t abi_version;
    uint32_t size;
    int32_t (*allows)(void *, const char *);
    int32_t (*console_write)(void *, const uint8_t *, int64_t);
    int32_t (*console_flush)(void *);
    int32_t (*file_open_append)(void *, const char *, uint64_t *);
    int32_t (*file_write)(void *, uint64_t, const uint8_t *, int64_t);
    int32_t (*file_close)(void *, uint64_t);
    int64_t (*timestamp_ms)(void *);
    int32_t (*invoke)(void *, uint64_t, const uint64_t *, int64_t);
    uint64_t (*arc_register)(void *, const char *, void *, BnLibraryDestructor);
    void *(*arc_resolve)(void *, uint64_t, const char *);
    int32_t (*arc_retain)(void *, uint64_t);
    int32_t (*arc_release)(void *, uint64_t);
} bn_legacy_host_prefix;

int32_t bn_abi_shapes_check_slot_guard(const bn_ctx *ctx, int64_t mode) {
    const char *op = "BNAbiShapes.Shapes.CheckSlotGuard";
    if (ctx == NULL || ctx->host == NULL) {
        return fail(ctx, op);
    }
    if (mode == 0) {
        if (!BN_HOST_HAS_SLOT(ctx, string_bytes) || !BN_HOST_HAS_SLOT(ctx, string_new) ||
            !BN_HOST_HAS_SLOT(ctx, string_release) || !BN_HOST_HAS_SLOT(ctx, file_open) ||
            !BN_HOST_HAS_SLOT(ctx, file_read)) {
            return fail(ctx, op);
        }
        return 0;
    }
    if (mode == 1) {
        bn_legacy_host_prefix short_host;
        memset(&short_host, 0, sizeof(short_host));
        short_host.abi_version = ctx->host->abi_version;
        short_host.size = (uint32_t)sizeof(bn_legacy_host_prefix);
        short_host.allows = ctx->host->allows;
        short_host.console_write = ctx->host->console_write;
        short_host.console_flush = ctx->host->console_flush;
        short_host.file_open_append = ctx->host->file_open_append;
        short_host.file_write = ctx->host->file_write;
        short_host.file_close = ctx->host->file_close;
        short_host.timestamp_ms = ctx->host->timestamp_ms;
        short_host.invoke = ctx->host->invoke;
        short_host.arc_register = ctx->host->arc_register;
        short_host.arc_resolve = ctx->host->arc_resolve;
        short_host.arc_retain = ctx->host->arc_retain;
        short_host.arc_release = ctx->host->arc_release;

        bn_ctx short_ctx = *ctx;
        short_ctx.host = (const bn_host_v1 *)&short_host;
        short_ctx.report = NULL;

        if (!BN_HOST_HAS_SLOT(&short_ctx, console_write) ||
            !BN_HOST_HAS_SLOT(&short_ctx, arc_release)) {
            return fail(ctx, op);
        }
        if (BN_HOST_HAS_SLOT(&short_ctx, string_bytes) ||
            BN_HOST_HAS_SLOT(&short_ctx, string_new) ||
            BN_HOST_HAS_SLOT(&short_ctx, string_release) ||
            BN_HOST_HAS_SLOT(&short_ctx, file_open) || BN_HOST_HAS_SLOT(&short_ctx, file_read)) {
            return fail(ctx, op);
        }
        char *dummy = NULL;
        if (bn_abi_shapes_string_round_trip_or_error(&short_ctx, "x", 0, &dummy) == 0 ||
            dummy != NULL) {
            return fail(ctx, op);
        }
        if (bn_abi_shapes_host_file_read(&short_ctx, "data.txt", &dummy) == 0 || dummy != NULL) {
            return fail(ctx, op);
        }
        (void)bn_report_set(ctx, 14, op, "host table too short for required slot", "");
        return 14;
    }
    if (mode == 2) {
        bn_host_v1 future_host = *ctx->host;
        future_host.abi_version = BN_ABI_VERSION + 1u;
        bn_ctx future_ctx = *ctx;
        future_ctx.host = &future_host;
        future_ctx.report = NULL;
        if (BN_HOST_HAS_SLOT(&future_ctx, console_write) ||
            BN_HOST_HAS_SLOT(&future_ctx, string_new) || BN_HOST_HAS_SLOT(&future_ctx, file_open)) {
            return fail(ctx, op);
        }
        (void)bn_report_set(ctx, 15, op, "unsupported host ABI version", "");
        return 15;
    }
    if (mode == 3) {
        bn_ctx short_ctx = *ctx;
        short_ctx.size = (uint32_t)(sizeof(bn_ctx) - 1u);
        short_ctx.report = NULL;
        if (BN_HOST_HAS_SLOT(&short_ctx, console_write) ||
            BN_HOST_HAS_SLOT(&short_ctx, string_new) || BN_HOST_HAS_SLOT(&short_ctx, file_open)) {
            return fail(ctx, op);
        }
        (void)bn_report_set(ctx, 16, op, "context too short", "");
        return 16;
    }
    return fail(ctx, op);
}

/* Fails with a chosen report: when `report` is set, reports `code` (any
 * int32_t, zero and negative included); otherwise reports nothing. The status
 * is `code` when it is nonzero, else SHAPES_ERROR, so the tests can tell the
 * reported code from the returned status (language/0.7/error.md). */
int32_t bn_abi_shapes_report_code(const bn_ctx *ctx, int32_t code, int32_t report) {
    if (report != 0) {
        (void)bn_report_set(ctx, code, "BNAbiShapes.Shapes.ReportCode", "reported code",
                            "chosen by the caller");
    }
    return code != 0 ? code : SHAPES_ERROR;
}

/* Fails with a chosen report via `T OR Error` (`INTEGER OR Error`, where
 * `out` is widened to `int64_t *`). */
int32_t bn_abi_shapes_report_int(const bn_ctx *ctx, int32_t code, int32_t report, int64_t *out) {
    if (out != NULL) {
        *out = 0;
    }
    if (report != 0) {
        (void)bn_report_set(ctx, code, "BNAbiShapes.Shapes.ReportInt", "reported code",
                            "chosen by the caller");
    }
    return code != 0 ? code : SHAPES_ERROR;
}

/* `Label` crosses field by field: `name`, then `weight` widened to int64_t;
 * `scale` follows as an int32_t. */
int64_t bn_abi_shapes_describe(const bn_ctx *ctx, const char *name, int64_t weight, int32_t scale) {
    (void)ctx;
    return (int64_t)strlen(name) * 100 + weight * scale;
}

/* A native object whose destructor calls a BN function back. The records are
 * those of crates/bn_abi_layout/src/callback.rs. */
typedef struct {
    const uint8_t *data;
    uint32_t length;
} callback_bytes;

typedef struct {
    uint32_t kind;
    uint32_t flags;
    union {
        int64_t integer;
        double floating;
        uint8_t boolean;
        callback_bytes bytes;
        uint64_t handle;
    } payload;
} callback_value;

typedef uint32_t (*callback_fn)(void *, const callback_value *, uint32_t, callback_value *, void *);
typedef void (*callback_drop_fn)(void *);

enum { CALLBACK_INTEGER = 2, NOTIFIED_VALUE = 7 };

typedef struct {
    callback_fn action;
    void *context;
    callback_drop_fn drop_context;
} notifier;

void bn_abi_shapes_notifier_destroy(void *payload) {
    notifier *found = (notifier *)payload;
    if (found == NULL) {
        return;
    }
    if (found->action != NULL) {
        callback_value argument = {CALLBACK_INTEGER, 0, {NOTIFIED_VALUE}};
        (void)found->action(found->context, &argument, 1, NULL, NULL);
    }
    if (found->drop_context != NULL) {
        found->drop_context(found->context);
    }
    free(found);
}

uint64_t bn_abi_shapes_notifier_new(const bn_ctx *ctx) {
    if (!BN_HOST_HAS_SLOT(ctx, arc_register)) {
        return 0;
    }
    notifier *made = (notifier *)calloc(1, sizeof(notifier));
    if (made == NULL) {
        return 0;
    }
    uint64_t id = ctx->host->arc_register(ctx->host_context, "BNAbiShapes.Notifier", made,
                                          bn_abi_shapes_notifier_destroy);
    if (id == 0) {
        free(made);
    }
    return id;
}

int32_t bn_abi_shapes_notifier_watch(const bn_ctx *ctx, uint64_t handle, callback_fn action,
                                     void *context, callback_drop_fn drop_context,
                                     const callback_value *arguments, uint32_t count) {
    (void)arguments;
    (void)count;
    if (!BN_HOST_HAS_SLOT(ctx, arc_resolve)) {
        return 1;
    }
    notifier *found = (notifier *)ctx->host->arc_resolve(ctx->host_context, handle,
                                                         "BNAbiShapes.Notifier");
    if (found == NULL) {
        return 1;
    }
    found->action = action;
    found->context = context;
    found->drop_context = drop_context;
    return 0;
}

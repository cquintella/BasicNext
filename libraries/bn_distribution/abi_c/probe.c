/* A C library on the version-0 ABI. It checks the C/Rust boundary layout and
 * reaches the console only through the context. */
#include "bn_abi.h"

int32_t bn_abi_c_probe_write(const bn_ctx *ctx) {
    const uint32_t layout[BN_ABI_LAYOUT_COUNT] = {BN_ABI_C_LAYOUT_VALUES};
    const uint8_t line[] = {'a', 'b', 'i', '-', 'c', '\n'};
    int32_t checked = bn_abi_verify_layout(ctx, layout, BN_ABI_LAYOUT_COUNT);
    if (checked != 0) {
        return checked;
    }
    if (ctx == 0 || ctx->host == 0 || ctx->host->console_write == 0) {
        return 1;
    }
    return ctx->host->console_write(ctx->host_context, line, 6);
}

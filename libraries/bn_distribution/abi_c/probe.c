/* A C library on the version-0 ABI. It reaches the console only through the context. */
#include "bn_abi.h"

int32_t bn_abi_c_probe_write(const bn_ctx *ctx) {
    const uint8_t line[] = {'a', 'b', 'i', '-', 'c', '\n'};
    if (ctx == 0 || ctx->host == 0 || ctx->host->console_write == 0) {
        return 1;
    }
    return ctx->host->console_write(ctx->host_context, line, 6);
}

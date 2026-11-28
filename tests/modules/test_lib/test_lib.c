#include "bn_abi.h"

int64_t bn_test_lib_add(const bn_ctx *ctx, int64_t left, int64_t right) {
    (void)ctx;
    return left + right;
}

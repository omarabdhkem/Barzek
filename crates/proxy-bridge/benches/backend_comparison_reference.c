#include <stdint.h>

/* Exact C implementation of the array-sum AArch64 fixture: wrap-around
 * 64-bit addition over `len` little-endian valued elements. */
uint64_t array_sum_c(const uint64_t *values, uint64_t len) {
    uint64_t sum = 0;
    for (uint64_t index = 0; index < len; index++) {
        sum += values[index];
    }
    return sum;
}

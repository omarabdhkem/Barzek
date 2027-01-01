/* The M6b control library.
 *
 * A control for the run-share harness has to be the same shape as the thing
 * measured: an object, loaded by the engine, entered by symbol. Five bodies in
 * a test file are not a control, because the body path would pass them before
 * any loaded-object work existed (docs/ROADMAP.md, "The control, as a control
 * library").
 *
 * Rules this file keeps, because scripts/build-control-lib.sh asserts them:
 *   - no libc: built -nostdlib, so there is no DT_NEEDED
 *   - no TLS, no ifunc, no globals that need a non-relative relocation
 *   - every function is pure in its arguments, so qemu and the translator can
 *     be compared on the same inputs with no state to set up first
 *
 * The five shapes are the ones the differential fixtures already cover: an add
 * chain, a call that stays inside the object, a byte copy over a stack buffer,
 * branches on single bits, and a comparison chain that uses the condition
 * codes in both signed and unsigned form.
 */

static int helper_triple(int value) { return value * 3 + 1; }

int control_sum_six(int a, int b, int c, int d, int e, int f) {
    return (a + b) + (c + d) + (e + f) + ((a ^ f) & 7);
}

int control_nested_call(int a, int b) {
    int first = helper_triple(a);
    int second = helper_triple(b);
    return (first ^ second) + (first - second) / 2;
}

int control_memory_copy(const unsigned char *source, int length) {
    unsigned char buffer[32];
    int total = 0;
    int index;
    if (length < 0) {
        length = 0;
    }
    if (length > 32) {
        length = 32;
    }
    for (index = 0; index < length; index++) {
        buffer[index] = source[index] ^ (unsigned char)index;
    }
    for (index = 0; index < length; index++) {
        total = total * 31 + buffer[index];
    }
    return total ^ length;
}

int control_bit_branches(unsigned int bits) {
    int score = 0;
    if (bits & 1u) {
        score += 1;
    }
    if (bits & 0x100u) {
        score += 2;
    }
    if (bits & 0x10000u) {
        score += 4;
    }
    if ((bits >> 24) & 1u) {
        score += 8;
    }
    if (bits == 0u) {
        score = -1;
    }
    return score;
}

int control_condition_matrix(int left, int right) {
    int score = 0;
    if (left < right) {
        score += 1;
    }
    if ((unsigned int)left < (unsigned int)right) {
        score += 2;
    }
    if (left <= right) {
        score += 4;
    }
    if (left == right) {
        score += 8;
    }
    if (left > 0 && right < 0) {
        score -= 16;
    }
    return score;
}

/* Call one symbol in the Android image's own libc, and print the same line the
 * engine's `android_call` example prints, so the two can be compared.
 *
 * This is T1's oracle side from docs/ANDROID_VERIFICATION.md. It is built with
 * the NDK against the Android ABI and run under qemu-aarch64 with the image's
 * own /system as the prefix, so `dlopen("libc.so")` finds the image's bionic and
 * not the NDK's. The symbol is looked up by name, called with up to six signed
 * 64-bit arguments, and the result is printed as
 *
 *     <symbol>([<a0>, <a1>, ...]) = <result>
 *
 * which is the format `android_call` prints. A caller that cannot resolve the
 * symbol or open the library exits non-zero with the reason on stderr rather
 * than printing a line that looks like a result.
 */
#include <dlfcn.h>
#include <stdio.h>
#include <stdlib.h>

int main(int argc, char **argv) {
    if (argc < 2) {
        fprintf(stderr, "usage: t1_harness <symbol> [argument...]\n");
        return 2;
    }
    void *handle = dlopen("libc.so", RTLD_NOW);
    if (handle == NULL) {
        fprintf(stderr, "dlopen(libc.so): %s\n", dlerror());
        return 1;
    }
    void *symbol = dlsym(handle, argv[1]);
    if (symbol == NULL) {
        fprintf(stderr, "dlsym(%s): %s\n", argv[1], dlerror());
        return 1;
    }
    long arguments[6] = {0, 0, 0, 0, 0, 0};
    int count = argc - 2;
    if (count > 6) {
        count = 6;
    }
    for (int index = 0; index < count; index++) {
        arguments[index] = strtol(argv[index + 2], NULL, 10);
    }
    unsigned long (*function)(long, long, long, long, long, long) = symbol;
    unsigned long result = function(arguments[0], arguments[1], arguments[2],
                                    arguments[3], arguments[4], arguments[5]);
    printf("%s([", argv[1]);
    for (int index = 0; index < count; index++) {
        printf("%s%ld", index == 0 ? "" : ", ", arguments[index]);
    }
    printf("]) = %lu\n", result);
    return 0;
}

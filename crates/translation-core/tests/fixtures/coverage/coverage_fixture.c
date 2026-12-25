int add(int a, int b) { return a + b; }
int sub(int a, int b) { return a - b; }
unsigned mul(unsigned a, unsigned b) { return a * b; }
int max3(int a, int b, int c) { int m = a; if (b > m) m = b; if (c > m) m = c; return m; }
long sum_to(long n) { long s = 0; for (long i = 0; i < n; i++) s += i; return s; }
unsigned long long mix(unsigned long long x) {
    x ^= x >> 33;
    x *= 0xff51afd7ed558ccdULL;
    x ^= x >> 33;
    return x;
}

# glibc `jrand48_r` and `__drand48_iterate`, aarch64

`jrand48_r.aarch64.bin` (68 bytes) and `drand48_iterate.aarch64.bin` (112
bytes) are AArch64 machine code cut from the Debian arm64 build of glibc,
unaltered. The engine runs `jrand48_r` and compares the state it leaves with the
generator `drand48(3)` specifies. Nothing in the fixtures was written by this
project and nothing in them was changed.

## Provenance

- Package: `libc6` version `2.41-12+deb13u5`, architecture `arm64`, fetched from
  `http://deb.debian.org/debian/pool/main/g/glibc/libc6_2.41-12+deb13u5_arm64.deb`
  (2,488,872 bytes), the same package and digest `scripts/corpus.lock` pins.
- Source object: `usr/lib/aarch64-linux-gnu/libc.so.6` inside that package,
  sha256
  `8ca3645e66bacafe8f1f0d3a1919ec2b1f3931ec99015beec432a88ec5a4704e`.
- Symbols, from the object's own symbol table:
  - `jrand48_r@@GLIBC_2.17`, `FUNC WEAK DEFAULT`, vaddr `0x3ace0`, size 68.
  - `__drand48_iterate` at vaddr `0x390a0`, 112 bytes: the entry `jrand48_r`
    reaches with `bl` from `0x3acf8` (displacement `-7256`), and the region the
    object's `.eh_frame` gives it (`0x390a0..0x39110`).
- `.text` in that object is `PROGBITS` at vaddr `0x219c0` and file offset
  `0x219c0`, so the vaddr is the file offset and both cuts are exact.
- Extraction:
  ```
  dd if=libc.so.6 of=drand48_iterate.aarch64.bin bs=1 skip=$((0x390a0)) count=112
  dd if=libc.so.6 of=jrand48_r.aarch64.bin     bs=1 skip=$((0x3ace0)) count=68
  ```
- Resulting digests, asserted by the test so the fixtures cannot change
  silently:
  - `drand48_iterate.aarch64.bin`
    `6911b9a14d7ccbdb8770dd4c220900c0410c163501acb62c7e7be2ef300ca5d0`
  - `jrand48_r.aarch64.bin`
    `e1db330c5ef4020a533d88c27dd58a52eb868d6e3671303793ef484530bbdb3f`

## What the two bodies do

`jrand48_r(xsubi, buffer, result)`:

```
mov x19, x2        ; result
mov x20, x0        ; xsubi
bl  __drand48_iterate
tbnz w0, #31, out  ; the helper returns negative only on failure
ldrsw w1, [x20,#2] ; the four bytes at xsubi+2 are xsubi[1] and xsubi[2]
mov w0, #0
str x1, [x19]      ; *result = (xsubi[2] << 16) | xsubi[1], sign-extended
```

`__drand48_iterate(xsubi, buffer)`:

```
mov x2, x0
ldrh w0, [x1,#14]      ; buffer->initialized
cbz  w0, init
ldr  x5, [x1,#16]      ; A
ldrh w4, [x1,#12]      ; C
ldrh w1, [x2,#4]       ; xsubi[2]
ldrh w6, [x2,#0]       ; xsubi[0]
ldrh w3, [x2,#2]       ; xsubi[1]
orr  x1, x6, x1, lsl 32
ubfm w3, w3, #16, #15  ; xsubi[1] << 16
orr  x1, x1, x3
madd x1, x1, x5, x4    ; X*A + C
str  w1, [x2]          ; xsubi[0..2] = the low 32 bits
lsr  x1, x1, #32
strh w1, [x2,#4]       ; xsubi[2] = bits 32..47
init:
  mov A = 0x5DEECE66D, C = 0xB; store them into the buffer; branch back
```

## The expected values

The generator is the one `drand48(3)` documents: `X(n+1) = (A * X(n) + C) mod
2^48` with `A = 0x5DEECE66D`, `C = 0xB`, and the result is the top 32 bits of
the new state. Computed here from that definition, not from the engine:

```
X(0) = 0x123456789abc
X(1) = 0x1902d9aeca17   result 0x1902d9ae
X(2) = 0x689ef830b5d6   result 0x689ef830
```

The test's first call finds `buffer->initialized` clear and takes the path that
stores A and C; the second call is fed the state the first one left, finds the
flag set, and takes the multiply path.

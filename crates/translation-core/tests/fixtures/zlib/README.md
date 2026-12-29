# zlib `adler32_z`, aarch64

`adler32_z.aarch64.bin` is 1476 bytes of AArch64 machine code cut from the
Debian arm64 build of zlib, unaltered. The engine runs it and compares the result
with zlib's own answer. Nothing in the fixture was written by this project and
nothing in it was changed.

## Provenance

- Package: `zlib1g` version `1:1.2.13.dfsg-1`, architecture `arm64`, fetched from
  `http://deb.debian.org/debian/pool/main/z/zlib/zlib1g_1.2.13.dfsg-1_arm64.deb`
  (82,744 bytes).
- Source object: `lib/aarch64-linux-gnu/libz.so.1.2.13` inside that package,
  133,520 bytes, sha256
  `ffb1ab496e6eced03ab679075f9f2c415c7728a145cc7f63d614497102d73822`.
- Symbol: `adler32_z`, `FUNC GLOBAL DEFAULT`, section `.text`, vaddr `0x2700`,
  size 1476 bytes. `adler32` itself is 8 bytes at `0x2cc4` and is a jump to this
  function, which is why the fixture is `adler32_z`.
- `.text` in that object is `PROGBITS` at vaddr `0x2610` and file offset
  `0x2610`, so the vaddr is the file offset and the cut is exact.
- Extraction:
  `dd if=libz.so.1.2.13 of=adler32_z.aarch64.bin bs=1 skip=$((0x2700)) count=1476`
- Result: 1476 bytes, sha256
  `eafd4149a111b33f3cb98b8b25014e1acc00c72c337ab3a668644ca1f78b4468`. The test
  asserts this digest, so the fixture cannot change silently.

## The expected values

zlib's own C implementation produced them:

```
python3 -c "import zlib; print(hex(zlib.adler32(b'')))"             # 0x1
python3 -c "import zlib; print(hex(zlib.adler32(b'a')))"            # 0x620062
python3 -c "import zlib; print(hex(zlib.adler32(b'hello world')))"  # 0x1a0b045d
python3 -c "import zlib; print(hex(zlib.adler32(b'x'*6000)))"       # 0x1da4fd17
```

The last one is past zlib's 5552-byte `NMAX` block, so the loop's carry path runs
rather than only the straight line.

## Why a leaf function was enough

`adler32_z` contains no `BL` and no `BLR` and decodes completely: 369 of 369
words, no SIMD. That is a property of this function, not a claim about zlib. The
same decoder over the whole `libz.so.1.2.13` decodes 17,263 of 17,335 words
(99.6%), the missing 72 being 25 SIMD/FP and 47 other.

## Licence

zlib's licence, verbatim from the package's `usr/share/doc/zlib1g/copyright`:

```
 This software is provided 'as-is', without any express or implied
 warranty.  In no event will the authors be held liable for any damages
 arising from the use of this software.

 Permission is granted to anyone to use this software for any purpose,
 including commercial applications, and to alter it and redistribute it
 freely, subject to the following restrictions:

 1. The origin of this software must not be misrepresented; you must not
    claim that you wrote the original software. If you use this software
    in a product, an acknowledgment in the product documentation would be
    appreciated but is not required.
 2. Altered source versions must be plainly marked as such, and must not be
    misrepresented as being the original software.
 3. This notice may not be removed or altered from any source distribution.

 Jean-loup Gailly        Mark Adler
 jloup@gzip.org          madler@alumni.caltech.edu
```

Copyright 1995-2013 Jean-loup Gailly and Mark Adler.

The bytes here are an unaltered extract of a compiled binary, not source. This
note is the acknowledgment the licence asks for, not a claim of authorship.

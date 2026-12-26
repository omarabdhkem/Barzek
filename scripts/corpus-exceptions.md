# Corpus 2 exception log

Every deviation from the selection rule in `scripts/select-corpus.py`, one row
per deviation, written by the script that made the choice. The rule allows five
reasons; a sixth carries a written note below the table because it means the rule
was bent. A deviation is replaced by the next entry in the ranking, never by a
library chosen by hand.

## debian-trixie

60 candidates from the index, 20 selected, 24 deviation(s).

| package | soname | reason | detail | replaced by |
| --- | --- | --- | --- | --- |
| `libnewlib-arm-none-eabi` | `-` | the package ships no file matching *.so* | 0 file(s) not ELF or without SONAME, 0 without exported function symbols | `librccl1` (librccl.so.1) |
| `libfaust-static` | `-` | the package ships no file matching *.so* | 0 file(s) not ELF or without SONAME, 0 without exported function symbols | `librccl1` (librccl.so.1) |
| `libopenfoam` | `-` | the file is not ELF | 135 file(s) not ELF or without SONAME, 0 without exported function symbols | `libtorch2.6` (libtorch_cpu.so.2.6) |
| `openkim-models` | `-` | the file is not ELF | 551 file(s) not ELF or without SONAME, 0 without exported function symbols | `libtorch2.6` (libtorch_cpu.so.2.6) |
| `swe-sat-data` | `-` | the package ships no file matching *.so* | 0 file(s) not ELF or without SONAME, 0 without exported function symbols | `libqt6webenginecore6` (libQt6WebEngineCore.so.6) |
| `agda-stdlib` | `-` | the package ships no file matching *.so* | 0 file(s) not ELF or without SONAME, 0 without exported function symbols | `libqt6webenginecore6` (libQt6WebEngineCore.so.6) |
| `libmlir-22` | `libMLIR.so.22.1` | the source package already contributes a soname | source package llvm-toolchain-22 already contributes libLLVM.so.22.1 from libllvm22, which is larger | `libwebkit2gtk-4.1-0` (libwebkit2gtk-4.1.so.0) |
| `libdlib-data` | `-` | the package ships no file matching *.so* | 0 file(s) not ELF or without SONAME, 0 without exported function symbols | `libstd-rust-web-1.96` (librustc_driver-9ebdff2db9a0848c.so) |
| `libwebkitgtk-6.0-4` | `libwebkitgtk-6.0.so.4` | the source package already contributes a soname | source package webkit2gtk already contributes libwebkit2gtk-4.1.so.0 from libwebkit2gtk-4.1-0, which is larger | `libstd-rust-web-1.96` (librustc_driver-9ebdff2db9a0848c.so) |
| `snowball-data` | `-` | the package ships no file matching *.so* | 0 file(s) not ELF or without SONAME, 0 without exported function symbols | `libstd-rust-1.85` (librustc_driver-b0bb38b25ccad7b1.so) |
| `libclc-19` | `-` | the package ships no file matching *.so* | 0 file(s) not ELF or without SONAME, 0 without exported function symbols | `libstd-rust-1.85` (librustc_driver-b0bb38b25ccad7b1.so) |
| `libclc-18` | `-` | the package ships no file matching *.so* | 0 file(s) not ELF or without SONAME, 0 without exported function symbols | `libstd-rust-1.85` (librustc_driver-b0bb38b25ccad7b1.so) |
| `libclc-17` | `-` | the package ships no file matching *.so* | 0 file(s) not ELF or without SONAME, 0 without exported function symbols | `libstd-rust-1.85` (librustc_driver-b0bb38b25ccad7b1.so) |
| `mesa-vulkan-drivers` | `libvulkan_nouveau.so` | the source package already contributes a soname | source package mesa already contributes libRusticlOpenCL.so.1 from mesa-opencl-icd, which is larger | `libamd-comgr2` (libamd_comgr.so.2) |
| `swe-extra-data` | `-` | the package ships no file matching *.so* | 0 file(s) not ELF or without SONAME, 0 without exported function symbols | `libamd-comgr2` (libamd_comgr.so.2) |
| `libclang-cpp19` | `libclang-cpp.so.19.1` | the source package already contributes a soname | source package llvm-toolchain-19 already contributes libLLVM.so.19.1 from libllvm19, which is larger | `libamd-comgr2` (libamd_comgr.so.2) |
| `libmlir-19` | `libMLIR.so.19.1` | the source package already contributes a soname | source package llvm-toolchain-19 already contributes libLLVM.so.19.1 from libllvm19, which is larger | `libamd-comgr2` (libamd_comgr.so.2) |
| `libmlir-18` | `libMLIR.so.18.1` | the source package already contributes a soname | source package llvm-toolchain-18 already contributes libLLVM-18.so.18.1 from libllvm18, which is larger | `libamd-comgr2` (libamd_comgr.so.2) |
| `libclang-cpp18` | `libclang-cpp.so.18.1` | the source package already contributes a soname | source package llvm-toolchain-18 already contributes libLLVM-18.so.18.1 from libllvm18, which is larger | `libamd-comgr2` (libamd_comgr.so.2) |
| `libclang-cpp17t64` | `libclang-cpp.so.17` | the source package already contributes a soname | source package llvm-toolchain-17 already contributes libLLVM-17.so.1 from libllvm17t64, which is larger | `libamd-comgr2` (libamd_comgr.so.2) |
| `libclang-cpp22` | `libclang-cpp.so.22.1` | the source package already contributes a soname | source package llvm-toolchain-22 already contributes libLLVM.so.22.1 from libllvm22, which is larger | - |
| `libqt6webengine6-data` | `-` | the package ships no file matching *.so* | 0 file(s) not ELF or without SONAME, 0 without exported function symbols | - |
| `libmlir-17t64` | `libMLIR.so.17` | the source package already contributes a soname | source package llvm-toolchain-17 already contributes libLLVM-17.so.1 from libllvm17t64, which is larger | - |
| `libgtksourceview-5-tests` | `-` | the package ships no file matching *.so* | 0 file(s) not ELF or without SONAME, 0 without exported function symbols | - |

### Components and sections not in the pool

- component `contrib` - excluded: not part of Debian's free archive; its libraries are not guaranteed to build or run without non-free dependencies
- component `non-free` - excluded: not free software, so not part of the distribution proper
- component `non-free-firmware` - excluded: firmware blobs, no shared libraries to measure
- packages outside `Section: libs` - excluded before ranking: the corpus measures shared libraries, and this filter dropped 61156 of the pool's 68195 packages. It is a second narrowing of the corpus, recorded beside the size bias in `docs/COVERAGE.md`.

## ubuntu-noble

60 candidates from the index, 20 selected, 25 deviation(s).

| package | soname | reason | detail | replaced by |
| --- | --- | --- | --- | --- |
| `libnewlib-arm-none-eabi` | `-` | the package ships no file matching *.so* | 0 file(s) not ELF or without SONAME, 0 without exported function symbols | `libgraphblas7` (libgraphblas.so.7) |
| `libfaust-static` | `-` | the package ships no file matching *.so* | 0 file(s) not ELF or without SONAME, 0 without exported function symbols | `libgraphblas7` (libgraphblas.so.7) |
| `openkim-models` | `-` | the file is not ELF | 551 file(s) not ELF or without SONAME, 0 without exported function symbols | `libgraphblas7` (libgraphblas.so.7) |
| `swe-sat-data` | `-` | the package ships no file matching *.so* | 0 file(s) not ELF or without SONAME, 0 without exported function symbols | `libgraphblas7` (libgraphblas.so.7) |
| `agda-stdlib` | `-` | the package ships no file matching *.so* | 0 file(s) not ELF or without SONAME, 0 without exported function symbols | `libgraphblas7` (libgraphblas.so.7) |
| `libdlib-data` | `-` | the package ships no file matching *.so* | 0 file(s) not ELF or without SONAME, 0 without exported function symbols | `libwebkit2gtk-4.1-0` (libwebkit2gtk-4.1.so.0) |
| `snowball-data` | `-` | the package ships no file matching *.so* | 0 file(s) not ELF or without SONAME, 0 without exported function symbols | `libwebkit2gtk-4.1-0` (libwebkit2gtk-4.1.so.0) |
| `libclc-14` | `-` | the package ships no file matching *.so* | 0 file(s) not ELF or without SONAME, 0 without exported function symbols | `libwebkit2gtk-4.1-0` (libwebkit2gtk-4.1.so.0) |
| `libclc-18` | `-` | the package ships no file matching *.so* | 0 file(s) not ELF or without SONAME, 0 without exported function symbols | `libwebkit2gtk-4.1-0` (libwebkit2gtk-4.1.so.0) |
| `libclc-15` | `-` | the package ships no file matching *.so* | 0 file(s) not ELF or without SONAME, 0 without exported function symbols | `libstd-rust-1.75` (librustc_driver-a5a0b7023ef860c2.so) |
| `libclc-16` | `-` | the package ships no file matching *.so* | 0 file(s) not ELF or without SONAME, 0 without exported function symbols | `libstd-rust-1.75` (librustc_driver-a5a0b7023ef860c2.so) |
| `libclc-17` | `-` | the package ships no file matching *.so* | 0 file(s) not ELF or without SONAME, 0 without exported function symbols | `libstd-rust-1.75` (librustc_driver-a5a0b7023ef860c2.so) |
| `libwebkitgtk-6.0-4` | `libwebkitgtk-6.0.so.4` | the source package already contributes a soname | source package webkit2gtk already contributes libwebkit2gtk-4.1.so.0 from libwebkit2gtk-4.1-0, which is larger | `libstd-rust-1.75` (librustc_driver-a5a0b7023ef860c2.so) |
| `swe-extra-data` | `-` | the package ships no file matching *.so* | 0 file(s) not ELF or without SONAME, 0 without exported function symbols | `libamd-comgr2` (libamd_comgr.so.2) |
| `libmlir-18` | `libMLIR.so.18.1` | the source package already contributes a soname | source package llvm-toolchain-18 already contributes libLLVM.so.18.1 from libllvm18, which is larger | `libamd-comgr2` (libamd_comgr.so.2) |
| `libclang-cpp18` | `libclang-cpp.so.18.1` | the source package already contributes a soname | source package llvm-toolchain-18 already contributes libLLVM.so.18.1 from libllvm18, which is larger | `libamd-comgr2` (libamd_comgr.so.2) |
| `libclang-cpp17t64` | `libclang-cpp.so.17` | the source package already contributes a soname | source package llvm-toolchain-17 already contributes libLLVM-17.so.1 from libllvm17t64, which is larger | `libamd-comgr2` (libamd_comgr.so.2) |
| `libclang-cpp16t64` | `libclang-cpp.so.16` | the source package already contributes a soname | source package llvm-toolchain-16 already contributes libLLVM-16.so.1 from libllvm16t64, which is larger | `libgo22` (libgo.so.22) |
| `libclang-cpp15t64` | `libclang-cpp.so.15` | the source package already contributes a soname | source package llvm-toolchain-15 already contributes libLLVM-15.so.1 from libllvm15t64, which is larger | `libgo22` (libgo.so.22) |
| `libmlir-17t64` | `libMLIR.so.17` | the source package already contributes a soname | source package llvm-toolchain-17 already contributes libLLVM-17.so.1 from libllvm17t64, which is larger | `libgo16` (libgo.so.16) |
| `libclang-cpp14t64` | `libclang-cpp.so.14` | the source package already contributes a soname | source package llvm-toolchain-14 already contributes libLLVM-14.so.1 from libllvm14t64, which is larger | `libgo16` (libgo.so.16) |
| `libpinyin-data` | `-` | the package ships no file matching *.so* | 0 file(s) not ELF or without SONAME, 0 without exported function symbols | `libqt5webkit5` (libQt5WebKit.so.5) |
| `libgccjit0` | `libgccjit.so.0` | the source package already contributes a soname | source package gcc-14 already contributes libgo.so.23 from libgo23, which is larger | `libqt5webkit5` (libQt5WebKit.so.5) |
| `libmlir-16t64` | `libMLIR.so.16` | the source package already contributes a soname | source package llvm-toolchain-16 already contributes libLLVM-16.so.1 from libllvm16t64, which is larger | - |
| `vulkan-validationlayers` | `-` | the file is not ELF | 1 file(s) not ELF or without SONAME, 0 without exported function symbols | - |

### Components and sections not in the pool

- component `restricted` - excluded: not free software, and Ubuntu's counterpart to Debian's non-free
- component `multiverse` - excluded: not free software, so not part of the free archive
- packages outside `Section: libs` - excluded before ranking: the corpus measures shared libraries, and this filter dropped 62701 of the pool's 69641 packages. It is a second narrowing of the corpus, recorded beside the size bias in `docs/COVERAGE.md`.

## Notes on reasons outside the five

- `the package ships no file matching *.so*` - sixth reason, noted rather than allowed: the stage-2 ranking only ranks shared objects, so a candidate with none contributes nothing and the walk continues. No library is substituted for it and no slot is filled by hand.

## What the index and the extracted file disagreed about

- Ubuntu's arm64 archive is `ports.ubuntu.com`; `archive.ubuntu.com` has no
  `noble/main/binary-arm64` index and answers 404, so `ports` is the official
  arm64 index and the one recorded in the lock header.
- The soname-to-package mapping is not one-to-one: in trixie `libz.so.1` ships
  in both `zlib1g` and `libzadc4`, and Debian's contents search lists
  `libstdc++.so.6` only under debug packages, which is wrong. Each selected
  soname is asserted against the package that was actually extracted, and the
  script fails loudly rather than trusting a contents listing.
- The largest-Installed-Size packages are not libraries: in trixie the top of
  the index is kernel debug packages, documentation, data and game assets. They
  are logged as deviations and contribute nothing, which is why the candidate
  bound of 60 is a cost bound and not a filter on what gets chosen.


# Verifying Barzek against real AArch64 Android, from where the project actually sits

Read on 27 December 2026, against `main` as of that day: workflows, `docs/ROADMAP.md`, `docs/OWNER.md`, `docs/NATIVE_BRIDGE_CONTRACT.md`, and the Actions run history. Every claim marked VERIFIED was executed or read in the original source during this investigation. Everything else is marked INFERRED or UNTESTED.

**Headline.** The engine can be checked against real Android code today, for free, on Actions, with no device and no Codespaces. The NativeBridge claim is the part that cannot, and the reason is not the missing device: the bridge refuses the namespace path Android uses to load app libraries. Separately, the roadmap already excludes the project's own fixture from counting, and records what a consumer would need without gating it; what is missing is not the rule but a check that runs real Android code, which sections 1 to 3 say can be built without a device.

---

## 1. What can be verified without Android

**VERIFIED, by running it on x86_64 Linux with no KVM and no Android.**

- **Real AArch64 Android binaries are fetchable.** Google publishes arm64-v8a system images on `dl.google.com`. I pulled API 24 (305 MB), API 28 (600 MB) and API 30 (705 MB). API 24 is a bare ext4 whose root is `/system`; API 28 is a small GPT with an ext4 system partition; both extract with `7z`. API 30 hides a 3.2 GB `super.img` inside a GPT, so it needs `lpunpack`.
- **Real app code is just as available.** F-Droid's Termux APK (`com.termux`, versionCode 1022, 115 MB) ships `lib/arm64-v8a/libtermux.so` and `lib/x86_64/libtermux.so`, with `NEEDED` libc.so, libm.so, libstdc++.so, libdl.so, every import versioned `@LIBC`, and JNI exports.
- **Real bionic userland runs under qemu-user.** Using the same `qemu-aarch64-static` 7.2.0 that the repository's differential job already pins: API 24 `toybox` and `sh`, and API 28 `toybox` and `sh`, all run with correct output and exit 0, given a full `/system` sysroot (bin, lib64, etc) and the `-L` prefix. An NDK r27c binary built for `aarch64-linux-android24` and linked dynamically runs against API 28's real `libc.so` too.
- **Gotcha.** A statically linked NDK binary aborts under qemu with bionic's own error: `executable's TLS segment is underaligned: alignment is 8 (skew 0), needs to be at least 64 for ARM64 Bionic`. Patching `PT_TLS p_align` in the ELF header from 8 to 64 makes it run correctly. Dynamic binaries are unaffected.
- **Reproduce in four steps:** download an arm64-v8a system image zip, extract `system/bin` and `system/lib64` with `7z`, `chmod +x`, then `qemu-aarch64-static -L <root> <root>/system/bin/toybox echo hi`.

So the Android linker does not make this meaningless. bionic under qemu-user is real bionic: real ELF conventions, real symbol versioning, real libc code, real syscall numbers. What you do not get is the Android kernel surface (binder, ashmem, selinux, property service) and ART.

**INFERRED / UNTESTED.** I tested API 24 and API 28 bionic. API 35+ may need more, because 16 KB page alignment landed in Android 15. Full app startup under qemu-user is a different problem and I would not assume it works.

---

## 2. What GitHub Actions offers here

**VERIFIED from GitHub's own pages.**

- **Standard runners on a public repository are free and unlimited.** The billing page says: "The use of standard GitHub-hosted runners is free: In public repositories." Barzek is public. The quota problem is Codespaces, not Actions. Minutes are not the constraint.
- **`ubuntu-latest` on a public repository:** 4 vCPU, 16 GB RAM, 14 GB SSD, x64.
- **Job cap:** 6 hours per job on GitHub-hosted runners.
- **Hardware acceleration: yes.** The 2024-04-02 changelog extended hardware-accelerated Android virtualization to 2-vCPU standard Linux runners (4-vCPU runners already had it), with a udev rule needed to expose `/dev/kvm` to the runner user. It is undocumented outside that changelog and unsupported. Still true in practice: `actions/runner-images#14482` (30 July 2026) is a workflow on `ubuntu-latest` booting an API 35 AVD with KVM in 45 to 54 seconds.
- **The runner image already carries the Android SDK:** command-line tools, platform-tools, build-tools, SDK platforms through 37, and NDK 27.3/29/30, with `ANDROID_HOME` and `ANDROID_NDK` set. Only the emulator package and one system image need downloading, roughly 1 to 1.5 GB.
- **Real numbers on this repository:** CI run 51880726719 took 1m39s wall (`Validate` 1m33s, `Differential` 55s, `MSRV` 16s). An emulator job adds image download or cache restore, AVD create, 45 to 60 s boot, then the test. Realistic 6 to 10 minutes for a first version, 5 to 8 after caching. Quota cost: 0.

---

## 3. Cheaper honest paths

1. **Actions plus an x86_64 emulator.** Free, already this project's CI, KVM-accelerated. This is the answer. The NativeBridge target is x86_64 Android (arm64 app code on an x86_64 system), and an x86_64 emulator image is exactly that. No device farm needed. Availability VERIFIED; the job itself is not yet built.
2. **Firebase Test Lab.** VERIFIED: Spark (no cost) gives 10 test runs per day on virtual devices and 5 per day on physical. Blaze starts with 60 min/day virtual and 30 min/day physical free, then $1/h virtual and $5/h physical. Virtual devices are x86_64. Costs a Google Cloud project and gcloud auth, so more friction than the first option for the same coverage.
3. **redroid or any Android-in-Docker.** Needs binderfs, and ashmem below 5.18, in the host kernel; redroid's own deploy doc says so. Hosted runners are VMs and I could not verify those modules load there. INFERRED blocked unless proven otherwise.
4. **qemu-user with an Android system image.** Not a shortcut but a complement: it runs Android userland, verified above, and it is the only cheap way to get an Android-ABI oracle. It cannot host an app process.
5. **The owner's phone.** Almost certainly arm64, and an arm64 Android device has nothing to translate to, because Barzek emits x86_64. A phone does not solve this, and it would need him to drive it.

---

## 4. The smallest test that means something

**What proves nothing:** the existing e2e, where a host harness written by the project calls the `NativeBridgeItf` vtable against a fixture the project compiled. It exercises the code path, not Android. The roadmap already says so: the row claims no consumer, it records what a consumer would need as "recorded rather than gated", and a paragraph headed "What satisfies this row today does not count" names `crates/proxy-bridge/tests/e2e_native_bridge.rs` by path and says a reader would otherwise take it as the milestone being met. So the criterion is not the defect. What is missing is a check that runs real Android code and can be pointed at: that is what the tiers below build, and none of them needs a device.

Three tiers, cheapest first.

- **T1, no Android, about a day.** bionic's `libc.so` from an official image as the real library. Load it through the engine, enter one pure exported function by symbol, compare with `qemu-aarch64` running the same function in the same bionic. This is the M7 gate with Android artifacts instead of Debian ones. **Corrected 27 December 2026, after building it:** it does not exercise bionic's IFUNC-using memcpy family on the image this tier names. API 24's `libc.so` defines 1,167 FUNC symbols and **0 IFUNC** ones (parsed from its own `.dynsym`), so `memcpy`, `memset` and `strlen` there are plain functions and nothing in that image dispatches through a resolver. Covering IFUNC needs an image that ships one, which is a separate item with its own pin.
- **T2, no Android, half a day.** Load a real APK `.so` (`libtermux.so` or any app) through the engine and bind its `@LIBC` imports against the image's `libc.so`. Loading and relocation only, no execution. Catches bionic-specific ELF assumptions early. **What it establishes, stated precisely:** every import resolves, and the version-need names the object each one was expected from. The loader matches by name and does not compare versions, so T2 does not establish that the right version was selected, and a guard that said "resolved" without that qualification would be claiming more than the code does.
- **T3, the one that means something, about a day of CI work.** On the x86_64 emulator, `adb push` a small x86_64 native test binary to `/data/local/tmp`, have it `dlopen` `libproxy_bridge.so`, drive the vtable, load one real arm64-v8a `.so`, call one function, and compare with T1's qemu result. Every element is real: real Android linker, real bionic, real guest object, real bridge. What it still does not prove is ART calling the bridge for an app.
- **T4, the real claim, and it is a milestone rather than a test.** Making the system use Barzek as its NativeBridge needs namespace support, which does not exist. The contract lists the namespace callbacks as stubs and namespace isolation as a non-goal, and AOSP's `libnativebridge` gates `NativeBridgeLoadLibraryExt` on the bridge advertising the namespace version (`native_bridge.cc`). On any modern Android the app's arm64 library load hits a stub before translation starts. A device or emulator would show that failure on day one. The finding is that the milestone is missing a capability, not only a device.

**Recommendation.** Do T1 and T2 now, free, with no new infrastructure, then adopt T3 as the replacement criterion for the Android gate. That turns an unverifiable claim into a reproducible one at zero cost, and it does not wait for 1 January, because it needs Actions, not Codespaces.

---

## Sources read for this document

- https://docs.github.com/en/billing/concepts/product-billing/github-actions
- https://docs.github.com/en/actions/reference/runners/github-hosted-runners
- https://docs.github.com/en/actions/reference/limits
- https://github.blog/changelog/2024-04-02-github-actions-hardware-accelerated-android-virtualization-now-available/
- https://github.com/actions/runner-images/issues/14482
- https://raw.githubusercontent.com/actions/runner-images/main/images/ubuntu/Ubuntu2404-Readme.md
- https://firebase.google.com/docs/test-lab/usage-quotas-pricing
- https://github.com/remote-android/redroid-doc/blob/master/deploy/ubuntu.md
- https://dl.google.com/android/repository/sys-img/android/sys-img2-1.xml (image index)
- https://android.googlesource.com/platform/art/+/refs/heads/main/libnativebridge/native_bridge.cc
- Repository: `.github/workflows/rust-ci.yml` (pins `qemu-aarch64-static` v7.2.0 by SHA-256), `docs/ROADMAP.md`, `docs/NATIVE_BRIDGE_CONTRACT.md`, `docs/OWNER.md`, Actions run 51880726719.

## Unfinished / not verified

- Nothing asked for is unanswered.
- Not done: no workflow written, nothing pushed, no emulator job run (each would be a change to the repository).
- Not verified: whether API 35+ bionic needs more than the API 24/28 setup that was run; whether hosted runners can load binder modules; whether any of this runs inside an ART app process without further work; and the size of the namespace work (the contract was read, not that code path).

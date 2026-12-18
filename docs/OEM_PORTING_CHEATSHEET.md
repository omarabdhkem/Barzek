# OEM porting cheatsheet

Use the exact exception or service descriptor from `logcat`; similar-looking
failures can have different owners. The fixes below reflect the current
workspace implementation, not a claim that its starter libraries provide a
complete Android runtime integration.

| `logcat` symptom | What it usually means | Exact fix / project boundary |
| --- | --- | --- |
| `java.lang.UnsatisfiedLinkError: dlopen failed: library "libproxy_bridge.so" not found` | The process cannot locate a library for its ABI. | Build the Android guest library, not the Linux host library: `cargo build -p proxy-bridge --target x86_64-linux-android --release` for an x86_64 Android guest. Install the output in the package's matching `jniLibs/x86_64/` directory, or package it in the Android product image at the path the consumer loads. Check the artifact with `file` and confirm that the process ABI and filename match. For ARM64 Android, build for `aarch64-linux-android`; do not substitute that guest library for an x86_64 host library. |
| `java.lang.UnsatisfiedLinkError: No implementation found for ...` | The Java/Kotlin native declaration has no matching JNI implementation or registration. | `proxy-bridge` currently exports only `oem_bridge_abi_version`, `oem_bridge_backend_name`, `oem_bridge_call_i64`, and `oem_bridge_status`; these are C ABI exports, not JNI method implementations. Match the Java declaration's package/class/method and JNI descriptor, then add a JNI wrapper or `RegisterNatives` mapping in the Android-facing bridge. A C ABI function with a different name/signature will not satisfy `native` method lookup. |
| `java.lang.NoSuchMethodError: ...` | Runtime Java/Kotlin code called a method absent from the class/interface loaded in the guest. | This is an Android API/classpath mismatch, not a missing C symbol. Match the app or framework build to the Android API shipped in the System image and provide the exact method with the required descriptor in the owning Java/Kotlin class or framework/service implementation. Do not try to fix it by adding a function to `proxy-bridge`: its public functions are C ABI only. If the stack trace instead identifies a native-bridge ABI entry point, compare the Digitalis binary and its matching Android-version configuration. |
| `ServiceManager: Waiting for vendor.example.hardware.IFoo/default` (or repeated `getService`/`checkService` failures for `vendor.*`) | The expected vendor Binder service is not registered, is registered under another instance/descriptor, or its service process did not start. | In `hal-mocks`, implement `HalService::descriptor()` with the exact descriptor requested by the client and register that implementation in `default_registry()`; `HalRegistry::dispatch()` only finds exact descriptor keys. The current mocks are `vendor.oem.hardware.fingerprint`, `vendor.oem.hardware.fastcharge`, and `vendor.oem.hardware.sensors`. **That registry is process-local and does not register Binder services.** To satisfy Android `ServiceManager`, add/build the matching AIDL or HIDL service, register the right instance with the Android service manager, and add its init/VINTF declarations and permissions to the image. A mock registry entry alone cannot resolve this wait. |
| `NoSuchMethodError` near an OEM HAL client, followed by service retries | Client/server framework API versions may also differ, even if a service is running. | Check the interface version and method signature in the actual AIDL/HIDL or Java interface, then rebuild the client and service against matching generated bindings. `hal-mocks::HalService::transact(&str) -> String` is a generic Rust stub protocol, not an Android AIDL/HIDL method surface; adding a string request handler cannot implement a missing Binder method. |

## Useful checks

Inspect the Android-facing library and its exports:

```sh
file path/to/libproxy_bridge.so
nm -D --defined-only path/to/libproxy_bridge.so
```

The second command should show the `oem_bridge_*` C ABI symbols. For Java
native declarations, inspect the class/method descriptors (for example with
`javap -s`) and compare them to the JNI wrapper or registration table; exported
C ABI names are not evidence of JNI compatibility.

Inspect the descriptor keys the current mock registry actually contains:

```text
vendor.oem.hardware.fingerprint
vendor.oem.hardware.fastcharge
vendor.oem.hardware.sensors
```

The `rom-analyzer` reports ELF dependencies and missing OEM-named libraries
present in its input set. It does not create replacement libraries, Binder
services, Android overlays, or flashable images. Treat its output as a triage
lead and validate any proposed implementation against the Android image and
the affected device's interface definitions.

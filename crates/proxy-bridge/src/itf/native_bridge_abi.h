/*
 * NativeBridgeItf ABI definitions for the android-oem-bridge proof of concept.
 *
 * This header mirrors the layout of the AOSP ART definition in
 * libnativebridge/include/nativebridge/native_bridge.h. It intentionally does
 * not include AOSP headers (or jni.h): JNI types are opaque pointers here
 * because this bridge never calls into the JVM.
 *
 * The layout tracks version 6 of the interface, so it can be embedded in a
 * modern runtime without layout drift. The bridge only advertises version 3
 * (see NativeBridgeItf.version below); versions 4-6 callbacks are NULL and
 * isCompatibleWith() rejects them. See docs/NATIVE_BRIDGE_CONTRACT.md.
 */

#ifndef ANDROID_OEM_BRIDGE_NATIVE_BRIDGE_ABI_H
#define ANDROID_OEM_BRIDGE_NATIVE_BRIDGE_ABI_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/* Opaque JNI-era runtime types. Only the pointer layout matters here. */
typedef void* jni_env_t;
typedef void* jmethod_id_t;
typedef void* jclass_t;
typedef void* jni_native_method_t;

struct native_bridge_namespace_t;

struct NativeBridgeRuntimeValues {
  const char* os_arch;
  const char* cpu_abi;
  const char* cpu_abi2;
  const char** supported_abis;
  int32_t abi_count;
};

typedef bool (*NativeBridgeSignalHandlerFn)(int, void*, void*);

struct NativeBridgeRuntimeCallbacks {
  const char* (*getMethodShorty)(jni_env_t env, jmethod_id_t mid);
  uint32_t (*getNativeMethodCount)(jni_env_t env, jclass_t clazz);
  uint32_t (*getNativeMethods)(jni_env_t env,
                              jclass_t clazz,
                              jni_native_method_t methods,
                              uint32_t method_count);
};

/*
 * Version history of the fields, in declaration order:
 *   v1: version, initialize, loadLibrary, getTrampoline, isSupported, getAppEnv
 *   v2: isCompatibleWith, getSignalHandler
 *   v3: unloadLibrary, getError, isPathSupported, unused_initAnonymousNamespace,
 *       createNamespace, linkNamespaces, loadLibraryExt
 *   v4: getVendorNamespace
 *   v5: getExportedNamespace
 *   v6: preZygoteFork
 */
struct NativeBridgeCallbacks {
  uint32_t version;

  bool (*initialize)(const struct NativeBridgeRuntimeCallbacks* runtime_cbs,
                     const char* private_dir,
                     const char* instruction_set);
  void* (*loadLibrary)(const char* libpath, int flag);
  void* (*getTrampoline)(void* handle,
                         const char* name,
                         const char* shorty,
                         uint32_t len);
  bool (*isSupported)(const char* libpath);
  const struct NativeBridgeRuntimeValues* (*getAppEnv)(const char* instruction_set);

  bool (*isCompatibleWith)(uint32_t bridge_version);
  NativeBridgeSignalHandlerFn (*getSignalHandler)(int signal);

  int (*unloadLibrary)(void* handle);
  const char* (*getError)(void);
  bool (*isPathSupported)(const char* library_path);
  bool (*unused_initAnonymousNamespace)(const char* name, const char* dir);
  struct native_bridge_namespace_t* (*createNamespace)(
      const char* name,
      const char* ld_library_path,
      const char* default_library_path,
      uint64_t type,
      const char* permitted_when_isolated_path,
      struct native_bridge_namespace_t* parent_ns);
  bool (*linkNamespaces)(struct native_bridge_namespace_t* from,
                         struct native_bridge_namespace_t* to,
                         const char* shared_libs_sonames);
  void* (*loadLibraryExt)(const char* libpath,
                          int flag,
                          struct native_bridge_namespace_t* ns);

  struct native_bridge_namespace_t* (*getVendorNamespace)(void);
  struct native_bridge_namespace_t* (*getExportedNamespace)(const char* name);
  void (*preZygoteFork)(void);
};

/* The single interface object exported by the bridge shared library. */
extern struct NativeBridgeCallbacks NativeBridgeItf;

/*
 * Layout pinning. The offsets match the AOSP v6 struct on 64-bit Android and
 * Linux hosts. They are compile-time checks, not runtime behavior.
 */
#if UINTPTR_MAX == UINT64_MAX
_Static_assert(offsetof(struct NativeBridgeCallbacks, initialize) == 8,
               "NativeBridgeCallbacks.initialize offset");
_Static_assert(offsetof(struct NativeBridgeCallbacks, getAppEnv) == 40,
               "NativeBridgeCallbacks.getAppEnv offset");
_Static_assert(offsetof(struct NativeBridgeCallbacks, isCompatibleWith) == 48,
               "NativeBridgeCallbacks.isCompatibleWith offset");
_Static_assert(offsetof(struct NativeBridgeCallbacks, getSignalHandler) == 56,
               "NativeBridgeCallbacks.getSignalHandler offset");
_Static_assert(offsetof(struct NativeBridgeCallbacks, unloadLibrary) == 64,
               "NativeBridgeCallbacks.unloadLibrary offset");
_Static_assert(offsetof(struct NativeBridgeCallbacks, getError) == 72,
               "NativeBridgeCallbacks.getError offset");
_Static_assert(offsetof(struct NativeBridgeCallbacks, loadLibraryExt) == 112,
               "NativeBridgeCallbacks.loadLibraryExt offset");
_Static_assert(offsetof(struct NativeBridgeCallbacks, getVendorNamespace) == 120,
               "NativeBridgeCallbacks.getVendorNamespace offset");
_Static_assert(offsetof(struct NativeBridgeCallbacks, getExportedNamespace) == 128,
               "NativeBridgeCallbacks.getExportedNamespace offset");
_Static_assert(offsetof(struct NativeBridgeCallbacks, preZygoteFork) == 136,
               "NativeBridgeCallbacks.preZygoteFork offset");
_Static_assert(sizeof(struct NativeBridgeCallbacks) == 144,
               "NativeBridgeCallbacks size");
_Static_assert(sizeof(struct NativeBridgeRuntimeCallbacks) == 24,
               "NativeBridgeRuntimeCallbacks size");
#endif

#ifdef __cplusplus
} /* extern "C" */
#endif

#endif /* ANDROID_OEM_BRIDGE_NATIVE_BRIDGE_ABI_H */

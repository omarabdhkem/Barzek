/*
 * NativeBridgeItf entry points.
 *
 * The interface object lives here in C so its layout is exactly the AOSP
 * definition (see native_bridge_abi.h). Every callback forwards into the Rust
 * implementation in native_bridge.rs; no translation logic lives in C.
 */

#include "native_bridge_abi.h"

/* Rust implementation of the NativeBridgeItf callbacks. */
extern bool oem_nb_initialize(const struct NativeBridgeRuntimeCallbacks* runtime_cbs,
                              const char* private_dir,
                              const char* instruction_set);
extern void* oem_nb_load_library(const char* libpath, int flag);
extern void* oem_nb_get_trampoline(void* handle,
                                  const char* name,
                                  const char* shorty,
                                  uint32_t len);
extern bool oem_nb_is_supported(const char* libpath);
extern const struct NativeBridgeRuntimeValues* oem_nb_get_app_env(
    const char* instruction_set);
extern bool oem_nb_is_compatible_with(uint32_t bridge_version);
extern NativeBridgeSignalHandlerFn oem_nb_get_signal_handler(int signal);
extern int oem_nb_unload_library(void* handle);
extern const char* oem_nb_get_error(void);
extern bool oem_nb_is_path_supported(const char* library_path);
extern bool oem_nb_init_anonymous_namespace(const char* name, const char* dir);
extern struct native_bridge_namespace_t* oem_nb_create_namespace(
    const char* name,
    const char* ld_library_path,
    const char* default_library_path,
    uint64_t type,
    const char* permitted_when_isolated_path,
    struct native_bridge_namespace_t* parent_ns);
extern bool oem_nb_link_namespaces(struct native_bridge_namespace_t* from,
                                   struct native_bridge_namespace_t* to,
                                   const char* shared_libs_sonames);
extern void* oem_nb_load_library_ext(const char* libpath,
                                     int flag,
                                     struct native_bridge_namespace_t* ns);

#if defined(__GNUC__)
#define OEM_BRIDGE_EXPORT __attribute__((visibility("default")))
#else
#define OEM_BRIDGE_EXPORT
#endif

/*
 * Version 3 is the supported contract. The v4-v6 fields are part of the
 * layout but are not advertised: they are NULL and isCompatibleWith()
 * returns false for versions above 3.
 */
OEM_BRIDGE_EXPORT struct NativeBridgeCallbacks NativeBridgeItf = {
    .version = 3,
    .initialize = oem_nb_initialize,
    .loadLibrary = oem_nb_load_library,
    .getTrampoline = oem_nb_get_trampoline,
    .isSupported = oem_nb_is_supported,
    .getAppEnv = oem_nb_get_app_env,
    .isCompatibleWith = oem_nb_is_compatible_with,
    .getSignalHandler = oem_nb_get_signal_handler,
    .unloadLibrary = oem_nb_unload_library,
    .getError = oem_nb_get_error,
    .isPathSupported = oem_nb_is_path_supported,
    .unused_initAnonymousNamespace = oem_nb_init_anonymous_namespace,
    .createNamespace = oem_nb_create_namespace,
    .linkNamespaces = oem_nb_link_namespaces,
    .loadLibraryExt = oem_nb_load_library_ext,
    .getVendorNamespace = NULL,
    .getExportedNamespace = NULL,
    .preZygoteFork = NULL,
};

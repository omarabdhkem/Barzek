//! Rust implementation of the `NativeBridgeItf` callbacks.
//!
//! The C entry points in `src/itf/native_bridge_itf.c` forward here. This
//! module owns the bridge state (loaded guest libraries, translated
//! trampolines) and selects a [`TranslationBackend`].
//!
//! Thread safety: `initialize`, `loadLibrary`, `getTrampoline`,
//! `unloadLibrary`, and the namespace stubs share one global mutex, so they
//! may be called concurrently. `getError` is thread-local. All callbacks are
//! idempotent or return a defined error for invalid input.
//!
//! Ownership: handles returned by `loadLibrary` are owned by the bridge and
//! remain valid until `unloadLibrary` (or process exit). Trampoline code is
//! allocated in W^X memory and intentionally retained for the process
//! lifetime, even after `unloadLibrary`, so a stale host pointer can never
//! point at unmapped memory.

use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::{CStr, CString, OsStr, c_char, c_int, c_void};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{LazyLock, Mutex, MutexGuard, OnceLock};

use translation_core::code_cache::CodeCache;
use translation_core::{
    ExecutableCode, ReferenceInterpreter, TRANSLATOR_CACHE_VERSION, TranslationBackend,
    TranslationRequest, TranslatorInterpreterBackend,
};

use crate::abi::{
    NativeBridgeNamespace, NativeBridgeRuntimeCallbacks, NativeBridgeRuntimeValues,
    NativeBridgeSignalHandlerFn, SUPPORTED_NATIVE_BRIDGE_VERSION,
};
use crate::elf::LoadedLibrary;

static BACKEND: OnceLock<Box<dyn TranslationBackend>> = OnceLock::new();
static STATE: LazyLock<Mutex<BridgeState>> = LazyLock::new(|| Mutex::new(BridgeState::new()));
static NEXT_HANDLE: AtomicUsize = AtomicUsize::new(1);
static CACHE_HITS: AtomicU64 = AtomicU64::new(0);
static CACHE_MISSES: AtomicU64 = AtomicU64::new(0);

const CACHE_DIR_ENV: &str = "OEM_TRANSLATION_CACHE_DIR";

thread_local! {
    static LAST_ERROR: RefCell<CString> =
        RefCell::new(CString::new("no error").expect("literal without NUL"));
}

struct BridgeState {
    libraries: HashMap<usize, LoadedLibrary>,
    trampolines: HashMap<(usize, String), usize>,
    cache_root: Option<PathBuf>,
    // Sealed code is kept for the process lifetime; see the module docs.
    executable: Vec<ExecutableCode>,
    execution_plans: Vec<std::sync::Arc<ReferenceInterpreter>>,
    // Map-backed runtimes whose address a generated stub holds.
    map_runtimes: Vec<std::sync::Arc<translation_core::TranslationRuntime>>,
}

impl BridgeState {
    fn new() -> Self {
        Self {
            libraries: HashMap::new(),
            trampolines: HashMap::new(),
            cache_root: None,
            executable: Vec::new(),
            execution_plans: Vec::new(),
            map_runtimes: Vec::new(),
        }
    }
}

fn state() -> MutexGuard<'static, BridgeState> {
    STATE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Number of trampoline requests served from the persistent code cache.
pub fn code_cache_hit_count() -> u64 {
    CACHE_HITS.load(Ordering::Relaxed)
}

/// Number of trampoline requests that had to be translated on a cache miss.
pub fn code_cache_miss_count() -> u64 {
    CACHE_MISSES.load(Ordering::Relaxed)
}

/// Where the persistent code cache lives, when there is one.
///
/// The persistent cache is written to a directory the host names, or to one the
/// `OEM_TRANSLATION_CACHE_DIR` environment variable names. There is deliberately
/// no default: a shared temporary directory would be an artefact another user
/// could write to, and a cache entry's integrity digest lives in the entry
/// itself, so a planted entry would pass every check. Without a named directory
/// the bridge keeps only its in-process trampoline map.
fn cache_root(state: &BridgeState) -> Option<PathBuf> {
    cache_root_from(state.cache_root.clone(), std::env::var_os(CACHE_DIR_ENV))
}

/// The decision itself, split out so it can be tested without touching the
/// environment or the filesystem.
fn cache_root_from(
    configured: Option<PathBuf>,
    environment: Option<std::ffi::OsString>,
) -> Option<PathBuf> {
    if let Some(root) = configured {
        return Some(root);
    }
    match environment {
        Some(value) if !value.is_empty() => Some(PathBuf::from(value)),
        _ => None,
    }
}

pub(crate) fn set_last_error(message: impl AsRef<str>) {
    let bytes: Vec<u8> = message.as_ref().bytes().filter(|&byte| byte != 0).collect();
    let message = if bytes.is_empty() {
        CString::new("unknown error").expect("literal without NUL")
    } else {
        CString::new(bytes).expect("NUL bytes were filtered out")
    };
    LAST_ERROR.with(|slot| *slot.borrow_mut() = message);
}

/// # Safety
///
/// `pointer` must be null or point to a valid NUL-terminated C string that
/// stays valid for the returned lifetime.
unsafe fn c_str<'a>(pointer: *const c_char) -> Option<&'a CStr> {
    if pointer.is_null() {
        None
    } else {
        // SAFETY: guaranteed by the caller.
        Some(unsafe { CStr::from_ptr(pointer) })
    }
}

fn backend() -> Result<&'static dyn TranslationBackend, translation_core::TranslationError> {
    if let Some(backend) = BACKEND.get() {
        return Ok(backend.as_ref());
    }
    let selected = select_backend()?;
    // A concurrent caller may have won the race; its backend is equally
    // valid, so a failed set is not an error.
    let _ = BACKEND.set(selected);
    BACKEND
        .get()
        .map(|backend| backend.as_ref())
        .ok_or_else(|| translation_core::TranslationError::BackendUnavailable {
            reason: "backend initialization did not publish a backend".into(),
        })
}

fn select_backend() -> Result<Box<dyn TranslationBackend>, translation_core::TranslationError> {
    Ok(Box::new(TranslatorInterpreterBackend::new()))
}

/// # Safety
///
/// `instruction_set` must be null or a valid NUL-terminated C string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn oem_nb_initialize(
    _runtime_callbacks: *const NativeBridgeRuntimeCallbacks,
    private_dir: *const c_char,
    instruction_set: *const c_char,
) -> bool {
    let Some(instruction_set) = (unsafe { c_str(instruction_set) }) else {
        set_last_error("initialize: null instruction set");
        return false;
    };
    match instruction_set.to_str() {
        Ok("arm64" | "arm64-v8a" | "aarch64") => {}
        Ok(other) => {
            set_last_error(format!("initialize: unsupported instruction set `{other}`"));
            return false;
        }
        Err(_) => {
            set_last_error("initialize: instruction set is not valid UTF-8");
            return false;
        }
    }

    let cache_root = unsafe { c_str(private_dir) }
        .map(|path| path.to_bytes())
        .filter(|bytes| !bytes.is_empty())
        .map(|bytes| PathBuf::from(OsStr::from_bytes(bytes)));

    match backend() {
        Ok(_) => {
            if let Some(cache_root) = cache_root {
                state().cache_root = Some(cache_root);
            }
            true
        }
        Err(error) => {
            set_last_error(format!("initialize: {error}"));
            false
        }
    }
}

/// # Safety
///
/// `libpath` must be null or a valid NUL-terminated C string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn oem_nb_load_library(libpath: *const c_char, _flag: c_int) -> *mut c_void {
    let Some(libpath) = (unsafe { c_str(libpath) }) else {
        set_last_error("loadLibrary: null library path");
        return std::ptr::null_mut();
    };
    let path = Path::new(OsStr::from_bytes(libpath.to_bytes()));
    match LoadedLibrary::load(path) {
        Ok(library) => {
            let handle = NEXT_HANDLE.fetch_add(1, Ordering::Relaxed);
            state().libraries.insert(handle, library);
            handle as *mut c_void
        }
        Err(error) => {
            set_last_error(format!("loadLibrary: {error}"));
            std::ptr::null_mut()
        }
    }
}

fn validate_method_shorty(shorty: &str, len: u32) -> Result<(), String> {
    if shorty.is_empty() {
        return Err("empty method shorty".to_owned());
    }
    if shorty.len() != len as usize {
        return Err(format!(
            "method shorty length {} does not match len {len}",
            shorty.len()
        ));
    }
    let parameters = shorty.len() - 1;
    if parameters > crate::abi_bridge::MAX_MARSHALLED_ARGUMENTS {
        return Err(format!(
            "method shorty declares {parameters} parameters, but the trampoline marshals at most \
             {} (the System V argument registers, carried as X0..=X5); a later argument would \
             reach the guest as zero with no error",
            crate::abi_bridge::MAX_MARSHALLED_ARGUMENTS
        ));
    }
    for (index, character) in shorty.chars().enumerate() {
        let is_return = index == 0;
        match character {
            'L' => {
                return Err(format!(
                    "method shorty type `L` at position {index} is an object reference, a pointer \
                     into the runtime heap; reference and array types cannot be marshalled by this \
                     bridge"
                ));
            }
            '[' => {
                return Err(format!(
                    "method shorty type `[` at position {index} is an array, a pointer into the \
                     runtime heap; reference and array types cannot be marshalled by this bridge"
                ));
            }
            'V' if !is_return => {
                return Err(format!(
                    "method shorty type `V` at position {index} is only allowed as the return type"
                ));
            }
            'F' => {
                return Err(format!(
                    "method shorty type `F` at position {index} is a float, and the trampoline \
                     does not marshal floating-point registers; the argument would reach the guest \
                     as zero"
                ));
            }
            'D' => {
                return Err(format!(
                    "method shorty type `D` at position {index} is a double, and the trampoline \
                     does not marshal floating-point registers; the argument would reach the guest \
                     as zero"
                ));
            }
            'V' | 'Z' | 'B' | 'C' | 'S' | 'I' | 'J' => {}
            other => {
                return Err(format!(
                    "method shorty type `{other}` at position {index} is unsupported; accepted \
                     types are V Z B C S I J"
                ));
            }
        }
    }
    Ok(())
}

/// # Safety
///
/// `name` (and `shorty`, when non-null) must be valid NUL-terminated C
/// strings. `handle` must be a live handle returned by `loadLibrary`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn oem_nb_get_trampoline(
    handle: *mut c_void,
    name: *const c_char,
    shorty: *const c_char,
    len: u32,
) -> *mut c_void {
    if handle.is_null() {
        set_last_error("getTrampoline: null handle");
        return std::ptr::null_mut();
    }
    let Some(name) = (unsafe { c_str(name) }) else {
        set_last_error("getTrampoline: null symbol name");
        return std::ptr::null_mut();
    };
    let Ok(name) = name.to_str() else {
        set_last_error("getTrampoline: symbol name is not valid UTF-8");
        return std::ptr::null_mut();
    };
    let Some(shorty) = (unsafe { c_str(shorty) }) else {
        set_last_error("getTrampoline: null method shorty");
        return std::ptr::null_mut();
    };
    let Ok(shorty) = shorty.to_str() else {
        set_last_error("getTrampoline: method shorty is not valid UTF-8");
        return std::ptr::null_mut();
    };
    if let Err(error) = validate_method_shorty(shorty, len) {
        set_last_error(format!("getTrampoline: {error}"));
        return std::ptr::null_mut();
    }

    let id = handle as usize;
    let mut state = state();
    if let Some(&trampoline) = state.trampolines.get(&(id, name.to_owned())) {
        return trampoline as *mut c_void;
    }

    let (symbol, symbol_offset, elf_digest, cache_root) = {
        let Some(library) = state.libraries.get(&id) else {
            set_last_error(format!("getTrampoline: invalid library handle 0x{id:x}"));
            return std::ptr::null_mut();
        };
        let symbol = match library.symbol(name) {
            Ok(symbol) => symbol,
            Err(error) => {
                set_last_error(format!("getTrampoline: {error}"));
                return std::ptr::null_mut();
            }
        };
        let Some(symbol_offset) = symbol.address.checked_sub(library.base()) else {
            set_last_error("getTrampoline: symbol address is outside the loaded image");
            return std::ptr::null_mut();
        };
        (
            symbol,
            symbol_offset,
            library.elf_digest(),
            cache_root(&state),
        )
    };

    let backend = match backend() {
        Ok(backend) => backend,
        Err(error) => {
            set_last_error(format!("getTrampoline: {error}"));
            return std::ptr::null_mut();
        }
    };
    // Keyed on the entry, not the symbol: a unit is the closure of bodies built
    // from the address it was entered at, and two entries with the same body set
    // still need different bytes (mutual recursion). See `CodeCache::for_unit`.
    let cache = cache_root.map(|root| {
        CodeCache::for_unit(
            root,
            backend.name(),
            symbol_offset,
            TRANSLATOR_CACHE_VERSION,
        )
    });
    // A cache directory another user can write to is refused outright: the
    // payload checksum lives in the entry itself, so a planted entry would pass
    // every check that follows.
    if let Some(cache) = &cache
        && let Err(error) = cache.check_root()
    {
        set_last_error(format!("getTrampoline: {error}"));
        return std::ptr::null_mut();
    }
    // Missing, corrupt, or checksum-mismatched entries are cache misses; the
    // validated bytes are never executed.
    let cached = cache
        .as_ref()
        .and_then(|cache| cache.lookup(elf_digest).unwrap_or_default());
    // The translated path runs through the library's own code map, so a `bl`
    // inside the function resolves into its callee instead of being refused for
    // naming an address outside one function's bytes. A backend that cannot
    // lower the entry from the map (the reference interpreter on a host with no
    // x86_64 translator) keeps the plan path below. That is a capability
    // difference between backends, not a second translation path, and it is
    // never a licence to split leaf functions from callers: which path a
    // function takes is decided by what the backend can lower, never by whether
    // its body happens to contain a call.
    let map = {
        let Some(library) = state.libraries.get(&id) else {
            set_last_error(format!("getTrampoline: invalid library handle 0x{id:x}"));
            return std::ptr::null_mut();
        };
        match translation_core::guest::code_map::code_map_for(library) {
            Ok(map) => map,
            Err(error) => {
                set_last_error(format!("getTrampoline: {error}"));
                return std::ptr::null_mut();
            }
        }
    };
    let runtime = std::sync::Arc::new(translation_core::TranslationRuntime::new(map));
    if let Some(mapped) = &cached
        && runtime.seed(symbol.address, mapped.as_bytes()).is_ok()
    {
        CACHE_HITS.fetch_add(1, Ordering::Relaxed);
    }
    if runtime.translated_bytes(symbol.address).is_none() {
        CACHE_MISSES.fetch_add(1, Ordering::Relaxed);
        if runtime.translates(symbol.address).is_ok() {
            // Written after the first translation, so the next process seeds
            // instead of translating.
            if let Some(cache) = &cache
                && let Some(bytes) = runtime.translated_bytes(symbol.address)
            {
                let _ = cache.insert(elf_digest, &bytes);
            }
        }
    }
    let (executable, execution_plan, map_runtime) =
        if runtime.translated_bytes(symbol.address).is_some() {
            match crate::abi_bridge::create_map_trampoline(runtime, symbol.address) {
                Ok((executable, runtime)) => (executable, None, Some(runtime)),
                Err(error) => {
                    set_last_error(format!("getTrampoline: executable memory: {error}"));
                    return std::ptr::null_mut();
                }
            }
        } else {
            CACHE_MISSES.fetch_add(1, Ordering::Relaxed);
            let code = {
                let Some(library) = state.libraries.get(&id) else {
                    set_last_error(format!("getTrampoline: invalid library handle 0x{id:x}"));
                    return std::ptr::null_mut();
                };
                match library.code_for(&symbol) {
                    Ok(code) => code.to_vec(),
                    Err(error) => {
                        set_last_error(format!("getTrampoline: {error}"));
                        return std::ptr::null_mut();
                    }
                }
            };
            let block = match backend.translate(&TranslationRequest {
                code: &code,
                guest_address: symbol.address,
            }) {
                Ok(block) => block,
                Err(error) => {
                    set_last_error(format!("getTrampoline: {error}"));
                    return std::ptr::null_mut();
                }
            };
            if let Some(plan) = block.execution_plan().cloned() {
                match crate::abi_bridge::create_trampoline(plan) {
                    Ok((executable, plan)) => (executable, Some(plan), None),
                    Err(error) => {
                        set_last_error(format!("getTrampoline: executable memory: {error}"));
                        return std::ptr::null_mut();
                    }
                }
            } else if let Some(code) = block.code() {
                match crate::abi_bridge::create_translated_trampoline(code, symbol.address) {
                    Ok(executable) => {
                        // The cache is an optimization: a write failure must not
                        // prevent executing freshly translated code, and with no
                        // configured directory there is nothing to write to.
                        if let Some(cache) = &cache {
                            let _ = cache.insert(elf_digest, code);
                        }
                        (executable, None, None)
                    }
                    Err(error) => {
                        set_last_error(format!("getTrampoline: executable memory: {error}"));
                        return std::ptr::null_mut();
                    }
                }
            } else {
                set_last_error("getTrampoline: backend returned no executable representation");
                return std::ptr::null_mut();
            }
        };

    let trampoline = executable.as_ptr() as usize;
    state.executable.push(executable);
    if let Some(plan) = execution_plan {
        state.execution_plans.push(plan);
    }
    if let Some(runtime) = map_runtime {
        // The stub holds this runtime's address, so it has to outlive the
        // trampoline; the state keeps it for the process lifetime.
        state.map_runtimes.push(runtime);
    }
    state.trampolines.insert((id, name.to_owned()), trampoline);
    trampoline as *mut c_void
}

/// # Safety
///
/// `libpath` must be null or a valid NUL-terminated C string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn oem_nb_is_supported(libpath: *const c_char) -> bool {
    let Some(libpath) = (unsafe { c_str(libpath) }) else {
        return false;
    };
    crate::elf::is_supported(Path::new(OsStr::from_bytes(libpath.to_bytes())))
}

/// Return runtime environment values requested by the Android runtime.
///
/// This PoC does not expose app environment values and returns `NULL`.
#[unsafe(no_mangle)]
pub extern "C" fn oem_nb_get_app_env(
    _instruction_set: *const c_char,
) -> *const NativeBridgeRuntimeValues {
    // The PoC does not provide app environment values. AOSP explicitly
    // allows NULL here.
    std::ptr::null()
}

/// Report whether this bridge is compatible with the given NativeBridge version.
///
/// The PoC supports versions `1..=SUPPORTED_NATIVE_BRIDGE_VERSION`.
#[unsafe(no_mangle)]
pub extern "C" fn oem_nb_is_compatible_with(bridge_version: u32) -> bool {
    (1..=SUPPORTED_NATIVE_BRIDGE_VERSION).contains(&bridge_version)
}

/// Return a bridge signal handler for `signal`, if any.
///
/// The PoC defers signal handling to the runtime and returns `None`.
#[unsafe(no_mangle)]
pub extern "C" fn oem_nb_get_signal_handler(_signal: c_int) -> Option<NativeBridgeSignalHandlerFn> {
    // The runtime manages signal handling; the bridge asks for no handlers.
    None
}

/// Unload a library handle previously returned by `oem_nb_load_library`.
///
/// Returns `0` on success and `-1` on invalid input/state.
#[unsafe(no_mangle)]
pub extern "C" fn oem_nb_unload_library(handle: *mut c_void) -> c_int {
    if handle.is_null() {
        set_last_error("unloadLibrary: null handle");
        return -1;
    }
    let id = handle as usize;
    let mut state = state();
    if state.libraries.remove(&id).is_none() {
        set_last_error(format!("unloadLibrary: invalid library handle 0x{id:x}"));
        return -1;
    }
    state.trampolines.retain(|(handle, _), _| *handle != id);
    0
}

/// Return the last error message for the current thread.
///
/// The returned pointer is NUL-terminated and remains valid until the next
/// error is recorded on the same thread.
#[unsafe(no_mangle)]
pub extern "C" fn oem_nb_get_error() -> *const c_char {
    LAST_ERROR.with(|slot| slot.borrow().as_ptr())
}

/// Report whether a library path is supported for namespace-aware loading.
///
/// Namespace-aware path loading is not supported by this PoC.
#[unsafe(no_mangle)]
pub extern "C" fn oem_nb_is_path_supported(_library_path: *const c_char) -> bool {
    set_last_error("isPathSupported: namespace-aware path loading is not supported");
    false
}

/// Initialize an anonymous linker namespace.
///
/// Namespace support is not implemented by this PoC.
#[unsafe(no_mangle)]
pub extern "C" fn oem_nb_init_anonymous_namespace(
    _name: *const c_char,
    _directory: *const c_char,
) -> bool {
    set_last_error("initAnonymousNamespace: namespace support is not implemented");
    false
}

/// Create a linker namespace.
///
/// Namespace support is not implemented by this PoC.
#[unsafe(no_mangle)]
pub extern "C" fn oem_nb_create_namespace(
    _name: *const c_char,
    _ld_library_path: *const c_char,
    _default_library_path: *const c_char,
    _kind: u64,
    _permitted_when_isolated_path: *const c_char,
    _parent: *mut NativeBridgeNamespace,
) -> *mut NativeBridgeNamespace {
    set_last_error("createNamespace: namespace support is not implemented");
    std::ptr::null_mut()
}

/// Link two linker namespaces.
///
/// Namespace support is not implemented by this PoC.
#[unsafe(no_mangle)]
pub extern "C" fn oem_nb_link_namespaces(
    _from: *mut NativeBridgeNamespace,
    _to: *mut NativeBridgeNamespace,
    _shared_libs_sonames: *const c_char,
) -> bool {
    set_last_error("linkNamespaces: namespace support is not implemented");
    false
}

/// Load a library with an optional linker namespace.
///
/// When `namespace` is null, this behaves like `oem_nb_load_library`.
///
/// # Safety
///
/// `libpath` must be null or a valid NUL-terminated C string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn oem_nb_load_library_ext(
    libpath: *const c_char,
    flag: c_int,
    namespace: *mut NativeBridgeNamespace,
) -> *mut c_void {
    if namespace.is_null() {
        // SAFETY: the caller guarantees `libpath` is a valid C string.
        return unsafe { oem_nb_load_library(libpath, flag) };
    }
    set_last_error("loadLibraryExt: namespace loading is not supported");
    std::ptr::null_mut()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::abi::{SUPPORTED_NATIVE_BRIDGE_VERSION, native_bridge_itf};
    use std::ffi::OsString;

    #[test]
    fn c_interface_advertises_the_supported_version() {
        // SAFETY: the interface object is initialized once by C and only
        // read here.
        let itf = unsafe { &*native_bridge_itf() };
        assert_eq!(itf.version, SUPPORTED_NATIVE_BRIDGE_VERSION);
        let compatible = itf.is_compatible_with.unwrap();
        // SAFETY: the C initializer points this field at the Rust callback
        // `oem_nb_is_compatible_with`, which takes a u32 and returns bool.
        unsafe {
            assert!(compatible(1));
            assert!(compatible(3));
            assert!(!compatible(4));
            assert!(!compatible(6));
            assert!(!compatible(0));
        }
    }

    #[test]
    fn get_error_is_thread_local_and_nul_terminated() {
        set_last_error("first error");
        // SAFETY: getError returns a pointer to a live thread-local CString.
        let error = unsafe { CStr::from_ptr(oem_nb_get_error()) };
        assert_eq!(error.to_str().unwrap(), "first error");

        std::thread::spawn(|| {
            set_last_error("other thread");
            // SAFETY: same contract as above, on this thread.
            let error = unsafe { CStr::from_ptr(oem_nb_get_error()) };
            assert_eq!(error.to_str().unwrap(), "other thread");
        })
        .join()
        .unwrap();

        // SAFETY: the main thread's buffer was not touched by the other
        // thread.
        let error = unsafe { CStr::from_ptr(oem_nb_get_error()) };
        assert_eq!(error.to_str().unwrap(), "first error");
    }

    #[test]
    fn initialize_is_idempotent_and_rejects_unknown_instruction_sets() {
        let arm64 = CString::new("arm64").unwrap();
        let arm = CString::new("arm").unwrap();
        // SAFETY: the pointers are null or valid NUL-terminated strings that
        // outlive each call.
        unsafe {
            assert!(oem_nb_initialize(
                std::ptr::null(),
                std::ptr::null(),
                arm64.as_ptr()
            ));
            assert!(oem_nb_initialize(
                std::ptr::null(),
                std::ptr::null(),
                arm64.as_ptr()
            ));
            assert!(!oem_nb_initialize(
                std::ptr::null(),
                std::ptr::null(),
                arm.as_ptr()
            ));
            assert!(!oem_nb_initialize(
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null()
            ));
        }
    }

    #[test]
    fn a_configured_cache_directory_wins_over_the_environment() {
        assert_eq!(
            cache_root_from(
                Some(PathBuf::from("/configured")),
                Some(OsString::from("/from-environment"))
            ),
            Some(PathBuf::from("/configured"))
        );
    }

    #[test]
    fn the_environment_names_the_cache_directory_when_none_is_configured() {
        assert_eq!(
            cache_root_from(None, Some(OsString::from("/from-environment"))),
            Some(PathBuf::from("/from-environment"))
        );
    }

    #[test]
    fn no_named_directory_means_no_persistent_cache() {
        // A default under the shared temporary directory would be an artefact
        // another user could write to, and an entry's integrity digest lives in
        // the entry itself, so the bridge never invents one.
        assert_eq!(cache_root_from(None, None), None);
        assert_eq!(cache_root_from(None, Some(OsString::new())), None);
    }

    #[test]
    fn rejects_invalid_handles() {
        assert_eq!(oem_nb_unload_library(std::ptr::null_mut()), -1);
        assert_eq!(oem_nb_unload_library(0xdead as *mut c_void), -1);
        // SAFETY: null pointers are explicitly rejected by the callback.
        assert!(
            unsafe {
                oem_nb_get_trampoline(std::ptr::null_mut(), std::ptr::null(), std::ptr::null(), 0)
            }
            .is_null()
        );
    }
}

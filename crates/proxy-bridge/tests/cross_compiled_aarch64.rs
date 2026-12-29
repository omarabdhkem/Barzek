//! Cross-compiled AArch64 fixtures.
//!
//! When clang plus a multi-target linker are available, the C source in
//! `tests/common` is compiled into a real `aarch64` ELF shared object, loaded
//! through the exported `NativeBridgeItf`, translated by the reference
//! backend, and executed on the host. Without the toolchain the tests skip
//! (see `common::aarch64_fixture`).

mod common;

use std::ffi::CString;
use std::fs;
use std::os::unix::ffi::OsStrExt;

use proxy_bridge::elf::LoadedLibrary;

const EM_AARCH64: u16 = 183;
const ET_DYN: u16 = 3;

#[test]
fn compiled_fixture_is_a_real_aarch64_shared_object() {
    let Some(fixture) = common::aarch64_fixture() else {
        return;
    };
    let bytes = fs::read(&fixture.path).unwrap();
    assert_eq!(&bytes[..4], b"\x7fELF");
    assert_eq!(bytes[4], 2, "ELFCLASS64");
    assert_eq!(bytes[5], 1, "ELFDATA2LSB");
    assert_eq!(u16::from_le_bytes([bytes[16], bytes[17]]), ET_DYN);
    assert_eq!(u16::from_le_bytes([bytes[18], bytes[19]]), EM_AARCH64);

    let library = LoadedLibrary::load(&fixture.path).expect("fixture must load");
    for name in ["add", "sub", "second", "identity", "mul", "div"] {
        let symbol = library.symbol(name).unwrap_or_else(|error| {
            panic!("fixture must export {name}: {error}");
        });
        assert!(symbol.size > 0, "{name} must carry a code size");
    }
}

#[test]
fn native_bridge_loads_translates_and_executes_a_real_clang_aarch64_library() {
    let Some(fixture) = common::aarch64_fixture() else {
        return;
    };
    let itf = common::bridge();
    let path = CString::new(fixture.path.as_os_str().as_bytes()).unwrap();
    let instruction_set = CString::new("arm64").unwrap();
    let shorty = CString::new("JJJ").unwrap();

    let initialize = itf.initialize.expect("initialize is part of v1");
    // SAFETY: null runtime callbacks and private directory are accepted by
    // the bridge, and `instruction_set` is a valid NUL-terminated string.
    assert!(unsafe { initialize(std::ptr::null(), std::ptr::null(), instruction_set.as_ptr()) });

    let is_supported = itf.is_supported.expect("isSupported is part of v1");
    // SAFETY: `path` is a valid NUL-terminated path.
    assert!(unsafe { is_supported(path.as_ptr()) });

    let load_library = itf.load_library.expect("loadLibrary is part of v1");
    // SAFETY: `path` is valid; the flag is ignored by the bridge.
    let handle = unsafe { load_library(path.as_ptr(), 0) };
    assert!(
        !handle.is_null(),
        "loadLibrary failed: {}",
        common::last_error(itf)
    );

    let get_trampoline = itf.get_trampoline.expect("getTrampoline is part of v1");
    let unload_library = itf.unload_library.expect("unloadLibrary is part of v3");

    let cases = [
        ("add", 20, 22, 42),
        ("add", u64::MAX, 1, 0), // wrapping 64-bit addition
        ("sub", 50, 8, 42),
        ("second", 1, 35, 35),
        ("identity", 7, 0, 7),
        ("mul", 6, 7, 42),
        // `div` used to be the symbol this test expected the bridge to refuse:
        // the C is `return a / b`, which compiles to `udiv`, and the engine now
        // lowers it. It is asserted as an ordinary case instead, so that the
        // next instruction this library reaches fails here by name rather than
        // as a regression.
        ("div", 42, 2, 21),
        ("div", 7, 2, 3),
        ("div", 1, 0, 0), // a zero divisor answers zero rather than trapping
    ];
    for (name, left, right, expected) in cases {
        let name_c = CString::new(name).unwrap();
        // SAFETY: the handle came from loadLibrary, and the strings are valid
        // and outlive the call.
        let trampoline = unsafe { get_trampoline(handle, name_c.as_ptr(), shorty.as_ptr(), 3) };
        assert!(
            !trampoline.is_null(),
            "getTrampoline failed: {}",
            common::last_error(itf)
        );

        // SAFETY: the reference backend emits System V ABI code for two u64
        // arguments with the result in RAX, matching this signature. The
        // trampoline is retained by the bridge for the process lifetime.
        let function: extern "C" fn(u64, u64) -> u64 = unsafe { std::mem::transmute(trampoline) };
        assert_eq!(function(left, right), expected, "{name}({left}, {right})");

        // Trampolines are cached per (handle, symbol).
        // SAFETY: same valid arguments as above.
        let again = unsafe { get_trampoline(handle, name_c.as_ptr(), shorty.as_ptr(), 3) };
        assert_eq!(again, trampoline, "{name} must be cached");
    }

    // The refusal path is pinned by the synthetic image in
    // `e2e_native_bridge.rs`, which names an SVE word: this engine targets
    // baseline AArch64, so that word can never become supported and the fixture
    // cannot expire the way a `udiv` fixture did. Nothing in a clang-built
    // baseline library is guaranteed to stay outside the subset, so asserting a
    // refusal here would be an assertion about the decoder's progress rather
    // than about the bridge.

    let missing = CString::new("missing").unwrap();
    // SAFETY: same valid arguments as above.
    assert!(unsafe { get_trampoline(handle, missing.as_ptr(), shorty.as_ptr(), 3) }.is_null());
    let error = common::last_error(itf);
    assert!(error.contains("missing"), "unexpected error: {error}");

    // SAFETY: the handle is owned by the bridge and is unloaded exactly once.
    assert_eq!(unsafe { unload_library(handle) }, 0);
    // SAFETY: unloading the now-stale handle must be rejected, not freed twice.
    assert_eq!(unsafe { unload_library(handle) }, -1);
}

#[test]
fn guest_image_is_read_write_and_never_executable() {
    let Some(fixture) = common::aarch64_fixture() else {
        return;
    };
    let library = LoadedLibrary::load(&fixture.path).unwrap();

    // The image lives in the loader's own buffer on the host; `base()` is the
    // guest window reserved for the object and is not mapped on the host at all.
    // Same property, asked at the address that holds the bytes.
    let permissions = common::mapping_permissions(library.host_image_address() as usize)
        .expect("guest image must be mapped in this process");
    assert!(
        permissions.starts_with("rw"),
        "guest image must be writable data, got {permissions}"
    );
    assert!(
        !permissions.contains('x'),
        "guest image must never be executable, got {permissions}"
    );

    let symbol = library.symbol("add").unwrap();
    let code = library.code_for(&symbol).unwrap();
    assert!(!code.is_empty());
    let first = u32::from_le_bytes(code[..4].try_into().unwrap());
    assert!(
        translation_core::arm64::decode(first, 0).is_ok(),
        "first fixture instruction 0x{first:08x} must decode"
    );
}

//! Shared tooling for the `proxy-bridge` integration tests.
//!
//! The cross-compilation helper is best-effort: when `clang`, an AArch64 code
//! generator, or a usable linker is unavailable, tests skip with a message
//! instead of failing on an environment limitation. Set
//! `OEM_REQUIRE_CROSS_TOOLCHAIN=1` to turn a skip into a failure (CI does this
//! so the real-fixture path cannot silently disappear).

#![allow(dead_code)]

use std::ffi::CStr;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

use proxy_bridge::abi::{NativeBridgeCallbacks, native_bridge_itf};

/// C functions compiled into the AArch64 fixture.
///
/// `add`, `sub`, `second` and `identity` compile to instructions the reference
/// backend supports (`ADD`, `SUB`, `MOV` alias, `RET`). `mul` deliberately
/// falls outside the subset so tests can assert a clean error path. The exact
/// instruction selection is the compiler's, so tests assert behaviour, not
/// encodings.
pub const FIXTURE_SOURCE: &str = r#"
typedef unsigned long u64;

__attribute__((visibility("default"))) u64 add(u64 a, u64 b) { return a + b; }
__attribute__((visibility("default"))) u64 sub(u64 a, u64 b) { return a - b; }
__attribute__((visibility("default"))) u64 second(u64 a, u64 b) { return b; }
__attribute__((visibility("default"))) u64 identity(u64 a) { return a; }
__attribute__((visibility("default"))) u64 mul(u64 a, u64 b) { return a * b; }
"#;

static FIXTURE: OnceLock<Result<CompiledFixture, String>> = OnceLock::new();

/// A real AArch64 shared object produced by clang during the test run.
pub struct CompiledFixture {
    // Kept alive so `path` stays valid for the whole test binary.
    _directory: tempfile::TempDir,
    pub path: PathBuf,
}

/// Compile the fixture once per test binary, or skip when the toolchain is
/// unavailable. `OEM_REQUIRE_CROSS_TOOLCHAIN=1` converts a skip to a panic.
pub fn aarch64_fixture() -> Option<&'static CompiledFixture> {
    match FIXTURE.get_or_init(compile_aarch64_fixture) {
        Ok(fixture) => Some(fixture),
        Err(reason) => {
            if std::env::var_os("OEM_REQUIRE_CROSS_TOOLCHAIN").is_some() {
                panic!("cross-compilation is required but unavailable: {reason}");
            }
            eprintln!("skipping cross-compiled AArch64 fixture test: {reason}");
            None
        }
    }
}

/// The exported `NativeBridgeItf` object.
pub fn bridge() -> &'static NativeBridgeCallbacks {
    // SAFETY: the interface object is initialized by the C initializer at
    // load time, lives for the process lifetime, and is never mutated.
    unsafe { &*native_bridge_itf() }
}

/// Current thread's `getError` text.
pub fn last_error(itf: &NativeBridgeCallbacks) -> String {
    let get_error = itf.get_error.expect("getError is part of the v3 interface");
    // SAFETY: getError returns a pointer to a live thread-local,
    // NUL-terminated C string.
    unsafe { CStr::from_ptr(get_error()) }
        .to_string_lossy()
        .into_owned()
}

/// Permission string (`rw-p`, `r-xp`, ...) of the mapping containing
/// `address`, from `/proc/self/maps`.
#[cfg(target_os = "linux")]
pub fn mapping_permissions(address: usize) -> Option<String> {
    let maps = fs::read_to_string("/proc/self/maps").ok()?;
    for line in maps.lines() {
        let mut fields = line.split_whitespace();
        let range = fields.next()?;
        let permissions = fields.next()?;
        let (start, end) = range.split_once('-')?;
        let start = usize::from_str_radix(start, 16).ok()?;
        let end = usize::from_str_radix(end, 16).ok()?;
        if (start..end).contains(&address) {
            return Some(permissions.to_owned());
        }
    }
    None
}

fn compile_aarch64_fixture() -> Result<CompiledFixture, String> {
    let clang = find_in_path("clang").ok_or_else(|| "clang is not in PATH".to_owned())?;
    let rust_lld = rust_lld_path().ok_or_else(|| "rust-lld was not found".to_owned())?;

    let directory = tempfile::tempdir().map_err(|error| format!("tempdir: {error}"))?;
    let toolchain = directory.path().join("toolchain");
    fs::create_dir(&toolchain).map_err(|error| format!("create tool dir: {error}"))?;
    // clang resolves `-fuse-ld=lld` through PATH; a symlink named `ld.lld`
    // makes the Rust toolchain's multi-target linker available under the
    // name clang expects.
    std::os::unix::fs::symlink(&rust_lld, toolchain.join("ld.lld"))
        .map_err(|error| format!("link rust-lld: {error}"))?;

    let source = directory.path().join("fixture.c");
    fs::write(&source, FIXTURE_SOURCE).map_err(|error| format!("write fixture: {error}"))?;
    let output = directory.path().join("liboem_fixture.so");
    let search_path = match std::env::var_os("PATH") {
        Some(path) => format!("{}:{}", toolchain.display(), path.to_string_lossy()),
        None => toolchain.display().to_string(),
    };

    let result = Command::new(&clang)
        .env("PATH", search_path)
        .args([
            "--target=aarch64-linux-gnu",
            "-O2",
            "-fPIC",
            "-shared",
            "-nostdlib",
            "-fno-stack-protector",
            "-fno-asynchronous-unwind-tables",
            "-fvisibility=hidden",
            "-fuse-ld=lld",
            "-Wl,--hash-style=sysv",
            "-Wl,--build-id=none",
            "-Wl,-soname,liboem_fixture.so",
        ])
        .arg(&source)
        .arg("-o")
        .arg(&output)
        .output()
        .map_err(|error| format!("run clang: {error}"))?;
    if !result.status.success() {
        return Err(format!(
            "clang failed with {}: {}",
            result.status,
            String::from_utf8_lossy(&result.stderr).trim()
        ));
    }

    let bytes = fs::read(&output).map_err(|error| format!("read fixture: {error}"))?;
    if bytes.len() < 64 || &bytes[..4] != b"\x7fELF" {
        return Err("compiled fixture is not an ELF image".to_owned());
    }
    let machine = u16::from_le_bytes([bytes[18], bytes[19]]);
    if machine != 183 {
        return Err(format!(
            "compiled fixture has e_machine {machine}, expected AArch64 (183)"
        ));
    }

    Ok(CompiledFixture {
        _directory: directory,
        path: output,
    })
}

fn find_in_path(program: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|directory| directory.join(program))
        .find(|candidate| is_executable(candidate))
}

fn is_executable(path: &Path) -> bool {
    fs::metadata(path)
        .map(|metadata| metadata.is_file() && metadata.permissions().mode() & 0o111 != 0)
        .unwrap_or(false)
}

fn rust_lld_path() -> Option<PathBuf> {
    let sysroot = Command::new("rustc")
        .args(["--print", "sysroot"])
        .output()
        .ok()?;
    if !sysroot.status.success() {
        return None;
    }
    let sysroot = PathBuf::from(String::from_utf8(sysroot.stdout).ok()?.trim());
    for entry in fs::read_dir(sysroot.join("lib/rustlib")).ok()?.flatten() {
        let candidate = entry.path().join("bin/rust-lld");
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

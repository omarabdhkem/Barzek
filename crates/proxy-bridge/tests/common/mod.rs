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

const SYNTHETIC_FILE_LEN: usize = 0xa00;
const SYNTHETIC_TEXT_OFF: usize = 0x200;
const SYNTHETIC_DYNSYM_OFF: usize = 0x500;
const SYNTHETIC_DYNSTR_OFF: usize = 0x400;
const SYNTHETIC_SHSTRTAB_OFF: usize = 0x700;
const SYNTHETIC_SECTION_HEADERS_OFF: usize = 0x800;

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
__attribute__((visibility("default"))) u64 div(u64 a, u64 b) { return a / b; }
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

/// Build a small synthetic AArch64 shared object containing the supplied
/// exported function bodies.
pub fn synthetic_library(functions: &[(&str, &[u32])]) -> Vec<u8> {
    let mut image = vec![0u8; SYNTHETIC_FILE_LEN];
    image[..4].copy_from_slice(b"\x7fELF");
    image[4] = 2;
    image[5] = 1;
    image[6] = 1;
    put_u16(&mut image, 16, 3); // ET_DYN
    put_u16(&mut image, 18, 183); // EM_AARCH64
    put_u32(&mut image, 20, 1);
    put_u64(&mut image, 32, 64);
    put_u64(&mut image, 40, SYNTHETIC_SECTION_HEADERS_OFF as u64);
    put_u16(&mut image, 52, 64);
    put_u16(&mut image, 54, 56);
    put_u16(&mut image, 56, 1);
    put_u16(&mut image, 58, 64);
    put_u16(&mut image, 60, 5);
    put_u16(&mut image, 62, 4);

    let program = 64;
    put_u32(&mut image, program, 1); // PT_LOAD
    put_u32(&mut image, program + 4, 5);
    put_u64(&mut image, program + 8, 0);
    put_u64(&mut image, program + 16, 0);
    put_u64(&mut image, program + 32, SYNTHETIC_FILE_LEN as u64);
    put_u64(&mut image, program + 40, SYNTHETIC_FILE_LEN as u64);
    put_u64(&mut image, program + 48, 0x1000);

    let mut strings = vec![0];
    let mut symbol_data = Vec::with_capacity((functions.len() + 1) * 24);
    symbol_data.resize(24, 0);
    let mut code = Vec::new();
    for (name, words) in functions {
        let name_offset = strings.len() as u32;
        strings.extend_from_slice(name.as_bytes());
        strings.push(0);
        let value = SYNTHETIC_TEXT_OFF + code.len();
        for word in *words {
            code.extend_from_slice(&word.to_le_bytes());
        }
        let mut symbol = [0u8; 24];
        symbol[..4].copy_from_slice(&name_offset.to_le_bytes());
        symbol[4] = 0x12; // STB_GLOBAL | STT_FUNC
        symbol[6..8].copy_from_slice(&1u16.to_le_bytes());
        symbol[8..16].copy_from_slice(&(value as u64).to_le_bytes());
        symbol[16..24].copy_from_slice(&((words.len() * 4) as u64).to_le_bytes());
        symbol_data.extend_from_slice(&symbol);
    }
    image[SYNTHETIC_TEXT_OFF..SYNTHETIC_TEXT_OFF + code.len()].copy_from_slice(&code);
    image[SYNTHETIC_DYNSTR_OFF..SYNTHETIC_DYNSTR_OFF + strings.len()].copy_from_slice(&strings);
    image[SYNTHETIC_DYNSYM_OFF..SYNTHETIC_DYNSYM_OFF + symbol_data.len()]
        .copy_from_slice(&symbol_data);

    let section_names = b"\0.text\0.dynsym\0.dynstr\0.shstrtab\0";
    image[SYNTHETIC_SHSTRTAB_OFF..SYNTHETIC_SHSTRTAB_OFF + section_names.len()]
        .copy_from_slice(section_names);
    write_section(
        &mut image,
        Section {
            index: 1,
            name: 1,
            kind: 1,
            offset: SYNTHETIC_TEXT_OFF as u64,
            size: code.len() as u64,
            link: 0,
            info: 0,
            alignment: 4,
            entry_size: 0,
        },
    );
    write_section(
        &mut image,
        Section {
            index: 2,
            name: 7,
            kind: 11,
            offset: SYNTHETIC_DYNSYM_OFF as u64,
            size: symbol_data.len() as u64,
            link: 3,
            info: 1,
            alignment: 8,
            entry_size: 24,
        },
    );
    write_section(
        &mut image,
        Section {
            index: 3,
            name: 15,
            kind: 3,
            offset: SYNTHETIC_DYNSTR_OFF as u64,
            size: strings.len() as u64,
            link: 0,
            info: 0,
            alignment: 1,
            entry_size: 0,
        },
    );
    write_section(
        &mut image,
        Section {
            index: 4,
            name: 23,
            kind: 3,
            offset: SYNTHETIC_SHSTRTAB_OFF as u64,
            size: section_names.len() as u64,
            link: 0,
            info: 0,
            alignment: 1,
            entry_size: 0,
        },
    );
    image
}

struct Section {
    index: usize,
    name: u32,
    kind: u32,
    offset: u64,
    size: u64,
    link: u32,
    info: u32,
    alignment: u64,
    entry_size: u64,
}

fn write_section(image: &mut [u8], section: Section) {
    let Section {
        index,
        name,
        kind,
        offset,
        size,
        link,
        info,
        alignment,
        entry_size,
    } = section;
    let base = SYNTHETIC_SECTION_HEADERS_OFF + index * 64;
    put_u32(image, base, name);
    put_u32(image, base + 4, kind);
    put_u64(image, base + 16, offset);
    put_u64(image, base + 24, offset);
    put_u64(image, base + 32, size);
    put_u32(image, base + 40, link);
    put_u32(image, base + 44, info);
    put_u64(image, base + 48, alignment);
    put_u64(image, base + 56, entry_size);
}

fn put_u16(image: &mut [u8], offset: usize, value: u16) {
    image[offset..offset + 2].copy_from_slice(&value.to_le_bytes());
}

fn put_u32(image: &mut [u8], offset: usize, value: u32) {
    image[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
}

fn put_u64(image: &mut [u8], offset: usize, value: u64) {
    image[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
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

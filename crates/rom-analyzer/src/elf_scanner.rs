use std::{collections::HashSet, error::Error, path::Path};

use goblin::{Object, elf::header};
use serde::{Deserialize, Serialize};

/// OEM HAL prefixes that require vendor-specific HAL handling.
pub const OEM_HAL_PREFIXES: [&str; 3] = ["vendor.xiaomi.", "vendor.oplus.", "vendor.samsung."];

/// Vendor-specific shared-library prefixes tracked by the bridge planner.
pub const VENDOR_LIBRARY_PREFIXES: [&str; 3] = ["libmiui", "liboplus", "libsamsung"];

/// Metadata extracted from one ELF executable, shared object, or APK native library.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ElfInfo {
    pub path: String,
    pub architecture: String,
    pub dependencies: Vec<String>,
    pub vendor_libraries: Vec<String>,
    pub missing_oem_hals: Vec<String>,
}

/// Scan an in-memory ELF file and classify its architecture and dependencies.
///
/// Returns `Ok(None)` when the bytes are not an ELF object.
pub fn scan_elf(
    path: &str,
    bytes: &[u8],
    available: &HashSet<String>,
) -> Result<Option<ElfInfo>, Box<dyn Error>> {
    let Object::Elf(elf) = Object::parse(bytes)? else {
        return Ok(None);
    };

    let dependencies: Vec<String> = elf
        .libraries
        .iter()
        .map(|name| (*name).to_owned())
        .collect();
    let missing_oem_hals = find_missing_oem_hals(&dependencies, available);

    let mut vendor_libraries: Vec<String> = Vec::new();
    if let Some(file_name) = Path::new(path).file_name().and_then(|name| name.to_str()) {
        if is_vendor_library(file_name) {
            push_unique(&mut vendor_libraries, file_name.to_owned());
        }
    }
    for dependency in &dependencies {
        if is_vendor_library(dependency) {
            push_unique(&mut vendor_libraries, dependency.clone());
        }
    }

    Ok(Some(ElfInfo {
        path: path.to_owned(),
        architecture: architecture_for_machine(elf.header.e_machine).to_owned(),
        dependencies,
        vendor_libraries,
        missing_oem_hals,
    }))
}

/// Map an ELF `e_machine` value to the canonical analyzer architecture name.
pub fn architecture_for_machine(machine: u16) -> &'static str {
    match machine {
        header::EM_AARCH64 => "aarch64",
        header::EM_ARM => "arm",
        header::EM_X86_64 => "x86_64",
        header::EM_386 => "x86",
        _ => "unknown",
    }
}

/// Return OEM HAL dependencies that are not present in the scanned file set.
pub fn find_missing_oem_hals(dependencies: &[String], available: &HashSet<String>) -> Vec<String> {
    dependencies
        .iter()
        .filter(|dependency| is_oem_hal(dependency) && !available.contains(dependency.as_str()))
        .cloned()
        .collect()
}

/// Return true for Xiaomi/OPPO/Samsung vendor HAL libraries.
pub fn is_oem_hal(name: &str) -> bool {
    let file_name = name.rsplit('/').next().unwrap_or(name);
    let candidate = file_name.strip_prefix("lib").unwrap_or(file_name);
    OEM_HAL_PREFIXES
        .iter()
        .any(|prefix| candidate.starts_with(prefix))
}

/// Return true for vendor libraries such as `libmiui*`, `liboplus*`, and `libsamsung*`.
pub fn is_vendor_library(name: &str) -> bool {
    let file_name = name.rsplit('/').next().unwrap_or(name);
    let lower = file_name.to_ascii_lowercase();
    VENDOR_LIBRARY_PREFIXES
        .iter()
        .any(|prefix| lower.starts_with(prefix))
}

fn push_unique(values: &mut Vec<String>, value: String) {
    if !values.contains(&value) {
        values.push(value);
    }
}

#[cfg(test)]
mod tests {
    use super::{architecture_for_machine, find_missing_oem_hals, is_oem_hal, is_vendor_library};
    use goblin::elf::header;
    use std::collections::HashSet;

    #[test]
    fn recognizes_supported_oem_hal_names() {
        assert!(is_oem_hal("vendor.xiaomi.hardware.foo.so"));
        assert!(is_oem_hal("libvendor.oplus.hardware.foo.so"));
        assert!(is_oem_hal("vendor.samsung.hardware.foo.so"));
        assert!(is_oem_hal("/system/lib64/vendor.xiaomi.hardware.foo.so"));
        assert!(!is_oem_hal("libandroid.so"));
    }

    #[test]
    fn recognizes_vendor_specific_library_prefixes() {
        assert!(is_vendor_library("libmiui_camera.so"));
        assert!(is_vendor_library("/vendor/lib64/liboplus_charging.so"));
        assert!(is_vendor_library("libsamsung_health.so"));
        assert!(!is_vendor_library("libcamera2ndk.so"));
    }

    #[test]
    fn reports_only_unavailable_oem_dependencies() {
        let dependencies = vec![
            "vendor.xiaomi.hardware.camera.so".to_owned(),
            "vendor.oplus.hardware.charging.so".to_owned(),
            "libc.so".to_owned(),
        ];
        let available = HashSet::from(["vendor.oplus.hardware.charging.so".to_owned()]);

        assert_eq!(
            find_missing_oem_hals(&dependencies, &available),
            ["vendor.xiaomi.hardware.camera.so"]
        );
    }

    #[test]
    fn maps_elf_machine_values_to_architecture_names() {
        assert_eq!(architecture_for_machine(header::EM_AARCH64), "aarch64");
        assert_eq!(architecture_for_machine(header::EM_ARM), "arm");
        assert_eq!(architecture_for_machine(header::EM_X86_64), "x86_64");
        assert_eq!(architecture_for_machine(0), "unknown");
    }
}

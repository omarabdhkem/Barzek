use std::{
    fs::{self, File},
    io::Write,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

use goblin::elf::header;
use rom_analyzer::{ScanOptions, report::write_reports, scan_paths, scan_paths_with_options};
use serde_json::Value;

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

fn unique_temp(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!(
        "rom-analyzer-integration-{name}-{}-{}",
        std::process::id(),
        TEMP_COUNTER.fetch_add(1, Ordering::Relaxed)
    ))
}

fn build_minimal_elf(machine: u16, soname: &str, needed: &[&str]) -> Vec<u8> {
    let mut dynstr = vec![0_u8];
    let soname_offset = dynstr.len() as u32;
    dynstr.extend_from_slice(soname.as_bytes());
    dynstr.push(0);

    let mut needed_offsets = Vec::new();
    for library in needed {
        needed_offsets.push(dynstr.len() as u32);
        dynstr.extend_from_slice(library.as_bytes());
        dynstr.push(0);
    }
    while dynstr.len() % 8 != 0 {
        dynstr.push(0);
    }

    // One null symbol plus one empty symbol keeps .dynsym structurally valid.
    let dynsym = vec![0_u8; 24 * 2];

    let ehsize: u64 = 64;
    let phentsize: u64 = 56;
    let phnum: u64 = 2;
    let phoff = ehsize;
    let shentsize: u64 = 64;
    let shnum: u64 = 5;
    let shoff = phoff + phentsize * phnum;
    let payload_offset = shoff + shentsize * shnum;

    let dynsym_offset = payload_offset;
    let dynstr_offset = dynsym_offset + dynsym.len() as u64;
    let dynamic_offset = dynstr_offset + dynstr.len() as u64;

    let mut dynamic = Vec::new();
    let mut push_entry = |tag: u64, value: u64| {
        dynamic.extend_from_slice(&tag.to_le_bytes());
        dynamic.extend_from_slice(&value.to_le_bytes());
    };
    push_entry(14, u64::from(soname_offset)); // DT_SONAME
    for offset in needed_offsets {
        push_entry(1, u64::from(offset)); // DT_NEEDED
    }
    push_entry(5, dynstr_offset); // DT_STRTAB
    push_entry(6, dynsym_offset); // DT_SYMTAB
    push_entry(10, dynstr.len() as u64); // DT_STRSZ
    push_entry(11, 24); // DT_SYMENT
    push_entry(0, 0); // DT_NULL

    let shstrtab = b"\0.dynsym\0.dynstr\0.dynamic\0.shstrtab\0";
    let shstrtab_offset = dynamic_offset + dynamic.len() as u64;
    let total_size = shstrtab_offset + shstrtab.len() as u64;

    let mut bytes = Vec::new();
    // ELF64 header
    bytes.extend_from_slice(&[0x7f, b'E', b'L', b'F', 2, 1, 1, 0]);
    bytes.extend_from_slice(&[0; 8]);
    bytes.extend_from_slice(&3_u16.to_le_bytes()); // ET_DYN
    bytes.extend_from_slice(&machine.to_le_bytes());
    bytes.extend_from_slice(&1_u32.to_le_bytes()); // e_version
    bytes.extend_from_slice(&0_u64.to_le_bytes()); // e_entry
    bytes.extend_from_slice(&phoff.to_le_bytes());
    bytes.extend_from_slice(&shoff.to_le_bytes());
    bytes.extend_from_slice(&0_u32.to_le_bytes()); // e_flags
    bytes.extend_from_slice(&(ehsize as u16).to_le_bytes());
    bytes.extend_from_slice(&(phentsize as u16).to_le_bytes());
    bytes.extend_from_slice(&(phnum as u16).to_le_bytes());
    bytes.extend_from_slice(&(shentsize as u16).to_le_bytes());
    bytes.extend_from_slice(&(shnum as u16).to_le_bytes());
    bytes.extend_from_slice(&4_u16.to_le_bytes()); // e_shstrndx

    // Program header 1: PT_LOAD covering the whole file at virtual address 0.
    bytes.extend_from_slice(&1_u32.to_le_bytes());
    bytes.extend_from_slice(&7_u32.to_le_bytes()); // PF_R|PF_W|PF_X
    bytes.extend_from_slice(&0_u64.to_le_bytes());
    bytes.extend_from_slice(&0_u64.to_le_bytes());
    bytes.extend_from_slice(&0_u64.to_le_bytes());
    bytes.extend_from_slice(&total_size.to_le_bytes());
    bytes.extend_from_slice(&total_size.to_le_bytes());
    bytes.extend_from_slice(&0x1000_u64.to_le_bytes());

    // Program header 2: PT_DYNAMIC
    bytes.extend_from_slice(&2_u32.to_le_bytes());
    bytes.extend_from_slice(&6_u32.to_le_bytes()); // PF_R|PF_W
    bytes.extend_from_slice(&dynamic_offset.to_le_bytes());
    bytes.extend_from_slice(&dynamic_offset.to_le_bytes());
    bytes.extend_from_slice(&dynamic_offset.to_le_bytes());
    bytes.extend_from_slice(&(dynamic.len() as u64).to_le_bytes());
    bytes.extend_from_slice(&(dynamic.len() as u64).to_le_bytes());
    bytes.extend_from_slice(&8_u64.to_le_bytes());

    // Section 0: undef
    bytes.extend_from_slice(&[0_u8; 64]);

    // Section 1: .dynsym
    let mut section = [0_u8; 64];
    section[0..4].copy_from_slice(&1_u32.to_le_bytes());
    section[4..8].copy_from_slice(&11_u32.to_le_bytes()); // SHT_DYNSYM
    section[8..16].copy_from_slice(&2_u64.to_le_bytes());
    section[16..24].copy_from_slice(&dynsym_offset.to_le_bytes());
    section[24..32].copy_from_slice(&dynsym_offset.to_le_bytes());
    section[32..40].copy_from_slice(&(dynsym.len() as u64).to_le_bytes());
    section[40..44].copy_from_slice(&2_u32.to_le_bytes());
    section[44..48].copy_from_slice(&1_u32.to_le_bytes());
    section[48..56].copy_from_slice(&8_u64.to_le_bytes());
    section[56..64].copy_from_slice(&24_u64.to_le_bytes());
    bytes.extend_from_slice(&section);

    // Section 2: .dynstr
    let mut section = [0_u8; 64];
    section[0..4].copy_from_slice(&9_u32.to_le_bytes());
    section[4..8].copy_from_slice(&3_u32.to_le_bytes()); // SHT_STRTAB
    section[8..16].copy_from_slice(&2_u64.to_le_bytes());
    section[16..24].copy_from_slice(&dynstr_offset.to_le_bytes());
    section[24..32].copy_from_slice(&dynstr_offset.to_le_bytes());
    section[32..40].copy_from_slice(&(dynstr.len() as u64).to_le_bytes());
    section[48..56].copy_from_slice(&1_u64.to_le_bytes());
    bytes.extend_from_slice(&section);

    // Section 3: .dynamic
    let mut section = [0_u8; 64];
    section[0..4].copy_from_slice(&17_u32.to_le_bytes());
    section[4..8].copy_from_slice(&6_u32.to_le_bytes()); // SHT_DYNAMIC
    section[8..16].copy_from_slice(&3_u64.to_le_bytes());
    section[16..24].copy_from_slice(&dynamic_offset.to_le_bytes());
    section[24..32].copy_from_slice(&dynamic_offset.to_le_bytes());
    section[32..40].copy_from_slice(&(dynamic.len() as u64).to_le_bytes());
    section[40..44].copy_from_slice(&2_u32.to_le_bytes());
    section[48..56].copy_from_slice(&8_u64.to_le_bytes());
    section[56..64].copy_from_slice(&16_u64.to_le_bytes());
    bytes.extend_from_slice(&section);

    // Section 4: .shstrtab
    let mut section = [0_u8; 64];
    section[0..4].copy_from_slice(&26_u32.to_le_bytes());
    section[4..8].copy_from_slice(&3_u32.to_le_bytes());
    section[16..24].copy_from_slice(&shstrtab_offset.to_le_bytes());
    section[24..32].copy_from_slice(&shstrtab_offset.to_le_bytes());
    section[32..40].copy_from_slice(&(shstrtab.len() as u64).to_le_bytes());
    section[48..56].copy_from_slice(&1_u64.to_le_bytes());
    bytes.extend_from_slice(&section);

    assert_eq!(bytes.len() as u64, payload_offset);
    bytes.extend_from_slice(&dynsym);
    bytes.extend_from_slice(&dynstr);
    bytes.extend_from_slice(&dynamic);
    bytes.extend_from_slice(shstrtab);
    bytes
}

fn write_file(path: &Path, bytes: &[u8]) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(path, bytes).unwrap();
}

fn write_apk(path: &Path, include_native_lib: bool) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    let file = File::create(path).unwrap();
    let mut archive = zip::ZipWriter::new(file);
    let options = zip::write::SimpleFileOptions::default();
    archive.start_file("AndroidManifest.xml", options).unwrap();
    archive.write_all(b"binary-manifest").unwrap();
    archive.start_file("classes.dex", options).unwrap();
    archive.write_all(b"dex").unwrap();
    if include_native_lib {
        archive
            .start_file("lib/arm64-v8a/libcamera.so", options)
            .unwrap();
        archive
            .write_all(&build_minimal_elf(
                header::EM_AARCH64,
                "libcamera.so",
                &["libc.so", "libmiui_camera.so"],
            ))
            .unwrap();
    }
    archive.finish().unwrap();
}

fn build_fake_rom(root: &Path) {
    // Host-compatible x86_64 executable.
    write_file(
        &root.join("system/bin/app_process64"),
        &build_minimal_elf(header::EM_X86_64, "app_process64", &["libc.so"]),
    );

    // ARM64 vendor library tracked via libmiui* prefix.
    write_file(
        &root.join("vendor/lib64/libmiui_camera.so"),
        &build_minimal_elf(header::EM_AARCH64, "libmiui_camera.so", &["libc.so"]),
    );

    // ARM native library to verify `arm` architecture classification.
    write_file(
        &root.join("vendor/lib/libarm_helper.so"),
        &build_minimal_elf(header::EM_ARM, "libarm_helper.so", &["libc.so"]),
    );

    // ARM64 binary referencing a missing Xiaomi OEM HAL dependency.
    write_file(
        &root.join("vendor/lib64/libbridge_client.so"),
        &build_minimal_elf(
            header::EM_AARCH64,
            "libbridge_client.so",
            &["libc.so", "vendor.xiaomi.hardware.camera.so"],
        ),
    );

    // Present OPPO HAL library should not be reported as missing.
    write_file(
        &root.join("vendor/lib64/vendor.oplus.hardware.charging.so"),
        &build_minimal_elf(
            header::EM_AARCH64,
            "vendor.oplus.hardware.charging.so",
            &["libc.so"],
        ),
    );

    // Pure Java/DEX APK and APK with arm64 native library.
    write_apk(&root.join("app/SystemUI/SystemUI.apk"), false);
    write_apk(&root.join("priv-app/Camera/Camera.apk"), true);

    // HAL descriptors for all supported vendors.
    write_file(
        &root.join("vendor/etc/vintf/manifest.xml"),
        br#"<manifest version="1.0">
  <hal format="aidl">
    <name>vendor.xiaomi.hardware.camera@1.0</name>
    <fqname>vendor.xiaomi.hardware.camera@1.0::ICamera/default</fqname>
  </hal>
</manifest>"#,
    );
    write_file(
        &root.join("vendor/etc/vintf/compatibility_matrix.xml"),
        br#"<compatibility-matrix version="1.0">
  <hal format="aidl">
    <name>vendor.samsung.hardware.health@1.0</name>
  </hal>
</compatibility-matrix>"#,
    );
    write_file(
        &root.join("vendor/etc/init/hw/init.vendor.rc"),
        br#"service vendor.oplus.hardware.charging /vendor/bin/hw/vendor.oplus.hardware.charging
    class hal
    user system
"#,
    );
}

#[test]
fn generates_accurate_json_and_markdown_reports_for_fake_oem_rom() {
    let root = unique_temp("rom");
    let output = unique_temp("out");
    let extracted = unique_temp("extracted");
    let _ = fs::remove_dir_all(&root);
    let _ = fs::remove_dir_all(&output);
    let _ = fs::remove_dir_all(&extracted);

    build_fake_rom(&root);

    let report = scan_paths_with_options(
        std::slice::from_ref(&root),
        &ScanOptions {
            extract_oem_hals_to: Some(extracted.clone()),
        },
    )
    .unwrap();

    let paths = write_reports(&report.bridge_plan, &output).unwrap();
    assert!(paths.json.exists());
    assert!(paths.markdown.exists());

    let json: Value = serde_json::from_str(&fs::read_to_string(&paths.json).unwrap()).unwrap();
    assert_eq!(json["schema_version"], 1);

    let files = json["files"].as_array().unwrap();
    let find_file = |suffix: &str| {
        files
            .iter()
            .find(|file| file["path"].as_str().unwrap().ends_with(suffix))
            .unwrap_or_else(|| panic!("missing report entry for {suffix}"))
    };

    let app_process = find_file("system/bin/app_process64");
    assert_eq!(app_process["classification"], "DIRECT_PORT");
    assert_eq!(app_process["architecture"], "x86_64");

    let miui = find_file("vendor/lib64/libmiui_camera.so");
    assert_eq!(miui["classification"], "TRANSLATE_ARM64");
    assert_eq!(miui["architecture"], "aarch64");
    assert!(
        miui["vendor_libraries"]
            .as_array()
            .unwrap()
            .iter()
            .any(|value| value == "libmiui_camera.so")
    );

    let arm = find_file("vendor/lib/libarm_helper.so");
    assert_eq!(arm["classification"], "TRANSLATE_ARM64");
    assert_eq!(arm["architecture"], "arm");

    let proxy = find_file("vendor/lib64/libbridge_client.so");
    assert_eq!(proxy["classification"], "PROXY_REQUIRED");
    assert!(
        proxy["missing_oem_hals"]
            .as_array()
            .unwrap()
            .iter()
            .any(|value| value == "vendor.xiaomi.hardware.camera.so")
    );

    let pure_apk = find_file("app/SystemUI/SystemUI.apk");
    assert_eq!(pure_apk["classification"], "DIRECT_PORT");
    assert_eq!(pure_apk["is_pure_java_dex"], true);
    assert_eq!(pure_apk["has_arm64_native_libs"], false);

    let camera_apk = find_file("priv-app/Camera/Camera.apk");
    assert_eq!(camera_apk["classification"], "TRANSLATE_ARM64");
    assert_eq!(camera_apk["has_arm64_native_libs"], true);
    assert!(
        camera_apk["native_libraries"]
            .as_array()
            .unwrap()
            .iter()
            .any(|value| value == "lib/arm64-v8a/libcamera.so")
    );

    let manifest = find_file("vendor/etc/vintf/manifest.xml");
    assert_eq!(manifest["classification"], "MOCK_HAL_NEEDED");
    let matrix = find_file("vendor/etc/vintf/compatibility_matrix.xml");
    assert_eq!(matrix["classification"], "MOCK_HAL_NEEDED");
    let rc = find_file("vendor/etc/init/hw/init.vendor.rc");
    assert_eq!(rc["classification"], "MOCK_HAL_NEEDED");

    let services: Vec<&str> = json["hal_services"]
        .as_array()
        .unwrap()
        .iter()
        .map(|service| service["name"].as_str().unwrap())
        .collect();
    assert!(services.contains(&"vendor.xiaomi.hardware.camera@1.0"));
    assert!(services.contains(&"vendor.samsung.hardware.health@1.0"));
    assert!(services.contains(&"vendor.oplus.hardware.charging"));

    assert!(
        json["summary"]["direct_port"].as_u64().unwrap() >= 2,
        "expected at least two DIRECT_PORT entries"
    );
    assert!(
        json["summary"]["translate_arm64"].as_u64().unwrap() >= 3,
        "expected at least three TRANSLATE_ARM64 entries"
    );
    assert!(
        json["summary"]["proxy_required"].as_u64().unwrap() >= 1,
        "expected at least one PROXY_REQUIRED entry"
    );
    assert!(
        json["summary"]["mock_hal_needed"].as_u64().unwrap() >= 3,
        "expected at least three MOCK_HAL_NEEDED entries"
    );

    // Existing OEM HAL extraction option still works.
    assert!(extracted.join("vendor.oplus.hardware.charging.so").exists());
    assert!(report.extracted_oem_hals.iter().any(|item| {
        item.destination
            .ends_with("vendor.oplus.hardware.charging.so")
    }));

    // Legacy API also sees ELF binaries including APK native libraries.
    let analyses = scan_paths(std::slice::from_ref(&root)).unwrap();
    assert!(analyses.iter().any(|analysis| {
        analysis
            .path
            .ends_with("Camera.apk!/lib/arm64-v8a/libcamera.so")
    }));

    let markdown = fs::read_to_string(&paths.markdown).unwrap();
    for expected in [
        "# Android OEM Bridge Report",
        "`DIRECT_PORT`",
        "`TRANSLATE_ARM64`",
        "`PROXY_REQUIRED`",
        "`MOCK_HAL_NEEDED`",
        "vendor.xiaomi.hardware.camera@1.0",
        "libmiui_camera.so",
        "SystemUI.apk",
    ] {
        assert!(
            markdown.contains(expected),
            "markdown report is missing {expected}"
        );
    }

    let _ = fs::remove_dir_all(&root);
    let _ = fs::remove_dir_all(&output);
    let _ = fs::remove_dir_all(&extracted);
}

#[test]
fn cli_writes_reports_to_requested_output_directory() {
    let root = unique_temp("cli-rom");
    let output = unique_temp("cli-out");
    let _ = fs::remove_dir_all(&root);
    let _ = fs::remove_dir_all(&output);
    build_fake_rom(&root);

    let status = std::process::Command::new(env!("CARGO_BIN_EXE_rom-analyzer"))
        .arg("--output-dir")
        .arg(&output)
        .arg(&root)
        .status()
        .unwrap();

    assert!(status.success(), "rom-analyzer CLI exited with failure");
    assert!(output.join("bridge-plan.json").exists());
    assert!(output.join("BRIDGE_REPORT.md").exists());

    let json: Value =
        serde_json::from_str(&fs::read_to_string(output.join("bridge-plan.json")).unwrap())
            .unwrap();
    assert!(json["files"].as_array().unwrap().len() >= 8);

    let _ = fs::remove_dir_all(&root);
    let _ = fs::remove_dir_all(&output);
}

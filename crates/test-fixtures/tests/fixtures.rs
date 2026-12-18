use std::{
    collections::HashSet,
    fs::{self, File},
    io::Read,
    path::{Path, PathBuf},
    process::Command,
    sync::atomic::{AtomicU64, Ordering},
};

use goblin::{Object, elf::header};
use test_fixtures::{Oem, generate_mock_rom};
use zip::ZipArchive;

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(label: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "test-fixtures-{label}-{}-{}",
            std::process::id(),
            TEMP_COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("create temp dir");
        Self { path }
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

struct OemExpectation {
    oem: Oem,
    brand: &'static str,
    binary: &'static str,
    library: &'static str,
    apk: &'static str,
    package: &'static str,
    manifest_hal: &'static str,
    init_service: &'static str,
}

const EXPECTATIONS: [OemExpectation; 3] = [
    OemExpectation {
        oem: Oem::HyperOs,
        brand: "Xiaomi",
        binary: "bin/hw/vendor.xiaomi.hardware.display@1.0-service",
        library: "lib64/libmiui_blur.so",
        apk: "priv-app/MiuiSystemUI.apk",
        package: "com.android.systemui",
        manifest_hal: "vendor.xiaomi.hardware.display@1.0",
        init_service: "service vendor.xiaomi.hardware.camera",
    },
    OemExpectation {
        oem: Oem::OxygenOs,
        brand: "OnePlus",
        binary: "bin/hw/vendor.oplus.hardware.charging@1.0-service",
        library: "lib64/liboplus_ui.so",
        apk: "priv-app/OplusLauncher.apk",
        package: "com.android.launcher",
        manifest_hal: "vendor.oplus.hardware.charging@1.0",
        init_service: "service vendor.oplus.hardware.display",
    },
    OemExpectation {
        oem: Oem::OneUi,
        brand: "samsung",
        binary: "bin/hw/vendor.samsung.hardware.health@1.0-service",
        library: "lib64/libsamsung_sysui.so",
        apk: "priv-app/OneUiHome.apk",
        package: "com.sec.android.app.launcher",
        manifest_hal: "vendor.samsung.hardware.health@1.0",
        init_service: "service vendor.samsung.hardware.camera",
    },
];

#[test]
fn generates_realistic_arm64_rom_for_each_oem() {
    for expectation in EXPECTATIONS {
        let temp = TempDir::new(expectation.oem.as_str());
        let generated = generate_mock_rom(expectation.oem, &temp.path).unwrap();

        assert_eq!(generated.oem, expectation.oem);
        assert_eq!(generated.root, temp.path);
        for expected in [
            expectation.binary,
            expectation.library,
            expectation.apk,
            "build.prop",
            "etc/vintf/manifest.xml",
        ] {
            assert!(
                temp.path.join(expected).is_file(),
                "{} is missing {expected}",
                expectation.oem.as_str()
            );
        }
        let rc_files: Vec<_> = generated
            .files
            .iter()
            .filter(|path| path.extension().and_then(|ext| ext.to_str()) == Some("rc"))
            .collect();
        assert!(
            !rc_files.is_empty(),
            "{} generated no init rc files",
            expectation.oem.as_str()
        );

        let build_prop = fs::read_to_string(temp.path.join("build.prop")).unwrap();
        assert!(build_prop.contains(&format!("ro.product.brand={}", expectation.brand)));
        assert!(build_prop.contains("ro.product.cpu.abi=arm64-v8a"));

        let manifest = fs::read_to_string(temp.path.join("etc/vintf/manifest.xml")).unwrap();
        assert!(manifest.contains("<manifest"));
        assert!(manifest.contains(expectation.manifest_hal));

        let rc_contents: Vec<String> = rc_files
            .iter()
            .map(|path| fs::read_to_string(path).unwrap())
            .collect();
        assert!(
            rc_contents
                .iter()
                .any(|contents| contents.contains(expectation.init_service)),
            "{} init files missing {}",
            expectation.oem.as_str(),
            expectation.init_service
        );

        for relative in [expectation.binary, expectation.library] {
            assert_aarch64_elf(&temp.path.join(relative));
        }

        let apk_path = temp.path.join(expectation.apk);
        let mut archive = ZipArchive::new(File::open(&apk_path).unwrap()).unwrap();
        let entry_names: HashSet<String> = (0..archive.len())
            .map(|index| {
                archive
                    .by_index(index)
                    .unwrap()
                    .name()
                    .unwrap()
                    .into_owned()
            })
            .collect();
        for required in [
            "AndroidManifest.xml",
            "classes.dex",
            "lib/arm64-v8a/libnative_ui.so",
        ] {
            assert!(
                entry_names.contains(required),
                "{} APK is missing {required}",
                expectation.oem.as_str()
            );
        }

        let manifest_bytes = read_zip_entry(&mut archive, "AndroidManifest.xml");
        let manifest_bytes = String::from_utf8(manifest_bytes).unwrap();
        assert!(manifest_bytes.contains(expectation.package));

        let dex = read_zip_entry(&mut archive, "classes.dex");
        assert!(dex.starts_with(b"dex\n"));

        let native_bytes = read_zip_entry(&mut archive, "lib/arm64-v8a/libnative_ui.so");
        assert_aarch64_elf_bytes(&native_bytes);
    }
}

#[test]
fn cli_generates_requested_oem_tree() {
    let temp = TempDir::new("cli");
    let output = temp.path.join("rom");

    let status = Command::new(env!("CARGO_BIN_EXE_gen-mock-rom"))
        .arg("--oem")
        .arg("hyperos")
        .arg("--out-dir")
        .arg(&output)
        .status()
        .unwrap();

    assert!(status.success());
    assert!(output.join("build.prop").is_file());
    assert!(
        output
            .join("bin/hw/vendor.xiaomi.hardware.display@1.0-service")
            .is_file()
    );
    assert!(output.join("lib64/libmiui_blur.so").is_file());
    assert!(output.join("priv-app/MiuiSystemUI.apk").is_file());
    assert!(output.join("etc/vintf/manifest.xml").is_file());
}

fn read_zip_entry(archive: &mut ZipArchive<File>, name: &str) -> Vec<u8> {
    let mut entry = archive.by_name(name).unwrap();
    let mut bytes = Vec::new();
    entry.read_to_end(&mut bytes).unwrap();
    bytes
}

fn assert_aarch64_elf(path: &Path) {
    let bytes = fs::read(path).unwrap_or_else(|error| {
        panic!("failed to read {}: {error}", path.display());
    });
    assert_aarch64_elf_bytes(&bytes);
}

fn assert_aarch64_elf_bytes(bytes: &[u8]) {
    let Object::Elf(elf) = Object::parse(bytes).expect("parse ELF") else {
        panic!("fixture was not parsed as an ELF object");
    };
    assert_eq!(elf.header.e_machine, header::EM_AARCH64);
    assert!(!elf.libraries.is_empty());
}

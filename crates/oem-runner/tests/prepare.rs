//! Integration tests for the `oem-runner prepare` CLI and library API.

use std::fs;
use std::path::Path;

use tempfile::TempDir;

fn touch(path: &Path) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::File::create(path).unwrap();
}

fn sample_rom(dir: &TempDir) {
    let system = dir.path().join("system");
    fs::create_dir_all(&system).unwrap();
    fs::write(
        system.join("build.prop"),
        "# vendor build.prop\nro.build.id=XYZ\nro.product.cpu.abi=arm64\nro.product.model=Pixel\n",
    )
    .unwrap();
    touch(&system.join("app").join("files.txt"));
    touch(&system.join("kernel").join("vmlinuz"));
}

#[test]
fn prepare_generates_the_complete_bundle() {
    let rom = TempDir::new().unwrap();
    let waydroid = TempDir::new().unwrap();
    let out = TempDir::new().unwrap();
    sample_rom(&rom);

    let bundle = oem_runner::prepare(oem_runner::Options {
        rom_dir: rom.path().to_path_buf(),
        waydroid_dir: waydroid.path().to_path_buf(),
        out_dir: out.path().to_path_buf(),
        analysis: None,
        dry_run: false,
    })
    .unwrap();

    assert!(bundle.mount_script.is_file());
    assert!(bundle.unmount_script.is_file());
    assert!(bundle.prop.is_file());
    assert!(bundle.init_rc.is_file());

    let mount_script = fs::read_to_string(&bundle.mount_script).unwrap();
    assert!(mount_script.contains("#!/bin/sh"));
    assert!(mount_script.contains("mount -t overlay overlay"));
    assert!(mount_script.contains("lowerdir="));
    assert!(mount_script.contains("upperdir="));
    assert!(mount_script.contains("workdir="));

    let unmount_script = fs::read_to_string(&bundle.unmount_script).unwrap();
    assert!(unmount_script.contains("umount "));
    assert!(unmount_script.contains("rm -rf "));

    let prop = fs::read_to_string(&bundle.prop).unwrap();
    assert!(prop.contains("ro.build.id=XYZ"));
    assert!(prop.contains("ro.product.model=Pixel"));
    assert!(prop.contains("ro.product.cpu.abi=x86_64"));
    assert!(prop.contains("ro.product.cpu.abilist64=x86_64,arm64-v8a"));
    assert!(prop.contains("ro.dalvik.vm.native.bridge=libberberis_arm64.so"));

    let rc = fs::read_to_string(&bundle.init_rc).unwrap();
    assert!(rc.contains("service vendor_oem_hardware_fingerprint"));
    assert!(rc.contains("--service vendor.oem.hardware.fingerprint"));
}

#[test]
fn cli_prepare_writes_executable_scripts() {
    let rom = TempDir::new().unwrap();
    let waydroid = TempDir::new().unwrap();
    let out = TempDir::new().unwrap();
    sample_rom(&rom);

    let output = std::process::Command::new(env!("CARGO_BIN_EXE_oem-runner"))
        .args([
            "prepare",
            "--rom-dir",
            rom.path().to_str().unwrap(),
            "--waydroid-dir",
            waydroid.path().to_str().unwrap(),
            "--out-dir",
            out.path().to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(output.status.success());

    let mount = out.path().join("mount_oem_overlay.sh");
    assert!(mount.is_file());
    use std::os::unix::fs::PermissionsExt;
    let mode = fs::metadata(&mount).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o755);
}

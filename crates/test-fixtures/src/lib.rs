//! Synthetic ARM64 OEM ROM fixtures for analyzer and bridge integration tests.

use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};

use clap::ValueEnum;

pub mod apk;
pub mod elf;

use apk::write_mock_apk;
use elf::build_minimal_aarch64_elf;

/// Supported OEM ROM families.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Oem {
    #[value(name = "hyperos")]
    HyperOs,
    #[value(name = "oxygenos")]
    OxygenOs,
    #[value(name = "oneui")]
    OneUi,
}

impl Oem {
    /// Lowercase identifier used by the CLI and report checks.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::HyperOs => "hyperos",
            Self::OxygenOs => "oxygenos",
            Self::OneUi => "oneui",
        }
    }
}

/// A generated mock ROM and the files it contains.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GeneratedRom {
    pub oem: Oem,
    pub root: PathBuf,
    pub files: Vec<PathBuf>,
}

struct ElfSpec {
    path: &'static str,
    soname: &'static str,
    needed: &'static [&'static str],
}

struct ApkSpec {
    path: &'static str,
    package: &'static str,
    native_dependencies: &'static [&'static str],
}

struct RomSpec {
    elves: &'static [ElfSpec],
    apks: &'static [ApkSpec],
    build_prop: &'static str,
    manifest: &'static str,
    init_files: &'static [(&'static str, &'static str)],
}

/// Generate a realistic mock ROM tree for `oem` under `out_dir`.
///
/// Existing directories are reused and files with matching names are
/// overwritten; no other files in `out_dir` are removed.
pub fn generate_mock_rom(oem: Oem, out_dir: &Path) -> io::Result<GeneratedRom> {
    let spec = spec_for(oem);
    fs::create_dir_all(out_dir)?;

    let mut files = Vec::new();

    for elf_spec in spec.elves {
        let path = out_dir.join(elf_spec.path);
        write_file(
            &path,
            &build_minimal_aarch64_elf(elf_spec.soname, elf_spec.needed),
        )?;
        files.push(path);
    }

    for apk_spec in spec.apks {
        let path = out_dir.join(apk_spec.path);
        write_mock_apk(&path, apk_spec.package, apk_spec.native_dependencies)?;
        files.push(path);
    }

    let build_prop_path = out_dir.join("build.prop");
    write_file(&build_prop_path, spec.build_prop.as_bytes())?;
    files.push(build_prop_path);

    let manifest_path = out_dir.join("etc/vintf/manifest.xml");
    write_file(&manifest_path, spec.manifest.as_bytes())?;
    files.push(manifest_path);

    for (relative_path, contents) in spec.init_files {
        let path = out_dir.join(relative_path);
        write_file(&path, contents.as_bytes())?;
        files.push(path);
    }

    files.sort();
    Ok(GeneratedRom {
        oem,
        root: out_dir.to_path_buf(),
        files,
    })
}

fn write_file(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut file = fs::File::create(path)?;
    file.write_all(bytes)
}

fn spec_for(oem: Oem) -> RomSpec {
    match oem {
        Oem::HyperOs => RomSpec {
            elves: &[
                ElfSpec {
                    path: "bin/hw/vendor.xiaomi.hardware.display@1.0-service",
                    soname: "vendor.xiaomi.hardware.display@1.0-service",
                    needed: &[
                        "libc.so",
                        "libmiui_blur.so",
                        "vendor.xiaomi.hardware.display.so",
                    ],
                },
                ElfSpec {
                    path: "bin/hw/vendor.xiaomi.hardware.camera@1.0-service",
                    soname: "vendor.xiaomi.hardware.camera@1.0-service",
                    needed: &["libc.so", "vendor.xiaomi.hardware.camera.so"],
                },
                ElfSpec {
                    path: "lib64/libmiui_blur.so",
                    soname: "libmiui_blur.so",
                    needed: &["libc.so", "liblog.so"],
                },
                ElfSpec {
                    path: "lib64/vendor.xiaomi.hardware.display.so",
                    soname: "vendor.xiaomi.hardware.display.so",
                    needed: &["libc.so", "libmiui_blur.so"],
                },
            ],
            apks: &[ApkSpec {
                path: "priv-app/MiuiSystemUI.apk",
                package: "com.android.systemui",
                native_dependencies: &[
                    "libc.so",
                    "libmiui_blur.so",
                    "vendor.xiaomi.hardware.display.so",
                ],
            }],
            build_prop: HYPEROS_BUILD_PROP,
            manifest: HYPEROS_MANIFEST,
            init_files: &[
                (
                    "etc/init/vendor.xiaomi.hardware.display.rc",
                    HYPEROS_DISPLAY_RC,
                ),
                (
                    "etc/init/vendor.xiaomi.hardware.camera.rc",
                    HYPEROS_CAMERA_RC,
                ),
            ],
        },
        Oem::OxygenOs => RomSpec {
            elves: &[
                ElfSpec {
                    path: "bin/hw/vendor.oplus.hardware.charging@1.0-service",
                    soname: "vendor.oplus.hardware.charging@1.0-service",
                    needed: &[
                        "libc.so",
                        "liboplus_ui.so",
                        "vendor.oplus.hardware.charging.so",
                    ],
                },
                ElfSpec {
                    path: "bin/hw/vendor.oplus.hardware.display@1.0-service",
                    soname: "vendor.oplus.hardware.display@1.0-service",
                    needed: &["libc.so", "vendor.oplus.hardware.display.so"],
                },
                ElfSpec {
                    path: "lib64/liboplus_ui.so",
                    soname: "liboplus_ui.so",
                    needed: &["libc.so", "liblog.so"],
                },
                ElfSpec {
                    path: "lib64/vendor.oplus.hardware.charging.so",
                    soname: "vendor.oplus.hardware.charging.so",
                    needed: &["libc.so", "liboplus_ui.so"],
                },
            ],
            apks: &[ApkSpec {
                path: "priv-app/OplusLauncher.apk",
                package: "com.android.launcher",
                native_dependencies: &[
                    "libc.so",
                    "liboplus_ui.so",
                    "vendor.oplus.hardware.charging.so",
                ],
            }],
            build_prop: OXYGENOS_BUILD_PROP,
            manifest: OXYGENOS_MANIFEST,
            init_files: &[
                (
                    "etc/init/vendor.oplus.hardware.charging.rc",
                    OXYGENOS_CHARGING_RC,
                ),
                (
                    "etc/init/vendor.oplus.hardware.display.rc",
                    OXYGENOS_DISPLAY_RC,
                ),
            ],
        },
        Oem::OneUi => RomSpec {
            elves: &[
                ElfSpec {
                    path: "bin/hw/vendor.samsung.hardware.health@1.0-service",
                    soname: "vendor.samsung.hardware.health@1.0-service",
                    needed: &[
                        "libc.so",
                        "libsamsung_sysui.so",
                        "vendor.samsung.hardware.health.so",
                    ],
                },
                ElfSpec {
                    path: "bin/hw/vendor.samsung.hardware.camera@1.0-service",
                    soname: "vendor.samsung.hardware.camera@1.0-service",
                    needed: &["libc.so", "vendor.samsung.hardware.camera.so"],
                },
                ElfSpec {
                    path: "lib64/libsamsung_sysui.so",
                    soname: "libsamsung_sysui.so",
                    needed: &["libc.so", "liblog.so"],
                },
                ElfSpec {
                    path: "lib64/vendor.samsung.hardware.health.so",
                    soname: "vendor.samsung.hardware.health.so",
                    needed: &["libc.so", "libsamsung_sysui.so"],
                },
            ],
            apks: &[ApkSpec {
                path: "priv-app/OneUiHome.apk",
                package: "com.sec.android.app.launcher",
                native_dependencies: &[
                    "libc.so",
                    "libsamsung_sysui.so",
                    "vendor.samsung.hardware.health.so",
                ],
            }],
            build_prop: ONEUI_BUILD_PROP,
            manifest: ONEUI_MANIFEST,
            init_files: &[
                (
                    "etc/init/vendor.samsung.hardware.health.rc",
                    ONEUI_HEALTH_RC,
                ),
                (
                    "etc/init/vendor.samsung.hardware.camera.rc",
                    ONEUI_CAMERA_RC,
                ),
            ],
        },
    }
}

const HYPEROS_BUILD_PROP: &str = "\
# begin common build properties
ro.build.id=UKQ1.230804.001
ro.build.display.id=OS1.0.5.0.UNCCNXM
ro.build.version.incremental=OS1.0.5.0.UNCCNXM
ro.build.version.release=14
ro.build.version.sdk=34
ro.build.version.security_patch=2024-11-01
ro.product.brand=Xiaomi
ro.product.manufacturer=Xiaomi
ro.product.model=24031PN0DC
ro.product.device=houji
ro.product.name=houji
ro.product.board=houji
ro.product.cpu.abi=arm64-v8a
ro.product.cpu.abilist=arm64-v8a,armeabi-v7a,armeabi
ro.board.platform=sm8650
ro.hardware=qcom
ro.build.fingerprint=Xiaomi/houji/houji:14/UKQ1.230804.001/OS1.0.5.0.UNCCNXM:user/release-keys
ro.mi.os.version.name=OS1.0.5.0.UNCCNXM
ro.mi.os.version.code=816
ro.miui.ui.version.name=V816
ro.miui.ui.version.code=816
ro.vendor.build.security_patch=2024-11-01
ro.vendor.build.fingerprint=Xiaomi/houji/houji:14/UKQ1.230804.001/OS1.0.5.0.UNCCNXM:user/release-keys
";

const OXYGENOS_BUILD_PROP: &str = "\
# begin common build properties
ro.build.id=UKQ1.230924.001
ro.build.display.id=PJD110_14.0.0.600(CN01)
ro.build.version.incremental=PJD110_14.0.0.600(CN01)
ro.build.version.release=14
ro.build.version.sdk=34
ro.build.version.security_patch=2024-12-01
ro.product.brand=OnePlus
ro.product.manufacturer=OnePlus
ro.product.model=PJD110
ro.product.device=OP5D3D
ro.product.name=PJD110
ro.product.board=kalama
ro.product.cpu.abi=arm64-v8a
ro.product.cpu.abilist=arm64-v8a,armeabi-v7a,armeabi
ro.board.platform=pineapple
ro.hardware=qcom
ro.build.fingerprint=OnePlus/PJD110/PJD110:14/UKQ1.230924.001/1700000000000:user/release-keys
ro.build.version.oplusrom=V14.0.0
ro.oxygen.version=V14.0.0
ro.vendor.oplus.market.name=OnePlus
";

const ONEUI_BUILD_PROP: &str = "\
# begin common build properties
ro.build.id=UP1A.231005.007
ro.build.display.id=UP1A.231005.007.S928BXXU1AXBA
ro.build.version.incremental=S928BXXU1AXBA
ro.build.version.release=14
ro.build.version.sdk=34
ro.build.version.security_patch=2024-01-01
ro.product.brand=samsung
ro.product.manufacturer=samsung
ro.product.model=SM-S928B
ro.product.device=dm3q
ro.product.name=dm3qxxx
ro.product.board=kalama
ro.product.cpu.abi=arm64-v8a
ro.product.cpu.abilist=arm64-v8a,armeabi-v7a,armeabi
ro.board.platform=kalama
ro.hardware=qcom
ro.build.fingerprint=samsung/dm3qxxx/dm3q:14/UP1A.231005.007/S928BXXU1AXBA:user/release-keys
ro.build.changelist=30000000
ro.build.version.oneui=60100
ro.build.version.sem=140100
";

const HYPEROS_MANIFEST: &str = "\
<?xml version=\"1.0\" encoding=\"utf-8\"?>
<manifest version=\"1.0\" type=\"device\">
  <hal format=\"aidl\">
    <name>vendor.xiaomi.hardware.display@1.0</name>
    <fqname>vendor.xiaomi.hardware.display@1.0::IDisplay/default</fqname>
  </hal>
  <hal format=\"aidl\">
    <name>vendor.xiaomi.hardware.camera@1.0</name>
    <fqname>vendor.xiaomi.hardware.camera@1.0::ICamera/default</fqname>
  </hal>
</manifest>
";

const OXYGENOS_MANIFEST: &str = "\
<?xml version=\"1.0\" encoding=\"utf-8\"?>
<manifest version=\"1.0\" type=\"device\">
  <hal format=\"aidl\">
    <name>vendor.oplus.hardware.charging@1.0</name>
    <fqname>vendor.oplus.hardware.charging@1.0::ICharging/default</fqname>
  </hal>
  <hal format=\"aidl\">
    <name>vendor.oplus.hardware.display@1.0</name>
    <fqname>vendor.oplus.hardware.display@1.0::IDisplay/default</fqname>
  </hal>
</manifest>
";

const ONEUI_MANIFEST: &str = "\
<?xml version=\"1.0\" encoding=\"utf-8\"?>
<manifest version=\"1.0\" type=\"device\">
  <hal format=\"aidl\">
    <name>vendor.samsung.hardware.health@1.0</name>
    <fqname>vendor.samsung.hardware.health@1.0::IHealth/default</fqname>
  </hal>
  <hal format=\"aidl\">
    <name>vendor.samsung.hardware.camera@1.0</name>
    <fqname>vendor.samsung.hardware.camera@1.0::ICamera/default</fqname>
  </hal>
</manifest>
";

const HYPEROS_DISPLAY_RC: &str = "\
# HyperOS display composition HAL
service vendor.xiaomi.hardware.display /vendor/bin/hw/vendor.xiaomi.hardware.display@1.0-service
    class hal
    user system
    group system graphics
    disabled
";

const HYPEROS_CAMERA_RC: &str = "\
# HyperOS camera HAL
service vendor.xiaomi.hardware.camera /vendor/bin/hw/vendor.xiaomi.hardware.camera@1.0-service
    class hal
    user system
    group system camera
    disabled
";

const OXYGENOS_CHARGING_RC: &str = "\
# OxygenOS fast-charge HAL
service vendor.oplus.hardware.charging /vendor/bin/hw/vendor.oplus.hardware.charging@1.0-service
    class hal
    user system
    group system
    disabled
";

const OXYGENOS_DISPLAY_RC: &str = "\
# OxygenOS display HAL
service vendor.oplus.hardware.display /vendor/bin/hw/vendor.oplus.hardware.display@1.0-service
    class hal
    user system
    group system graphics
    disabled
";

const ONEUI_HEALTH_RC: &str = "\
# One UI health HAL
service vendor.samsung.hardware.health /vendor/bin/hw/vendor.samsung.hardware.health@1.0-service
    class hal
    user system
    group system
    disabled
";

const ONEUI_CAMERA_RC: &str = "\
# One UI camera HAL
service vendor.samsung.hardware.camera /vendor/bin/hw/vendor.samsung.hardware.camera@1.0-service
    class hal
    user system
    group system camera
    disabled
";

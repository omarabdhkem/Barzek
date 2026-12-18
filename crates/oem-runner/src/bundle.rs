//! Bundle preparation orchestration.
//!
//! Ties the overlay generator, the property synthesizer, and the init
//! injector together into the complete runnable bundle.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use thiserror::Error;

use crate::init_injector;
use crate::overlay;
use crate::prop_builder;

/// Options for [`prepare`].
#[derive(Debug, Clone)]
pub struct Options {
    /// Dumped ROM directory.
    pub rom_dir: PathBuf,
    /// Target Waydroid rootfs directory.
    pub waydroid_dir: PathBuf,
    /// Output directory for the generated bundle.
    pub out_dir: PathBuf,
    /// Optional rom-analyzer JSON report.
    pub analysis: Option<PathBuf>,
    /// When set, generate the bundle in dry-run mode (no files are
    /// written).
    pub dry_run: bool,
}

/// A generated bundle.
#[derive(Debug, Clone)]
pub struct Bundle {
    /// Path of `mount_oem_overlay.sh`.
    pub mount_script: PathBuf,
    /// Path of `unmount_oem_overlay.sh`.
    pub unmount_script: PathBuf,
    /// Path of `oem-bridge.prop`.
    pub prop: PathBuf,
    /// Path of `oem_bridge_init.rc`.
    pub init_rc: PathBuf,
}

/// Errors produced while preparing a bundle.
#[derive(Debug, Error)]
pub enum BundleError {
    #[error("ROM dump directory not found: {0}")]
    RomDirNotFound(PathBuf),
    #[error("Waydroid directory not found: {0}")]
    WaydroidDirNotFound(PathBuf),
    #[error("build.prop not found in ROM dump")]
    BuildPropNotFound,
    #[error("failed to read {path}: {source}")]
    Read { path: PathBuf, source: io::Error },
    #[error("failed to write {path}: {source}")]
    Write { path: PathBuf, source: io::Error },
    #[error("failed to parse build.prop: {0}")]
    ParseProp(#[from] prop_builder::PropError),
    #[error("failed to build overlay plan: {0}")]
    Overlay(#[from] overlay::OverlayError),
    #[error("analysis file {path} is not valid JSON: {detail}")]
    AnalysisJson { path: PathBuf, detail: String },
    #[error("failed to read analysis file {path}: {source}")]
    AnalysisRead { path: PathBuf, source: io::Error },
}

/// An entry of a rom-analyzer JSON report.
#[derive(Debug, serde::Deserialize)]
struct AnalysisEntry {
    path: String,
    architecture: Option<String>,
    #[serde(default)]
    dependencies: Vec<String>,
    #[serde(default)]
    missing_oem_hals: Vec<String>,
}

fn read_analysis(path: &Path) -> Result<String, BundleError> {
    fs::read_to_string(path).map_err(|source| BundleError::AnalysisRead {
        path: path.to_path_buf(),
        source,
    })
}

fn parse_analysis(path: &Path, contents: &str) -> Result<Vec<AnalysisEntry>, BundleError> {
    if let Ok(entries) = serde_json::from_str::<Vec<AnalysisEntry>>(contents) {
        return Ok(entries);
    }
    let value: serde_json::Value =
        serde_json::from_str(contents).map_err(|source| BundleError::AnalysisJson {
            path: path.to_path_buf(),
            detail: source.to_string(),
        })?;
    let entries = value
        .get("analyses")
        .or_else(|| value.get("files"))
        .and_then(|analyses| analyses.as_array())
        .ok_or_else(|| BundleError::AnalysisJson {
            path: path.to_path_buf(),
            detail: "expected a JSON array or an object with an `analyses` or `files` array"
                .to_owned(),
        })?;
    serde_json::from_value(serde_json::Value::Array(entries.clone())).map_err(|source| {
        BundleError::AnalysisJson {
            path: path.to_path_buf(),
            detail: source.to_string(),
        }
    })
}

fn analysis_descriptors(path: &Path) -> Result<Vec<String>, BundleError> {
    let contents = read_analysis(path)?;
    let entries = parse_analysis(path, &contents)?;
    let mut descriptors = Vec::new();
    for entry in &entries {
        tracing::debug!(
            path = %entry.path,
            architecture = ?entry.architecture,
            dependencies = entry.dependencies.len(),
            missing = entry.missing_oem_hals.len(),
            "rom-analyzer analysis entry"
        );
        for hal in &entry.missing_oem_hals {
            let descriptor = hal.strip_suffix(".so").unwrap_or(hal.as_str()).to_owned();
            if !descriptors.contains(&descriptor) {
                descriptors.push(descriptor);
            }
        }
    }
    Ok(descriptors)
}

fn io_error(path: &Path, source: io::Error) -> BundleError {
    BundleError::Read {
        path: path.to_path_buf(),
        source,
    }
}

/// Prepare the complete runnable bundle.
///
/// The bundle contains `mount_oem_overlay.sh`, `unmount_oem_overlay.sh`,
/// `oem-bridge.prop`, and `oem_bridge_init.rc` in `out_dir`.
pub fn prepare(options: Options) -> Result<Bundle, BundleError> {
    if !options.rom_dir.is_dir() {
        return Err(BundleError::RomDirNotFound(options.rom_dir));
    }
    if !options.waydroid_dir.is_dir() {
        return Err(BundleError::WaydroidDirNotFound(options.waydroid_dir));
    }
    fs::create_dir_all(&options.out_dir).map_err(|source| io_error(&options.out_dir, source))?;

    let plan =
        overlay::OverlayPlan::build(&options.rom_dir, &options.waydroid_dir, &options.out_dir)?;
    tracing::debug!(
        entries = plan.entries.len(),
        skipped = plan.skipped.len(),
        "overlay plan built"
    );

    let prop_path = options.out_dir.join("oem-bridge.prop");
    let init_rc_path = options.out_dir.join("oem_bridge_init.rc");

    if !options.dry_run {
        plan.write_scripts(&options.out_dir)?;
        let build_prop = prop_builder::find_build_prop(&options.rom_dir)
            .ok_or(BundleError::BuildPropNotFound)?;
        let contents =
            fs::read_to_string(&build_prop).map_err(|source| io_error(&build_prop, source))?;
        let parsed = prop_builder::parse_build_prop(&contents)?;
        let synthesized = prop_builder::synthesize(&parsed);
        synthesized.write(&prop_path)?;

        let mut descriptors = init_injector::stub_descriptors();
        if let Some(analysis_path) = &options.analysis {
            for descriptor in analysis_descriptors(analysis_path)? {
                if !descriptors.contains(&descriptor) {
                    descriptors.push(descriptor);
                }
            }
        }
        let rc = init_injector::render_init_rc(&descriptors);
        fs::write(&init_rc_path, rc).map_err(|source| io_error(&init_rc_path, source))?;
        tracing::info!(files = 4, "bundle written");
    }

    Ok(Bundle {
        mount_script: options.out_dir.join("mount_oem_overlay.sh"),
        unmount_script: options.out_dir.join("unmount_oem_overlay.sh"),
        prop: prop_path,
        init_rc: init_rc_path,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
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
            "# vendor build.prop\nro.build.id=XYZ\nro.product.cpu.abi=arm64\n",
        )
        .unwrap();
        touch(&system.join("app").join("files.txt"));
        touch(&system.join("kernel").join("vmlinuz"));
    }

    #[test]
    fn prepare_writes_the_complete_bundle() {
        let rom = TempDir::new().unwrap();
        let waydroid = TempDir::new().unwrap();
        let out = TempDir::new().unwrap();
        sample_rom(&rom);

        let bundle = prepare(Options {
            rom_dir: rom.path().to_path_buf(),
            waydroid_dir: waydroid.path().to_path_buf(),
            out_dir: out.path().to_path_buf(),
            analysis: None,
            dry_run: false,
        })
        .unwrap();

        assert!(bundle.mount_script.exists());
        assert!(bundle.unmount_script.exists());
        assert!(bundle.prop.exists());
        assert!(bundle.init_rc.exists());
        let prop = fs::read_to_string(&bundle.prop).unwrap();
        assert!(prop.contains("ro.build.id=XYZ"));
        assert!(prop.contains("ro.product.cpu.abi=x86_64"));
        let rc = fs::read_to_string(&bundle.init_rc).unwrap();
        assert!(rc.contains("service vendor_oem_hardware_fingerprint"));
    }

    #[test]
    fn dry_run_writes_nothing() {
        let rom = TempDir::new().unwrap();
        let waydroid = TempDir::new().unwrap();
        let out = TempDir::new().unwrap();
        sample_rom(&rom);

        let bundle = prepare(Options {
            rom_dir: rom.path().to_path_buf(),
            waydroid_dir: waydroid.path().to_path_buf(),
            out_dir: out.path().to_path_buf(),
            analysis: None,
            dry_run: true,
        })
        .unwrap();

        assert!(!bundle.mount_script.exists());
        assert!(!bundle.prop.exists());
    }

    #[test]
    fn missing_build_prop_is_an_error() {
        let rom = TempDir::new().unwrap();
        let waydroid = TempDir::new().unwrap();
        let out = TempDir::new().unwrap();
        touch(&rom.path().join("system").join("app").join("files.txt"));

        let result = prepare(Options {
            rom_dir: rom.path().to_path_buf(),
            waydroid_dir: waydroid.path().to_path_buf(),
            out_dir: out.path().to_path_buf(),
            analysis: None,
            dry_run: false,
        });
        assert!(matches!(result, Err(BundleError::BuildPropNotFound)));
    }

    #[test]
    fn analysis_adds_missing_hal_stub_services() {
        let rom = TempDir::new().unwrap();
        let waydroid = TempDir::new().unwrap();
        let out = TempDir::new().unwrap();
        sample_rom(&rom);
        let analysis = TempDir::new().unwrap();
        fs::write(
            analysis.path().join("analysis.json"),
            r#"{"schema_version":1,"files":[{"path":"lib/x.so","kind":"elf","classification":"PROXY_REQUIRED","reason":"missing OEM HAL","architecture":"aarch64","dependencies":["vendor.xiaomi.hardware.camera.so"],"missing_oem_hals":["vendor.xiaomi.hardware.camera.so"]}]}"#,
        )
        .unwrap();

        let bundle = prepare(Options {
            rom_dir: rom.path().to_path_buf(),
            waydroid_dir: waydroid.path().to_path_buf(),
            out_dir: out.path().to_path_buf(),
            analysis: Some(analysis.path().join("analysis.json")),
            dry_run: false,
        })
        .unwrap();

        let rc = fs::read_to_string(&bundle.init_rc).unwrap();
        assert!(rc.contains("service vendor_xiaomi_hardware_camera"));
    }
}

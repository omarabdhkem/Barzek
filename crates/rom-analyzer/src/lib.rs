pub mod apk_scanner;
pub mod elf_scanner;
pub mod hal_scanner;
pub mod image_scanner;
pub mod report;

use serde::Serialize;
use std::{
    collections::HashSet,
    error::Error,
    ffi::OsStr,
    fs::{self, File},
    io::Read,
    path::{Path, PathBuf},
};

use walkdir::WalkDir;

pub use apk_scanner::{ApkInfo, ApkNativeLibrary};
pub use elf_scanner::ElfInfo;
pub use hal_scanner::HalService;
pub use report::{BridgePlan, Classification, FilePlan, ReportPaths, Summary};

use elf_scanner::is_oem_hal;

type BoxError = Box<dyn Error>;

/// Backwards-compatible per-ELF analysis record.
#[derive(Debug, PartialEq, Eq, Clone, Serialize)]
pub struct Analysis {
    pub path: String,
    pub architecture: String,
    pub dependencies: Vec<String>,
    pub missing_oem_hals: Vec<String>,
}

/// An OEM HAL shared library copied out of the scanned inputs.
#[derive(Debug, PartialEq, Eq, Clone)]
pub struct ExtractedHal {
    pub source: String,
    pub destination: String,
}

/// Options controlling analysis side effects.
#[derive(Debug, Default, Clone)]
pub struct ScanOptions {
    pub extract_oem_hals_to: Option<PathBuf>,
}

/// Result of scanning ROM inputs, including the full bridge plan.
#[derive(Debug, Default, Clone)]
pub struct ScanReport {
    pub analyses: Vec<Analysis>,
    pub extracted_oem_hals: Vec<ExtractedHal>,
    pub apks: Vec<ApkInfo>,
    pub hal_services: Vec<HalService>,
    pub bridge_plan: BridgePlan,
}

#[derive(Debug)]
struct Candidate {
    path: String,
    bytes: Vec<u8>,
}

#[derive(Debug)]
struct HalFileCandidate {
    source: String,
    file_kind: String,
    content: String,
}

#[derive(Debug, Default)]
struct Collected {
    elves: Vec<Candidate>,
    apks: Vec<ApkInfo>,
    hal_files: Vec<HalFileCandidate>,
    temp_dirs: Vec<PathBuf>,
}

/// Analyze paths and return the legacy list of ELF analyses.
pub fn scan_paths(paths: &[PathBuf]) -> Result<Vec<Analysis>, BoxError> {
    Ok(scan_paths_with_options(paths, &ScanOptions::default())?.analyses)
}

/// Analyze directories, ELF files, APKs, HAL descriptors, and raw system images.
pub fn scan_paths_with_options(
    paths: &[PathBuf],
    options: &ScanOptions,
) -> Result<ScanReport, BoxError> {
    let collected = collect_inputs(paths)?;
    analyze_collected(collected, options)
}

fn analyze_collected(collected: Collected, options: &ScanOptions) -> Result<ScanReport, BoxError> {
    let available: HashSet<String> = collected
        .elves
        .iter()
        .filter_map(|candidate| {
            Path::new(&candidate.path)
                .file_name()
                .and_then(OsStr::to_str)
                .map(str::to_owned)
        })
        .collect();

    let mut elf_infos = Vec::new();
    let mut analyses = Vec::new();
    let mut extracted_oem_hals = Vec::new();
    let mut seen_extractions = HashSet::new();

    for candidate in &collected.elves {
        let Some(info) = elf_scanner::scan_elf(&candidate.path, &candidate.bytes, &available)?
        else {
            continue;
        };

        if let Some(output_dir) = &options.extract_oem_hals_to {
            maybe_extract_oem_hal(
                candidate,
                output_dir,
                &mut extracted_oem_hals,
                &mut seen_extractions,
            )?;
        }

        analyses.push(Analysis {
            path: info.path.clone(),
            architecture: info.architecture.clone(),
            dependencies: info.dependencies.clone(),
            missing_oem_hals: info.missing_oem_hals.clone(),
        });
        elf_infos.push(info);
    }

    let mut hal_file_services = Vec::new();
    let mut all_hal_services = Vec::new();
    for hal_file in &collected.hal_files {
        let services =
            hal_scanner::scan_hal_text(&hal_file.source, &hal_file.file_kind, &hal_file.content);
        if !services.is_empty() {
            all_hal_services.extend(services.iter().cloned());
            hal_file_services.push((
                hal_file.source.clone(),
                hal_file.file_kind.clone(),
                services,
            ));
        }
    }

    let mut file_plans = Vec::new();
    let mut vendor_libraries = Vec::new();

    for info in &elf_infos {
        let (classification, reason) = classify_elf(info);
        let kind = if info.path.contains("!/") {
            "apk_native_lib"
        } else {
            "elf"
        };
        vendor_libraries.extend(info.vendor_libraries.iter().cloned());
        file_plans.push(FilePlan {
            path: info.path.clone(),
            kind: kind.to_owned(),
            classification,
            reason: reason.to_owned(),
            architecture: Some(info.architecture.clone()),
            dependencies: info.dependencies.clone(),
            vendor_libraries: info.vendor_libraries.clone(),
            missing_oem_hals: info.missing_oem_hals.clone(),
            native_libraries: Vec::new(),
            has_arm64_native_libs: None,
            is_pure_java_dex: None,
            hal_services: Vec::new(),
        });
    }

    for apk in &collected.apks {
        let (classification, reason) = classify_apk(apk);
        file_plans.push(FilePlan {
            path: apk.path.clone(),
            kind: "apk".to_owned(),
            classification,
            reason: reason.to_owned(),
            architecture: None,
            dependencies: Vec::new(),
            vendor_libraries: Vec::new(),
            missing_oem_hals: Vec::new(),
            native_libraries: apk.native_libs.clone(),
            has_arm64_native_libs: Some(apk.has_arm64_native_libs),
            is_pure_java_dex: Some(apk.is_pure_java_dex),
            hal_services: Vec::new(),
        });
    }

    for (source, file_kind, services) in &hal_file_services {
        file_plans.push(FilePlan {
            path: source.clone(),
            kind: format!("hal_{file_kind}"),
            classification: Classification::MockHalNeeded,
            reason: "OEM HAL service declarations require mock implementations".to_owned(),
            architecture: None,
            dependencies: Vec::new(),
            vendor_libraries: Vec::new(),
            missing_oem_hals: Vec::new(),
            native_libraries: Vec::new(),
            has_arm64_native_libs: None,
            is_pure_java_dex: None,
            hal_services: services
                .iter()
                .map(|service| service.name.clone())
                .collect(),
        });
    }

    let bridge_plan = BridgePlan::new(file_plans, all_hal_services, vendor_libraries);

    for dir in &collected.temp_dirs {
        let _ = fs::remove_dir_all(dir);
    }

    Ok(ScanReport {
        analyses,
        extracted_oem_hals,
        apks: collected.apks,
        hal_services: bridge_plan.hal_services.clone(),
        bridge_plan,
    })
}

fn classify_elf(info: &ElfInfo) -> (Classification, &'static str) {
    if !info.missing_oem_hals.is_empty() {
        return (
            Classification::ProxyRequired,
            "missing OEM HAL dependencies require a bridge proxy",
        );
    }
    match info.architecture.as_str() {
        "aarch64" | "arm" => (
            Classification::TranslateArm64,
            "ARM native code requires ARM64 translation",
        ),
        "x86_64" => (
            Classification::DirectPort,
            "x86_64 ELF is directly host-compatible",
        ),
        _ => (
            Classification::ProxyRequired,
            "unsupported ELF architecture requires a proxy",
        ),
    }
}

fn classify_apk(apk: &ApkInfo) -> (Classification, &'static str) {
    if !apk.has_native_libs {
        return (
            Classification::DirectPort,
            if apk.is_pure_java_dex {
                "APK is pure Java/DEX and can be ported directly"
            } else {
                "APK contains no native libraries and can be ported directly"
            },
        );
    }
    if apk.has_arm64_native_libs {
        return (
            Classification::TranslateArm64,
            "APK contains lib/arm64-v8a native libraries that require translation",
        );
    }
    if apk
        .native_libs
        .iter()
        .all(|library| library.starts_with("lib/x86_64/"))
    {
        return (
            Classification::DirectPort,
            "APK only contains x86_64 native libraries",
        );
    }
    (
        Classification::TranslateArm64,
        "APK contains non-host native libraries that require translation",
    )
}

fn collect_inputs(paths: &[PathBuf]) -> Result<Collected, BoxError> {
    let mut collected = Collected::default();
    for path in paths {
        collect_path(path, &mut collected)?;
    }
    Ok(collected)
}

fn collect_path(path: &Path, collected: &mut Collected) -> Result<(), BoxError> {
    if path.is_dir() {
        return collect_directory(path, collected);
    }
    collect_file(path, collected)
}

fn collect_directory(directory: &Path, collected: &mut Collected) -> Result<(), BoxError> {
    let walker = WalkDir::new(directory)
        .follow_links(false)
        .sort_by_file_name();
    for entry in walker {
        let entry = entry?;
        if entry.file_type().is_file() {
            collect_file(entry.path(), collected)?;
        }
    }
    Ok(())
}

fn collect_file(path: &Path, collected: &mut Collected) -> Result<(), BoxError> {
    if has_extension(path, "apk") {
        let (info, native_libs) = apk_scanner::inspect_apk(path)?;
        let apk_path = info.path.clone();
        for library in native_libs {
            collected.elves.push(Candidate {
                path: format!("{apk_path}!/{}", library.entry_path),
                bytes: library.bytes,
            });
        }
        collected.apks.push(info);
        return Ok(());
    }

    if let Some(file_kind) = hal_scanner::hal_file_kind(path) {
        let bytes = fs::read(path)?;
        collected.hal_files.push(HalFileCandidate {
            source: path.display().to_string(),
            file_kind: file_kind.to_owned(),
            content: String::from_utf8_lossy(&bytes).into_owned(),
        });
        return Ok(());
    }

    if image_scanner::is_image_file(path)? {
        let extracted = image_scanner::extract_image(path)?;
        collect_directory(&extracted, collected)?;
        collected.temp_dirs.push(extracted);
        return Ok(());
    }

    if is_elf_file(path)? {
        collected.elves.push(Candidate {
            path: path.display().to_string(),
            bytes: fs::read(path)?,
        });
    }

    Ok(())
}

fn is_elf_file(path: &Path) -> Result<bool, BoxError> {
    let mut file = File::open(path)?;
    let mut magic = [0; 4];
    Ok(file.read_exact(&mut magic).is_ok() && magic == *b"\x7fELF")
}

fn has_extension(path: &Path, expected: &str) -> bool {
    path.extension()
        .and_then(OsStr::to_str)
        .is_some_and(|extension| extension.eq_ignore_ascii_case(expected))
}

fn maybe_extract_oem_hal(
    candidate: &Candidate,
    output_dir: &Path,
    extracted: &mut Vec<ExtractedHal>,
    seen: &mut HashSet<String>,
) -> Result<(), BoxError> {
    let Some(file_name) = Path::new(&candidate.path)
        .file_name()
        .and_then(OsStr::to_str)
    else {
        return Ok(());
    };

    if !is_oem_hal(file_name) {
        return Ok(());
    }
    if !seen.insert(candidate.path.clone()) {
        return Ok(());
    }

    fs::create_dir_all(output_dir)?;
    let destination = output_dir.join(file_name);
    fs::write(&destination, &candidate.bytes)?;
    extracted.push(ExtractedHal {
        source: candidate.path.clone(),
        destination: destination.display().to_string(),
    });
    Ok(())
}

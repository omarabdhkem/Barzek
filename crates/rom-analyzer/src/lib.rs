use serde::Serialize;
use std::{
    collections::HashSet,
    error::Error,
    fs::{self, File},
    io::Read,
    path::{Path, PathBuf},
};

use goblin::{Object, elf::header};
use zip::ZipArchive;

#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct Analysis {
    pub path: String,
    pub architecture: String,
    pub dependencies: Vec<String>,
    pub missing_oem_hals: Vec<String>,
}

struct Candidate {
    path: String,
    bytes: Vec<u8>,
}

pub fn scan_paths(paths: &[PathBuf]) -> Result<Vec<Analysis>, Box<dyn Error>> {
    let mut candidates = Vec::new();
    for path in paths {
        collect_candidates(path, &mut candidates)?;
    }

    let available: HashSet<String> = candidates
        .iter()
        .filter_map(|candidate| {
            Path::new(&candidate.path)
                .file_name()
                .and_then(|name| name.to_str())
                .map(str::to_owned)
        })
        .collect();

    let mut analyses = Vec::new();
    for candidate in candidates {
        if let Object::Elf(elf) = Object::parse(&candidate.bytes)? {
            let dependencies: Vec<String> = elf
                .libraries
                .iter()
                .map(|name| (*name).to_owned())
                .collect();
            let missing_oem_hals = find_missing_oem_hals(&dependencies, &available);
            let architecture = match elf.header.e_machine {
                header::EM_AARCH64 => "AArch64",
                header::EM_X86_64 => "x86_64",
                _ => "other",
            };
            analyses.push(Analysis {
                path: candidate.path,
                architecture: architecture.to_owned(),
                dependencies,
                missing_oem_hals,
            });
        }
    }

    Ok(analyses)
}

fn collect_candidates(path: &Path, candidates: &mut Vec<Candidate>) -> Result<(), Box<dyn Error>> {
    if path.is_dir() {
        for entry in fs::read_dir(path)? {
            collect_candidates(&entry?.path(), candidates)?;
        }
    } else if path
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("apk"))
    {
        collect_apk(path, candidates)?;
    } else {
        let mut file = File::open(path)?;
        let mut magic = [0; 4];
        if file.read_exact(&mut magic).is_ok() && magic == *b"\x7fELF" {
            candidates.push(Candidate {
                path: path.display().to_string(),
                bytes: fs::read(path)?,
            });
        }
    }
    Ok(())
}

fn collect_apk(path: &Path, candidates: &mut Vec<Candidate>) -> Result<(), Box<dyn Error>> {
    let file = File::open(path)?;
    let mut archive = ZipArchive::new(file)?;
    for index in 0..archive.len() {
        let mut entry = archive.by_index(index)?;
        let name = entry.name()?.into_owned();
        if name.starts_with("lib/") && name.ends_with(".so") && !entry.is_dir() {
            let mut bytes = Vec::new();
            entry.read_to_end(&mut bytes)?;
            candidates.push(Candidate {
                path: format!("{}!/{name}", path.display()),
                bytes,
            });
        }
    }
    Ok(())
}

fn find_missing_oem_hals(dependencies: &[String], available: &HashSet<String>) -> Vec<String> {
    dependencies
        .iter()
        .filter(|dependency| is_oem_hal(dependency) && !available.contains(dependency.as_str()))
        .cloned()
        .collect()
}

fn is_oem_hal(name: &str) -> bool {
    let name = name.strip_prefix("lib").unwrap_or(name);
    ["vendor.xiaomi.", "vendor.oplus.", "vendor.samsung."]
        .iter()
        .any(|prefix| name.starts_with(prefix))
}

#[cfg(test)]
mod tests {
    use super::{Candidate, collect_apk, find_missing_oem_hals, is_oem_hal};
    use std::collections::HashSet;
    use std::{
        fs::{self, File},
        io::Write,
    };

    #[test]
    fn recognizes_supported_oem_hal_names() {
        assert!(is_oem_hal("vendor.xiaomi.hardware.foo.so"));
        assert!(is_oem_hal("libvendor.oplus.hardware.foo.so"));
        assert!(is_oem_hal("vendor.samsung.hardware.foo.so"));
        assert!(!is_oem_hal("libandroid.so"));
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
    fn extracts_native_libraries_from_apks() {
        let archive_path = std::env::temp_dir().join(format!(
            "rom-analyzer-{}-native-libs.apk",
            std::process::id()
        ));
        let file = File::create(&archive_path).unwrap();
        let mut archive = zip::ZipWriter::new(file);
        archive
            .start_file(
                "lib/arm64-v8a/libsample.so",
                zip::write::SimpleFileOptions::default(),
            )
            .unwrap();
        archive.write_all(b"\x7fELFsample").unwrap();
        archive.finish().unwrap();

        let mut candidates: Vec<Candidate> = Vec::new();
        collect_apk(&archive_path, &mut candidates).unwrap();
        fs::remove_file(&archive_path).unwrap();

        assert_eq!(candidates.len(), 1);
        assert!(candidates[0].path.ends_with("!/lib/arm64-v8a/libsample.so"));
        assert_eq!(candidates[0].bytes, b"\x7fELFsample");
    }
}

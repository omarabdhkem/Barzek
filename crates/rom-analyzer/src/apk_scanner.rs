use std::{error::Error, fs::File, io::Read, path::Path};

use serde::{Deserialize, Serialize};
use zip::ZipArchive;

/// Summary of an APK inspected directly from its ZIP container.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApkInfo {
    pub path: String,
    pub has_native_libs: bool,
    pub has_arm64_native_libs: bool,
    pub native_libs: Vec<String>,
    pub arm64_native_libs: Vec<String>,
    pub has_dex: bool,
    pub is_pure_java_dex: bool,
}

/// A native shared library read from inside an APK without extracting the archive to disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApkNativeLibrary {
    pub entry_path: String,
    pub bytes: Vec<u8>,
}

/// Inspect an APK and return its metadata together with in-memory native libraries.
pub fn inspect_apk(path: &Path) -> Result<(ApkInfo, Vec<ApkNativeLibrary>), Box<dyn Error>> {
    let file = File::open(path)?;
    let mut archive = ZipArchive::new(file)?;

    let mut native_libs = Vec::new();
    let mut arm64_native_libs = Vec::new();
    let mut native_library_entries = Vec::new();
    let mut has_dex = false;

    for index in 0..archive.len() {
        let mut entry = archive.by_index(index)?;
        if entry.is_dir() {
            continue;
        }

        let name = entry.name()?.to_string();
        if is_dex_entry(&name) {
            has_dex = true;
        }

        if name.starts_with("lib/") && name.ends_with(".so") {
            native_libs.push(name.clone());
            if name.starts_with("lib/arm64-v8a/") {
                arm64_native_libs.push(name.clone());
            }

            let mut bytes = Vec::new();
            entry.read_to_end(&mut bytes)?;
            native_library_entries.push(ApkNativeLibrary {
                entry_path: name,
                bytes,
            });
        }
    }

    native_libs.sort();
    arm64_native_libs.sort();
    native_library_entries.sort_by(|left, right| left.entry_path.cmp(&right.entry_path));

    let has_native_libs = !native_libs.is_empty();
    let has_arm64_native_libs = !arm64_native_libs.is_empty();
    let info = ApkInfo {
        path: path.display().to_string(),
        has_native_libs,
        has_arm64_native_libs,
        native_libs,
        arm64_native_libs,
        has_dex,
        is_pure_java_dex: has_dex && !has_native_libs,
    };

    Ok((info, native_library_entries))
}

/// Inspect an APK and return only its metadata.
pub fn scan_apk(path: &Path) -> Result<ApkInfo, Box<dyn Error>> {
    Ok(inspect_apk(path)?.0)
}

fn is_dex_entry(name: &str) -> bool {
    name == "classes.dex"
        || (name.starts_with("classes") && name.ends_with(".dex") && !name.contains('/'))
}

#[cfg(test)]
mod tests {
    use super::{inspect_apk, is_dex_entry};
    use std::{
        fs::{self, File},
        io::Write,
        path::PathBuf,
    };

    fn unique_temp(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("rom-analyzer-apk-{name}-{}", std::process::id()))
    }

    fn write_apk(path: &PathBuf, files: &[(&str, &[u8])]) {
        let file = File::create(path).unwrap();
        let mut archive = zip::ZipWriter::new(file);
        for (name, bytes) in files {
            archive
                .start_file(*name, zip::write::SimpleFileOptions::default())
                .unwrap();
            archive.write_all(bytes).unwrap();
        }
        archive.finish().unwrap();
    }

    #[test]
    fn recognizes_dex_entries() {
        assert!(is_dex_entry("classes.dex"));
        assert!(is_dex_entry("classes2.dex"));
        assert!(!is_dex_entry("assets/classes.dex"));
        assert!(!is_dex_entry("res/raw/foo.dex"));
    }

    #[test]
    fn detects_arm64_native_libraries_without_extracting_to_disk() {
        let archive_path = unique_temp("native-libs.apk");
        write_apk(
            &archive_path,
            &[
                ("classes.dex", b"dex"),
                ("lib/arm64-v8a/libsample.so", b"\x7fELFsample"),
            ],
        );

        let (info, native_libs) = inspect_apk(&archive_path).unwrap();
        fs::remove_file(&archive_path).unwrap();

        assert!(info.has_native_libs);
        assert!(info.has_arm64_native_libs);
        assert!(!info.is_pure_java_dex);
        assert_eq!(info.arm64_native_libs, ["lib/arm64-v8a/libsample.so"]);
        assert_eq!(native_libs.len(), 1);
        assert_eq!(native_libs[0].entry_path, "lib/arm64-v8a/libsample.so");
        assert_eq!(native_libs[0].bytes, b"\x7fELFsample");
    }

    #[test]
    fn identifies_pure_java_dex_apk() {
        let archive_path = unique_temp("pure-java.apk");
        write_apk(
            &archive_path,
            &[
                ("AndroidManifest.xml", b"manifest"),
                ("classes.dex", b"dex"),
            ],
        );

        let info = super::scan_apk(&archive_path).unwrap();
        fs::remove_file(&archive_path).unwrap();

        assert!(!info.has_native_libs);
        assert!(!info.has_arm64_native_libs);
        assert!(info.has_dex);
        assert!(info.is_pure_java_dex);
    }
}

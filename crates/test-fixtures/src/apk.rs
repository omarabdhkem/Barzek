//! Minimal APK builder for the mock ROM fixtures.

use std::{
    fs::File,
    io::{self, Write},
    path::Path,
};

use zip::{CompressionMethod, ZipWriter, write::SimpleFileOptions};

use crate::elf::build_minimal_aarch64_elf;

const DEX_TEMPLATE: &[u8] = b"dex\n035\0";

/// Write a small APK archive containing a binary Android manifest placeholder,
/// a dummy `classes.dex`, and an AArch64 `lib/arm64-v8a/libnative_ui.so` that
/// declares the requested native dependencies.
pub fn write_mock_apk(
    path: &Path,
    package_name: &str,
    native_dependencies: &[&str],
) -> Result<(), io::Error> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }

    let file = File::create(path)?;
    let mut archive = ZipWriter::new(file);

    let manifest = format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n\
         <manifest xmlns:android=\"http://schemas.android.com/apk/res/android\"\n\
         \x20   package=\"{package_name}\"\n\
         \x20   android:versionCode=\"1\"\n\
         \x20   android:versionName=\"1.0\">\n\
         \x20 <application android:hasCode=\"true\" android:label=\"{package_name}\" />\n\
         </manifest>\n"
    );
    archive
        .start_file(
            "AndroidManifest.xml",
            SimpleFileOptions::default().compression_method(CompressionMethod::Deflated),
        )
        .map_err(zip_error)?;
    archive.write_all(manifest.as_bytes())?;

    let mut dex = DEX_TEMPLATE.to_vec();
    dex.resize(64, 0);
    archive
        .start_file(
            "classes.dex",
            SimpleFileOptions::default().compression_method(CompressionMethod::Deflated),
        )
        .map_err(zip_error)?;
    archive.write_all(&dex)?;

    let native_ui = build_minimal_aarch64_elf("libnative_ui.so", native_dependencies);
    // Android stores native libraries uncompressed by default for direct mmap.
    archive
        .start_file(
            "lib/arm64-v8a/libnative_ui.so",
            SimpleFileOptions::default().compression_method(CompressionMethod::Stored),
        )
        .map_err(zip_error)?;
    archive.write_all(&native_ui)?;

    archive.finish().map_err(zip_error)?;
    Ok(())
}

fn zip_error(error: zip::result::ZipError) -> io::Error {
    io::Error::other(error)
}

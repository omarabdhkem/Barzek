use std::{
    error::Error,
    fmt,
    fs::{self, File},
    io::Read,
    path::{Path, PathBuf},
    process::Command,
    sync::atomic::{AtomicU64, Ordering},
};

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

#[derive(Debug)]
struct ScanError(String);

impl fmt::Display for ScanError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl Error for ScanError {}

/// Detect whether a path is an Android filesystem image supported by the extractor.
pub fn is_image_file(path: &Path) -> Result<bool, Box<dyn Error>> {
    if has_extension(path, "img") {
        return Ok(true);
    }
    let mut file = match File::open(path) {
        Ok(file) => file,
        Err(_) => return Ok(false),
    };
    let mut header = [0_u8; 4096];
    let read = file.read(&mut header)?;
    let header = &header[..read];
    Ok(looks_like_erofs(header) || looks_like_ext4(header) || looks_like_sparse(header))
}

pub fn looks_like_sparse(bytes: &[u8]) -> bool {
    bytes.starts_with(&[0x3A, 0xFF, 0x26, 0xED])
}

pub fn looks_like_erofs(bytes: &[u8]) -> bool {
    bytes.get(1024..1028) == Some(&[0xE2, 0xE1, 0xF5, 0xE0])
}

pub fn looks_like_ext4(bytes: &[u8]) -> bool {
    bytes.get(1080..1082) == Some(&[0x53, 0xEF])
}

/// Extract a raw erofs or ext4 image into a temporary directory.
///
/// The caller is responsible for deleting the returned directory.
pub fn extract_image(image: &Path) -> Result<PathBuf, Box<dyn Error>> {
    let mut file = File::open(image)?;
    let mut header = [0_u8; 4096];
    let read = file.read(&mut header)?;
    let header = &header[..read];

    if looks_like_sparse(header) {
        return Err(Box::new(ScanError(format!(
            "{} is an Android sparse image; convert it to a raw image before scanning (simg2img is not available in this environment)",
            image.display()
        ))));
    }

    let temp_root = unique_temp_root(image);
    if temp_root.exists() {
        fs::remove_dir_all(&temp_root)?;
    }
    fs::create_dir_all(&temp_root)?;

    if looks_like_erofs(header) {
        extract_erofs(image, &temp_root)?;
        return Ok(temp_root);
    }

    if looks_like_ext4(header) {
        extract_ext4(image, &temp_root)?;
        return Ok(temp_root);
    }

    // Fallback: try erofs first, then ext4, then give a clear error.
    if extract_erofs(image, &temp_root).is_ok() {
        return Ok(temp_root);
    }
    if extract_ext4(image, &temp_root).is_ok() {
        return Ok(temp_root);
    }

    let _ = fs::remove_dir_all(&temp_root);
    Err(Box::new(ScanError(format!(
        "unsupported image format for {} (supported: erofs, raw ext4; sparse images must be unsparsed first)",
        image.display()
    ))))
}

fn extract_erofs(image: &Path, output_dir: &Path) -> Result<(), Box<dyn Error>> {
    let output = Command::new("fsck.erofs")
        .arg(format!("--extract={}", output_dir.display()))
        .arg("--overwrite")
        .arg(image)
        .output()
        .map_err(|error| ScanError(format!("failed to run fsck.erofs: {error}")))?;
    if output.status.success() {
        return Ok(());
    }
    Err(Box::new(ScanError(format!(
        "fsck.erofs failed for {}: {}",
        image.display(),
        String::from_utf8_lossy(&output.stderr).trim()
    ))))
}

fn extract_ext4(image: &Path, output_dir: &Path) -> Result<(), Box<dyn Error>> {
    let command = format!("rdump / {}", shell_escape_path(output_dir));
    let output = Command::new("debugfs")
        .arg("-R")
        .arg(command)
        .arg(image)
        .output()
        .map_err(|error| ScanError(format!("failed to run debugfs: {error}")))?;
    if output.status.success() {
        return Ok(());
    }
    Err(Box::new(ScanError(format!(
        "debugfs failed for {}: {}",
        image.display(),
        String::from_utf8_lossy(&output.stderr).trim()
    ))))
}

fn shell_escape_path(path: &Path) -> String {
    // debugfs takes the command as a single argument; avoid spaces/quotes.
    format!("'{}'", path.display().to_string().replace('\'', "'\\''"))
}

fn unique_temp_root(image: &Path) -> PathBuf {
    std::env::temp_dir().join(format!(
        "rom-analyzer-{}-{}-{}",
        std::process::id(),
        simple_hash(&image.display().to_string()),
        TEMP_COUNTER.fetch_add(1, Ordering::Relaxed)
    ))
}

fn simple_hash(input: &str) -> u64 {
    // Stable, tiny non-crypto hash for temp dir uniqueness.
    let mut hash: u64 = 0xcbf29ce484222325;
    for byte in input.bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

fn has_extension(path: &Path, expected: &str) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case(expected))
}

#[cfg(test)]
mod tests {
    use super::{extract_image, looks_like_erofs, looks_like_ext4, looks_like_sparse};
    use std::{fs, path::PathBuf, process::Command};

    fn unique_temp(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("rom-analyzer-image-{name}-{}", std::process::id()))
    }

    #[test]
    fn detects_image_magic() {
        let mut erofs = vec![0_u8; 2048];
        erofs[1024..1028].copy_from_slice(&[0xE2, 0xE1, 0xF5, 0xE0]);
        assert!(looks_like_erofs(&erofs));
        assert!(!looks_like_ext4(&erofs));

        let mut ext4 = vec![0_u8; 2048];
        ext4[1080..1082].copy_from_slice(&[0x53, 0xEF]);
        assert!(looks_like_ext4(&ext4));
        assert!(!looks_like_erofs(&ext4));

        let sparse = [0x3A, 0xFF, 0x26, 0xED, 0, 0];
        assert!(looks_like_sparse(&sparse));
    }

    #[test]
    fn extracts_erofs_images_when_tooling_is_available() {
        let tooling_available = Command::new("mkfs.erofs").arg("--version").output().is_ok()
            && Command::new("fsck.erofs").arg("--version").output().is_ok();
        if !tooling_available {
            return;
        }

        let root = unique_temp("erofs-root");
        let img = unique_temp("system.erofs.img");
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_file(&img);
        fs::create_dir_all(root.join("vendor/lib64")).unwrap();
        fs::write(root.join("vendor/lib64/libsample.so"), b"sample").unwrap();

        let status = Command::new("mkfs.erofs")
            .arg(&img)
            .arg(&root)
            .status()
            .unwrap();
        assert!(status.success(), "mkfs.erofs failed in test setup");

        let extracted = extract_image(&img).unwrap();
        assert!(extracted.join("vendor/lib64/libsample.so").exists());

        let _ = fs::remove_dir_all(extracted);
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_file(&img);
    }
}

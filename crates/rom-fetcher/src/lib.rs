//! Inspect OEM OTA packages and generate selective UI partition extraction scripts.

use std::{
    collections::BTreeMap,
    error::Error,
    fmt, fs,
    io::{self, Read},
    path::{Path, PathBuf},
};

use zip::ZipArchive;

/// Partitions relevant to UI/ROM analysis.
pub const UI_PARTITIONS: [&str; 3] = ["system", "system_ext", "product"];

/// Hardware-only partitions that are skipped by the generated extraction script.
pub const HARDWARE_PARTITIONS: [&str; 4] = ["vendor", "odm", "modem", "boot"];

/// File name written into the requested output directory.
pub const EXTRACT_SCRIPT_NAME: &str = "extract_ui.sh";

const PAYLOAD_ENTRY_NAME: &str = "payload.bin";
const MAX_MANIFEST_SIZE: u64 = 16 * 1024 * 1024;
const MAX_TRANSFER_LIST_SIZE: u64 = 8 * 1024 * 1024;
const DEFAULT_BLOCK_SIZE: u64 = 4096;

const PARTITION_SUFFIXES: [&str; 5] = [
    ".new.dat.br",
    ".new.dat",
    ".transfer.list",
    ".patch.dat",
    ".img",
];

/// Detected OTA package layout.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OtaFormat {
    /// A/B OTA carrying a `payload.bin` archive.
    AbPayload,
    /// Non-A/B block OTA carrying `*.new.dat.br` files.
    NonAbDatBr,
    /// Package does not match either supported layout.
    Unknown,
}

impl OtaFormat {
    /// Human-readable format label.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::AbPayload => "A/B (payload.bin)",
            Self::NonAbDatBr => "non-A/B (*.new.dat.br)",
            Self::Unknown => "unknown",
        }
    }
}

impl fmt::Display for OtaFormat {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// Error returned while inspecting OTA archives or writing scripts.
#[derive(Debug)]
pub enum FetchError {
    Io(io::Error),
    Zip(zip::result::ZipError),
    InvalidOta(String),
}

impl fmt::Display for FetchError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => write!(formatter, "I/O error: {error}"),
            Self::Zip(error) => write!(formatter, "ZIP error: {error}"),
            Self::InvalidOta(message) => write!(formatter, "unsupported OTA package: {message}"),
        }
    }
}

impl Error for FetchError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Io(error) => Some(error),
            Self::Zip(error) => Some(error),
            Self::InvalidOta(_) => None,
        }
    }
}

impl From<io::Error> for FetchError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

impl From<zip::result::ZipError> for FetchError {
    fn from(error: zip::result::ZipError) -> Self {
        Self::Zip(error)
    }
}

/// One ZIP entry from the OTA package.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ZipEntrySummary {
    pub name: String,
    pub uncompressed_size: u64,
    pub compressed_size: u64,
    pub is_dir: bool,
}

/// Size information for one partition discovered in the OTA package.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PartitionUsage {
    pub name: String,
    pub bytes: u64,
    pub source: String,
    pub entries: Vec<String>,
}

/// Result of inspecting an OTA `.zip` package.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Inspection {
    pub path: PathBuf,
    pub format: OtaFormat,
    pub entries: Vec<ZipEntrySummary>,
    pub partitions: Vec<PartitionUsage>,
    pub ui_total_bytes: u64,
    pub hardware_total_bytes: u64,
}

impl Inspection {
    /// Find a partition by exact name.
    pub fn partition(&self, name: &str) -> Option<&PartitionUsage> {
        self.partitions.iter().find(|usage| usage.name == name)
    }

    /// UI partitions in canonical order that are present in the package.
    pub fn present_ui_partitions(&self) -> Vec<&PartitionUsage> {
        UI_PARTITIONS
            .iter()
            .filter_map(|name| self.partition(name))
            .collect()
    }

    /// Hardware partitions in canonical order that are present in the package.
    pub fn present_hardware_partitions(&self) -> Vec<&PartitionUsage> {
        HARDWARE_PARTITIONS
            .iter()
            .filter_map(|name| self.partition(name))
            .collect()
    }

    /// Partitions that are neither UI nor tracked hardware partitions.
    pub fn other_partitions(&self) -> Vec<&PartitionUsage> {
        self.partitions
            .iter()
            .filter(|usage| {
                !UI_PARTITIONS.contains(&usage.name.as_str())
                    && !HARDWARE_PARTITIONS.contains(&usage.name.as_str())
            })
            .collect()
    }
}

/// Output information for a generated extraction script.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GeneratedScript {
    pub path: PathBuf,
    pub format: OtaFormat,
    pub partitions: Vec<String>,
}

/// Inspect an OTA `.zip` archive, list its entries, detect its format, and
/// compute exact partition sizes where the package metadata provides them.
pub fn inspect_ota(path: &Path) -> Result<Inspection, FetchError> {
    let file = fs::File::open(path)?;
    let mut archive = ZipArchive::new(file)?;

    let mut entries = Vec::with_capacity(archive.len());
    let mut payload_entry = None;
    let mut has_new_dat_br = false;
    let mut aggregates: BTreeMap<String, PartitionAggregate> = BTreeMap::new();

    for index in 0..archive.len() {
        let mut entry = archive.by_index(index)?;
        let name = entry.name()?.into_owned();
        let is_dir = entry.is_dir();
        let uncompressed_size = entry.size();
        let compressed_size = entry.compressed_size();

        if !is_dir {
            let file_name = entry_file_name(&name);
            if file_name == PAYLOAD_ENTRY_NAME && payload_entry.is_none() {
                payload_entry = Some(name.clone());
            }
            if file_name.ends_with(".new.dat.br") {
                has_new_dat_br = true;
            }

            if let Some((partition, suffix)) = partition_entry_parts(file_name) {
                let aggregate = aggregates.entry(partition.to_owned()).or_default();
                aggregate.entries.push(name.clone());
                aggregate.archive_bytes = aggregate.archive_bytes.saturating_add(uncompressed_size);

                if suffix == ".transfer.list" {
                    let mut content = String::new();
                    (&mut entry)
                        .take(MAX_TRANSFER_LIST_SIZE)
                        .read_to_string(&mut content)?;
                    if let Some(bytes) = parse_transfer_list_bytes(&content) {
                        aggregate.transfer_list_bytes = Some(bytes);
                    }
                }
            }
        }

        entries.push(ZipEntrySummary {
            name,
            uncompressed_size,
            compressed_size,
            is_dir,
        });
    }

    let format = if payload_entry.is_some() {
        OtaFormat::AbPayload
    } else if has_new_dat_br {
        OtaFormat::NonAbDatBr
    } else {
        OtaFormat::Unknown
    };

    let mut partitions: BTreeMap<String, PartitionUsage> = BTreeMap::new();

    if let Some(payload_name) = &payload_entry {
        if let Some(payload_partitions) = read_payload_partitions(&mut archive, payload_name)? {
            for (name, bytes) in payload_partitions {
                partitions.insert(
                    name.clone(),
                    PartitionUsage {
                        name,
                        bytes,
                        source: "payload manifest".to_owned(),
                        entries: Vec::new(),
                    },
                );
            }
        }
    }

    for (name, aggregate) in aggregates {
        if partitions.contains_key(&name) {
            continue;
        }
        let (bytes, source) = match aggregate.transfer_list_bytes {
            Some(bytes) => (bytes, "transfer.list"),
            None => (aggregate.archive_bytes, "zip entries"),
        };
        partitions.insert(
            name.clone(),
            PartitionUsage {
                name,
                bytes,
                source: source.to_owned(),
                entries: aggregate.entries,
            },
        );
    }

    let partitions: Vec<PartitionUsage> = partitions.into_values().collect();
    let ui_total_bytes = total_for(&partitions, &UI_PARTITIONS);
    let hardware_total_bytes = total_for(&partitions, &HARDWARE_PARTITIONS);

    Ok(Inspection {
        path: path.to_path_buf(),
        format,
        entries,
        partitions,
        ui_total_bytes,
        hardware_total_bytes,
    })
}

/// Generate an optimized shell script that extracts only `system`,
/// `system_ext`, and `product` images into a folder ready for `rom-analyzer`.
pub fn generate_extract_script(
    ota_zip: &Path,
    out_dir: &Path,
) -> Result<GeneratedScript, FetchError> {
    let inspection = inspect_ota(ota_zip)?;
    if inspection.format == OtaFormat::Unknown {
        return Err(FetchError::InvalidOta(format!(
            "{} contains neither payload.bin nor *.new.dat.br entries",
            ota_zip.display()
        )));
    }

    let selected: Vec<String> = inspection
        .present_ui_partitions()
        .into_iter()
        .map(|usage| usage.name.clone())
        .collect();
    let partitions = if selected.is_empty() {
        UI_PARTITIONS
            .iter()
            .map(|partition| (*partition).to_owned())
            .collect()
    } else {
        selected
    };

    let ota_absolute = fs::canonicalize(ota_zip)?;
    let script = match inspection.format {
        OtaFormat::AbPayload => render_ab_script(&inspection, &ota_absolute, &partitions),
        OtaFormat::NonAbDatBr => render_non_ab_script(&inspection, &ota_absolute, &partitions),
        OtaFormat::Unknown => unreachable!("unknown OTA format handled above"),
    };

    fs::create_dir_all(out_dir)?;
    let script_path = out_dir.join(EXTRACT_SCRIPT_NAME);
    fs::write(&script_path, script)?;
    make_executable(&script_path)?;

    Ok(GeneratedScript {
        path: script_path,
        format: inspection.format,
        partitions,
    })
}

#[derive(Default)]
struct PartitionAggregate {
    entries: Vec<String>,
    archive_bytes: u64,
    transfer_list_bytes: Option<u64>,
}

fn total_for(partitions: &[PartitionUsage], names: &[&str]) -> u64 {
    partitions
        .iter()
        .filter(|usage| names.contains(&usage.name.as_str()))
        .fold(0_u64, |total, usage| total.saturating_add(usage.bytes))
}

fn entry_file_name(name: &str) -> &str {
    name.rsplit('/').next().unwrap_or(name)
}

fn partition_entry_parts(file_name: &str) -> Option<(&str, &str)> {
    for suffix in PARTITION_SUFFIXES {
        if let Some(partition) = file_name.strip_suffix(suffix) {
            if !partition.is_empty() {
                return Some((partition, suffix));
            }
        }
    }
    None
}

fn parse_transfer_list_bytes(content: &str) -> Option<u64> {
    let mut lines = content.lines();
    let _version = lines.next()?.trim();
    let total_blocks: u64 = lines.next()?.trim().parse().ok()?;
    if total_blocks == 0 {
        return None;
    }
    total_blocks.checked_mul(DEFAULT_BLOCK_SIZE)
}

fn read_payload_partitions(
    archive: &mut ZipArchive<fs::File>,
    payload_name: &str,
) -> Result<Option<Vec<(String, u64)>>, FetchError> {
    let mut payload = archive.by_name(payload_name)?;
    let mut header = [0_u8; 20];
    if payload.read_exact(&mut header).is_err() {
        return Ok(None);
    }
    if &header[..4] != b"CrAU" {
        return Ok(None);
    }
    let manifest_size = u64::from_be_bytes([
        header[12], header[13], header[14], header[15], header[16], header[17], header[18],
        header[19],
    ]);
    if manifest_size == 0 || manifest_size > MAX_MANIFEST_SIZE {
        return Ok(None);
    }

    let mut manifest = vec![0_u8; manifest_size as usize];
    if payload.read_exact(&mut manifest).is_err() {
        return Ok(None);
    }

    Ok(parse_payload_manifest(&manifest))
}

fn parse_payload_manifest(bytes: &[u8]) -> Option<Vec<(String, u64)>> {
    let mut cursor = ProtoCursor::new(bytes);
    let mut partitions = Vec::new();

    while !cursor.is_empty() {
        let (field, wire_type) = cursor.next_field()?;
        match wire_type {
            WireType::Varint => {
                cursor.read_varint()?;
            }
            WireType::LengthDelimited => {
                let payload = cursor.read_length_delimited()?;
                if field == 13 {
                    if let Some(partition) = parse_partition_update(payload) {
                        partitions.push(partition);
                    }
                }
            }
            WireType::Fixed32 => cursor.skip(4)?,
            WireType::Fixed64 => cursor.skip(8)?,
        }
    }

    if partitions.is_empty() {
        None
    } else {
        Some(partitions)
    }
}

fn parse_partition_update(bytes: &[u8]) -> Option<(String, u64)> {
    let mut cursor = ProtoCursor::new(bytes);
    let mut name = None;
    let mut size = None;

    while !cursor.is_empty() {
        let (field, wire_type) = cursor.next_field()?;
        match wire_type {
            WireType::Varint => {
                cursor.read_varint()?;
            }
            WireType::LengthDelimited => {
                let payload = cursor.read_length_delimited()?;
                match field {
                    1 => name = std::str::from_utf8(payload).ok().map(str::to_owned),
                    7 => size = parse_partition_info_size(payload),
                    _ => {}
                }
            }
            WireType::Fixed32 => cursor.skip(4)?,
            WireType::Fixed64 => cursor.skip(8)?,
        }
    }

    Some((name?, size?))
}

fn parse_partition_info_size(bytes: &[u8]) -> Option<u64> {
    let mut cursor = ProtoCursor::new(bytes);
    while !cursor.is_empty() {
        let (field, wire_type) = cursor.next_field()?;
        match wire_type {
            WireType::Varint => {
                let value = cursor.read_varint()?;
                if field == 1 {
                    return Some(value);
                }
            }
            WireType::LengthDelimited => {
                cursor.read_length_delimited()?;
            }
            WireType::Fixed32 => cursor.skip(4)?,
            WireType::Fixed64 => cursor.skip(8)?,
        }
    }
    None
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WireType {
    Varint,
    Fixed64,
    LengthDelimited,
    Fixed32,
}

struct ProtoCursor<'a> {
    bytes: &'a [u8],
    position: usize,
}

impl<'a> ProtoCursor<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, position: 0 }
    }

    fn is_empty(&self) -> bool {
        self.position >= self.bytes.len()
    }

    fn next_field(&mut self) -> Option<(u64, WireType)> {
        let tag = self.read_varint()?;
        let field = tag >> 3;
        let wire_type = match tag & 0x07 {
            0 => WireType::Varint,
            1 => WireType::Fixed64,
            2 => WireType::LengthDelimited,
            5 => WireType::Fixed32,
            _ => return None,
        };
        Some((field, wire_type))
    }

    fn read_varint(&mut self) -> Option<u64> {
        let mut result = 0_u64;
        let mut shift = 0_u32;
        loop {
            let byte = *self.bytes.get(self.position)?;
            self.position += 1;
            if shift >= 64 || (shift == 63 && (byte & 0x7f) > 1) {
                return None;
            }
            result |= u64::from(byte & 0x7f) << shift;
            if byte & 0x80 == 0 {
                return Some(result);
            }
            shift += 7;
        }
    }

    fn read_length_delimited(&mut self) -> Option<&'a [u8]> {
        let length = usize::try_from(self.read_varint()?).ok()?;
        let end = self.position.checked_add(length)?;
        let payload = self.bytes.get(self.position..end)?;
        self.position = end;
        Some(payload)
    }

    fn skip(&mut self, length: usize) -> Option<()> {
        let end = self.position.checked_add(length)?;
        if end > self.bytes.len() {
            return None;
        }
        self.position = end;
        Some(())
    }
}

fn render_ab_script(inspection: &Inspection, ota_zip: &Path, partitions: &[String]) -> String {
    let payload_entry = inspection
        .entries
        .iter()
        .find(|entry| !entry.is_dir && entry_file_name(&entry.name) == PAYLOAD_ENTRY_NAME)
        .map_or(PAYLOAD_ENTRY_NAME, |entry| entry.name.as_str());
    let partitions_csv = partitions.join(",");
    AB_SCRIPT_TEMPLATE
        .replace("__OTA_ZIP__", &shell_quote(ota_zip))
        .replace("__PAYLOAD_ENTRY__", &shell_quote_str(payload_entry))
        .replace("__UI_PARTITIONS__", &shell_quote_str(&partitions_csv))
        .replace("__PARTITION_LIST__", &partitions_csv)
}

fn render_non_ab_script(inspection: &Inspection, ota_zip: &Path, partitions: &[String]) -> String {
    let mut commands = String::new();
    let mut need_brotli = false;
    let mut need_sdat2img = false;

    for partition in partitions {
        let img_entry = find_partition_entry(inspection, partition, ".img");
        if let Some(entry) = img_entry {
            commands.push_str(&format!(
                "unzip -p \"$OTA_ZIP\" {} > \"$OUT_DIR/{partition}.img\"\n",
                shell_quote_str(&entry)
            ));
            continue;
        }

        let transfer_entry = find_partition_entry(inspection, partition, ".transfer.list");
        let br_entry = find_partition_entry(inspection, partition, ".new.dat.br");
        let dat_entry = find_partition_entry(inspection, partition, ".new.dat");

        if let Some(transfer_entry) = transfer_entry {
            let data_source = if let Some(br_entry) = &br_entry {
                need_brotli = true;
                Some(br_entry.clone())
            } else {
                dat_entry.clone()
            };

            if let Some(data_source) = data_source {
                need_sdat2img = true;
                commands.push_str(&format!(
                    "unzip -p \"$OTA_ZIP\" {} > \"$TMP_DIR/{partition}.transfer.list\"\n",
                    shell_quote_str(&transfer_entry)
                ));
                if br_entry.is_some() {
                    commands.push_str(&format!(
                        "unzip -p \"$OTA_ZIP\" {} > \"$TMP_DIR/{partition}.new.dat.br\"\n",
                        shell_quote_str(&data_source)
                    ));
                    commands.push_str(&format!(
                        "brotli -d -c < \"$TMP_DIR/{partition}.new.dat.br\" > \"$TMP_DIR/{partition}.new.dat\"\n"
                    ));
                } else {
                    commands.push_str(&format!(
                        "unzip -p \"$OTA_ZIP\" {} > \"$TMP_DIR/{partition}.new.dat\"\n",
                        shell_quote_str(&data_source)
                    ));
                }
                commands.push_str(&format!(
                    "rm -f \"$OUT_DIR/{partition}.img\"\n\
                     sdat2img \"$TMP_DIR/{partition}.transfer.list\" \"$TMP_DIR/{partition}.new.dat\" \"$OUT_DIR/{partition}.img\"\n"
                ));
                continue;
            }
        }

        if let Some(br_entry) = br_entry {
            need_brotli = true;
            commands.push_str(&format!(
                "unzip -p \"$OTA_ZIP\" {} > \"$TMP_DIR/{partition}.new.dat.br\"\n\
                 brotli -d -c < \"$TMP_DIR/{partition}.new.dat.br\" > \"$OUT_DIR/{partition}.new.dat\"\n",
                shell_quote_str(&br_entry)
            ));
        } else if let Some(dat_entry) = dat_entry {
            commands.push_str(&format!(
                "unzip -p \"$OTA_ZIP\" {} > \"$OUT_DIR/{partition}.new.dat\"\n",
                shell_quote_str(&dat_entry)
            ));
        }
    }

    let mut tool_checks = String::from("require_tool unzip\n");
    if need_brotli {
        tool_checks.push_str("require_tool brotli\n");
    }
    if need_sdat2img {
        tool_checks.push_str("require_tool sdat2img\n");
    }

    NON_AB_SCRIPT_TEMPLATE
        .replace("__OTA_ZIP__", &shell_quote(ota_zip))
        .replace("__TOOL_CHECKS__", &tool_checks)
        .replace("__COMMANDS__", &commands)
        .replace("__PARTITION_LIST__", &partitions.join(", "))
}

fn find_partition_entry(inspection: &Inspection, partition: &str, suffix: &str) -> Option<String> {
    let expected = format!("{partition}{suffix}");
    inspection
        .entries
        .iter()
        .find(|entry| !entry.is_dir && entry_file_name(&entry.name) == expected)
        .map(|entry| entry.name.clone())
}

fn shell_quote(path: &Path) -> String {
    shell_quote_str(&path.to_string_lossy())
}

fn shell_quote_str(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

fn make_executable(path: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut permissions = fs::metadata(path)?.permissions();
        permissions.set_mode(0o755);
        fs::set_permissions(path, permissions)?;
    }
    #[cfg(not(unix))]
    {
        let _ = path;
    }
    Ok(())
}

const AB_SCRIPT_TEMPLATE: &str = r#"#!/usr/bin/env bash
# Generated by rom-fetcher for an A/B OTA package.
# Extracts ONLY UI partitions into a folder ready for rom-analyzer.
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
OUT_DIR="${1:-$SCRIPT_DIR}"
OTA_ZIP=__OTA_ZIP__
PAYLOAD_ENTRY=__PAYLOAD_ENTRY__
UI_PARTITIONS=__UI_PARTITIONS__

require_tool() {
    if ! command -v "$1" >/dev/null 2>&1; then
        echo "error: required tool '$1' was not found in PATH" >&2
        exit 1
    fi
}

require_tool unzip
require_tool payload-dumper-go

mkdir -p "$OUT_DIR"
TMP_DIR="$(mktemp -d "${TMPDIR:-/tmp}/rom-fetcher-payload.XXXXXX")"
trap 'rm -rf "$TMP_DIR"' EXIT

unzip -p "$OTA_ZIP" "$PAYLOAD_ENTRY" > "$TMP_DIR/payload.bin"
payload-dumper-go -p "$UI_PARTITIONS" -o "$OUT_DIR" "$TMP_DIR/payload.bin"

echo "Extracted UI partitions (__PARTITION_LIST__) into $OUT_DIR"
echo "Ready for rom-analyzer: rom-analyzer --output-dir \"$OUT_DIR/report\" \"$OUT_DIR\""
"#;

const NON_AB_SCRIPT_TEMPLATE: &str = r#"#!/usr/bin/env bash
# Generated by rom-fetcher for a non-A/B block OTA package.
# Extracts ONLY UI partitions into a folder ready for rom-analyzer.
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
OUT_DIR="${1:-$SCRIPT_DIR}"
OTA_ZIP=__OTA_ZIP__

require_tool() {
    if ! command -v "$1" >/dev/null 2>&1; then
        echo "error: required tool '$1' was not found in PATH" >&2
        exit 1
    fi
}

__TOOL_CHECKS__
mkdir -p "$OUT_DIR"
TMP_DIR="$(mktemp -d "${TMPDIR:-/tmp}/rom-fetcher-ota.XXXXXX")"
trap 'rm -rf "$TMP_DIR"' EXIT

__COMMANDS__
echo "Extracted UI partitions (__PARTITION_LIST__) into $OUT_DIR"
echo "Ready for rom-analyzer: rom-analyzer --output-dir \"$OUT_DIR/report\" \"$OUT_DIR\""
"#;

#[cfg(test)]
mod tests {
    use super::{
        HARDWARE_PARTITIONS, OtaFormat, UI_PARTITIONS, generate_extract_script, inspect_ota,
    };
    use std::{
        fs::{self, File},
        io::Write,
        path::{Path, PathBuf},
    };
    use tempfile::tempdir;
    use zip::{ZipWriter, write::SimpleFileOptions};

    fn write_zip(dir: &Path, name: &str, entries: &[(&str, Vec<u8>)]) -> PathBuf {
        let path = dir.join(name);
        let file = File::create(&path).unwrap();
        let mut archive = ZipWriter::new(file);
        for (entry_name, bytes) in entries {
            archive
                .start_file(*entry_name, SimpleFileOptions::default())
                .unwrap();
            archive.write_all(bytes).unwrap();
        }
        archive.finish().unwrap();
        path
    }

    fn encode_varint(mut value: u64) -> Vec<u8> {
        let mut bytes = Vec::new();
        loop {
            let mut byte = (value & 0x7f) as u8;
            value >>= 7;
            if value != 0 {
                byte |= 0x80;
            }
            bytes.push(byte);
            if value == 0 {
                return bytes;
            }
        }
    }

    fn encode_varint_field(field: u64, value: u64) -> Vec<u8> {
        let mut bytes = encode_varint(field << 3);
        bytes.extend(encode_varint(value));
        bytes
    }

    fn encode_len_field(field: u64, payload: &[u8]) -> Vec<u8> {
        let mut bytes = encode_varint((field << 3) | 2);
        bytes.extend(encode_varint(payload.len() as u64));
        bytes.extend_from_slice(payload);
        bytes
    }

    fn build_payload_bin(partitions: &[(&str, u64)]) -> Vec<u8> {
        let mut manifest = Vec::new();
        for (name, size) in partitions {
            let info = encode_varint_field(1, *size);
            let mut update = encode_len_field(1, name.as_bytes());
            update.extend(encode_len_field(7, &info));
            manifest.extend(encode_len_field(13, &update));
        }

        let mut payload = Vec::from(&b"CrAU"[..]);
        payload.extend_from_slice(&2_u64.to_be_bytes());
        payload.extend_from_slice(&(manifest.len() as u64).to_be_bytes());
        payload.extend_from_slice(&manifest);
        payload.extend_from_slice(&0_u32.to_be_bytes());
        payload
    }

    fn transfer_list(blocks: u64) -> Vec<u8> {
        format!("4\n{blocks}\n0\n").into_bytes()
    }

    #[test]
    fn inspects_ab_payload_ota_and_generates_selective_script() {
        let temp = tempdir().unwrap();
        let payload = build_payload_bin(&[
            ("system", 4096),
            ("system_ext", 512),
            ("product", 1024),
            ("vendor", 8192),
            ("odm", 256),
            ("modem", 128),
            ("boot", 64),
            ("vendor_dlkm", 2048),
        ]);
        let zip_path = write_zip(
            temp.path(),
            "ab-ota.zip",
            &[
                ("META-INF/com/android/metadata", b"ota-type=AB\n".to_vec()),
                ("payload.bin", payload),
                ("payload_properties.txt", b"FILE_SIZE=1234\n".to_vec()),
            ],
        );

        let inspection = inspect_ota(&zip_path).unwrap();
        assert_eq!(inspection.format, OtaFormat::AbPayload);
        assert!(
            inspection
                .entries
                .iter()
                .any(|entry| entry.name == "payload.bin")
        );
        assert_eq!(inspection.ui_total_bytes, 4096 + 512 + 1024);
        assert_eq!(inspection.hardware_total_bytes, 8192 + 256 + 128 + 64);

        let system = inspection.partition("system").unwrap();
        assert_eq!(system.bytes, 4096);
        assert_eq!(system.source, "payload manifest");
        assert_eq!(inspection.partition("vendor").unwrap().bytes, 8192);

        let out_dir = temp.path().join("ready-rom");
        let generated = generate_extract_script(&zip_path, &out_dir).unwrap();
        assert_eq!(generated.format, OtaFormat::AbPayload);
        assert_eq!(generated.partitions, UI_PARTITIONS);
        assert!(generated.path.is_file());

        let script = fs::read_to_string(&generated.path).unwrap();
        assert!(script.contains("payload-dumper-go"));
        assert!(script.contains("-p \"$UI_PARTITIONS\""));
        assert!(script.contains("UI_PARTITIONS='system,system_ext,product'"));
        for hardware_partition in HARDWARE_PARTITIONS {
            assert!(!script.contains(&format!("{hardware_partition}.img")));
            assert!(!script.contains(&format!("\"{hardware_partition}\"")));
        }
        assert!(script.contains(&format!("OTA_ZIP='{}'", zip_path.display())));
    }

    #[test]
    fn inspects_non_ab_dat_br_ota_and_generates_selective_script() {
        let temp = tempdir().unwrap();
        let zip_path = write_zip(
            temp.path(),
            "non-ab-ota.zip",
            &[
                ("system.new.dat.br", vec![b's'; 100]),
                ("system.transfer.list", transfer_list(8)),
                ("system_ext.new.dat.br", vec![b'e'; 120]),
                ("system_ext.transfer.list", transfer_list(2)),
                ("product.new.dat.br", vec![b'p'; 80]),
                ("product.transfer.list", transfer_list(1)),
                ("vendor.new.dat.br", vec![b'v'; 500]),
                ("vendor.transfer.list", transfer_list(10)),
                ("odm.new.dat.br", vec![b'o'; 400]),
                ("modem.img", vec![b'm'; 50]),
                ("boot.img", vec![b'b'; 60]),
            ],
        );

        let inspection = inspect_ota(&zip_path).unwrap();
        assert_eq!(inspection.format, OtaFormat::NonAbDatBr);
        assert_eq!(inspection.ui_total_bytes, (8 + 2 + 1) * 4096);
        assert_eq!(inspection.hardware_total_bytes, 10 * 4096 + 400 + 50 + 60);
        assert_eq!(
            inspection.partition("system").unwrap().source,
            "transfer.list"
        );
        assert_eq!(inspection.partition("odm").unwrap().source, "zip entries");
        assert_eq!(inspection.partition("boot").unwrap().bytes, 60);

        let out_dir = temp.path().join("ready-rom");
        let generated = generate_extract_script(&zip_path, &out_dir).unwrap();
        assert_eq!(generated.format, OtaFormat::NonAbDatBr);
        assert_eq!(generated.partitions, UI_PARTITIONS);
        assert!(generated.path.is_file());

        let script = fs::read_to_string(&generated.path).unwrap();
        assert!(script.contains("require_tool brotli"));
        assert!(script.contains("require_tool sdat2img"));
        for partition in UI_PARTITIONS {
            assert!(script.contains(&format!("{partition}.new.dat.br")));
            assert!(script.contains("sdat2img"));
            assert!(script.contains(&format!("\"$OUT_DIR/{partition}.img\"")));
        }
        for hardware_partition in HARDWARE_PARTITIONS {
            assert!(!script.contains(&format!("{hardware_partition}.new.dat.br")));
            assert!(!script.contains(&format!("{hardware_partition}.img")));
        }
        assert!(script.contains(&format!("OTA_ZIP='{}'", zip_path.display())));
    }

    #[test]
    fn reports_unknown_format_and_refuses_script_generation() {
        let temp = tempdir().unwrap();
        let zip_path = write_zip(
            temp.path(),
            "plain.zip",
            &[("README.txt", b"not an ota".to_vec())],
        );

        let inspection = inspect_ota(&zip_path).unwrap();
        assert_eq!(inspection.format, OtaFormat::Unknown);
        assert!(inspection.partitions.is_empty());
        assert!(generate_extract_script(&zip_path, &temp.path().join("out")).is_err());
    }
}

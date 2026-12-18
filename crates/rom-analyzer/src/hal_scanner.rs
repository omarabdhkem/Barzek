use std::{error::Error, fs, path::Path};

use serde::{Deserialize, Serialize};

const HAL_PREFIXES: [(&str, &str); 3] = [
    ("vendor.xiaomi.", "xiaomi"),
    ("vendor.oplus.", "oplus"),
    ("vendor.samsung.", "samsung"),
];

/// An OEM hardware service declared in a VINTF manifest, compatibility matrix, or init `.rc`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HalService {
    pub name: String,
    pub vendor: String,
    pub source: String,
    pub file_kind: String,
}

/// Return true for files that may declare OEM HAL services.
pub fn is_hal_file(path: &Path) -> bool {
    hal_file_kind(path).is_some()
}

/// Classify a HAL descriptor file by its file name/extension.
pub fn hal_file_kind(path: &Path) -> Option<&'static str> {
    let file_name = path.file_name().and_then(|name| name.to_str())?;
    match file_name {
        "manifest.xml" => Some("manifest"),
        "compatibility_matrix.xml" => Some("compatibility_matrix"),
        _ if file_name.to_ascii_lowercase().ends_with(".rc") => Some("rc"),
        _ => None,
    }
}

/// Read a HAL descriptor file and extract OEM service declarations from it.
pub fn scan_hal_file(path: &Path) -> Result<Vec<HalService>, Box<dyn Error>> {
    let Some(file_kind) = hal_file_kind(path) else {
        return Ok(Vec::new());
    };
    let bytes = fs::read(path)?;
    let text = String::from_utf8_lossy(&bytes);
    Ok(scan_hal_text(&path.display().to_string(), file_kind, &text))
}

/// Extract OEM service declarations from manifest/matrix XML or init `.rc` text.
pub fn scan_hal_text(source: &str, file_kind: &str, text: &str) -> Vec<HalService> {
    let mut services = Vec::new();
    if file_kind == "rc" {
        for line in text.lines() {
            let trimmed = line.trim();
            if trimmed.starts_with('#') {
                continue;
            }
            let mut tokens = trimmed.split_whitespace();
            if tokens.next() != Some("service") {
                continue;
            }
            let Some(name) = tokens.next() else {
                continue;
            };
            if let Some((vendor, _)) = vendor_for_service(name) {
                push_service(&mut services, name, vendor, source, file_kind);
            }
        }
        return services;
    }

    for (prefix, vendor) in HAL_PREFIXES {
        for (index, _) in text.match_indices(prefix) {
            if !is_token_boundary_before(text, index) {
                continue;
            }
            let rest = &text[index..];
            let end = rest
                .char_indices()
                .find(|(_, ch)| !is_service_char(*ch))
                .map_or(rest.len(), |(position, _)| position);
            let name = rest[..end].trim_end_matches(['.', ',', ':', '/', '-']);
            if name.len() > prefix.len() {
                push_service(&mut services, name, vendor, source, file_kind);
            }
        }
    }

    services
}

fn vendor_for_service(name: &str) -> Option<(&'static str, &str)> {
    HAL_PREFIXES
        .iter()
        .find(|(prefix, _)| name.starts_with(prefix))
        .map(|(prefix, vendor)| (*vendor, *prefix))
}

fn push_service(
    services: &mut Vec<HalService>,
    name: &str,
    vendor: &str,
    source: &str,
    file_kind: &str,
) {
    if services.iter().any(|service| service.name == name) {
        return;
    }
    services.push(HalService {
        name: name.to_owned(),
        vendor: vendor.to_owned(),
        source: source.to_owned(),
        file_kind: file_kind.to_owned(),
    });
}

fn is_token_boundary_before(text: &str, index: usize) -> bool {
    text[..index]
        .chars()
        .next_back()
        .is_none_or(|ch| !(ch.is_ascii_alphanumeric() || matches!(ch, '_' | '.' | '-')))
}

fn is_service_char(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || matches!(ch, '_' | '.' | '-' | '@' | '/' | ':')
}

#[cfg(test)]
mod tests {
    use super::{hal_file_kind, scan_hal_text};
    use std::path::Path;

    #[test]
    fn classifies_hal_descriptor_files() {
        assert_eq!(hal_file_kind(Path::new("manifest.xml")), Some("manifest"));
        assert_eq!(
            hal_file_kind(Path::new("compatibility_matrix.xml")),
            Some("compatibility_matrix")
        );
        assert_eq!(
            hal_file_kind(Path::new("vendor.xiaomi.hardware.foo.rc")),
            Some("rc")
        );
        assert_eq!(hal_file_kind(Path::new("libfoo.so")), None);
    }

    #[test]
    fn extracts_services_from_manifest_without_duplicates() {
        let xml = r#"
            <manifest version="1.0">
              <hal format="aidl">
                <name>vendor.xiaomi.hardware.camera@1.0</name>
                <fqname>vendor.xiaomi.hardware.camera@1.0::ICamera/default</fqname>
              </hal>
              <hal format="aidl">
                <name>vendor.oplus.hardware.charging@1.0</name>
              </hal>
            </manifest>
        "#;

        let services = scan_hal_text("/vendor/etc/vintf/manifest.xml", "manifest", xml);

        assert!(services.iter().any(|service| service.name
            == "vendor.xiaomi.hardware.camera@1.0::ICamera/default"
            && service.vendor == "xiaomi"));
        assert!(services.iter().any(
            |service| service.name == "vendor.xiaomi.hardware.camera@1.0"
                && service.vendor == "xiaomi"
        ));
        assert!(services.iter().any(|service| service.name
            == "vendor.oplus.hardware.charging@1.0"
            && service.vendor == "oplus"));
        assert_eq!(
            services
                .iter()
                .filter(|service| service.name == "vendor.xiaomi.hardware.camera@1.0")
                .count(),
            1
        );
    }

    #[test]
    fn extracts_service_names_from_init_rc() {
        let rc = r#"
            service vendor.samsung.hardware.health /vendor/bin/hw/vendor.samsung.hardware.health
                class hal
                user system

            # service vendor.xiaomi.commented /vendor/bin/foo
            service vendor.xiaomi.hardware.fingerprint /vendor/bin/hw/vendor.xiaomi.hardware.fingerprint
                class hal
        "#;

        let services = scan_hal_text("/vendor/etc/init/hw/init.vendor.rc", "rc", rc);

        assert_eq!(
            services
                .iter()
                .map(|service| service.name.as_str())
                .collect::<Vec<_>>(),
            [
                "vendor.samsung.hardware.health",
                "vendor.xiaomi.hardware.fingerprint"
            ]
        );
        assert!(services.iter().all(|service| service.file_kind == "rc"));
    }
}

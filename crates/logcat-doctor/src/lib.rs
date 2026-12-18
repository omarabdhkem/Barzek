use std::{collections::BTreeMap, io::BufRead, sync::OnceLock};

use regex::Regex;
use serde::Serialize;

const MAX_EVIDENCE_PER_DIAGNOSTIC: usize = 5;

#[derive(Debug, Serialize)]
pub struct Report {
    pub log_file: String,
    pub diagnostics: Vec<Diagnostic>,
}

#[derive(Debug, Serialize)]
pub struct Diagnostic {
    pub signature: String,
    pub summary: String,
    pub evidence: Vec<Evidence>,
    pub details: BTreeMap<String, String>,
    pub recommendation: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code_snippet: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct Evidence {
    pub line: usize,
    pub text: String,
}

pub fn analyze_log<R: BufRead>(reader: R, log_file: impl Into<String>) -> std::io::Result<Report> {
    let mut diagnostics = Vec::new();

    for (index, line) in reader.lines().enumerate() {
        let line = line?;
        let line_number = index + 1;

        if line.contains("UnsatisfiedLinkError")
            || line.contains("dlopen failed")
            || line.contains("cannot locate symbol")
            || line.contains("undefined symbol")
        {
            let diagnostic = get_or_add(
                &mut diagnostics,
                "missing_native_library_or_symbol",
                "Native library or C-ABI symbol is unavailable",
                "Provide the missing ARM64 library or symbol through a proxy-bridge wrapper, then verify the wrapper exports the expected C ABI.",
            );
            add_evidence(diagnostic, line_number, &line);
            if let Some(library) = capture(LIBRARY_REGEX.get_or_init(library_regex), &line, 1) {
                diagnostic
                    .details
                    .entry("missing_library".to_owned())
                    .or_insert(library);
            }
            if let Some(symbol) = capture(SYMBOL_REGEX.get_or_init(symbol_regex), &line, 1) {
                diagnostic
                    .details
                    .entry("missing_symbol".to_owned())
                    .or_insert(symbol);
            }
        }

        if line.contains("Waiting for service") || line.contains("NoSuchElementException") {
            let diagnostic = get_or_add(
                &mut diagnostics,
                "missing_oem_hardware_service",
                "OEM hardware service is missing",
                "Register a service implementation in hal-mocks. The generated snippet uses its HalService interface and returns a safe unavailable response.",
            );
            add_evidence(diagnostic, line_number, &line);
            if let Some(service) = capture(SERVICE_REGEX.get_or_init(service_regex), &line, 1) {
                diagnostic
                    .details
                    .entry("service".to_owned())
                    .or_insert_with(|| service.clone());
                if diagnostic.code_snippet.is_none() {
                    diagnostic.code_snippet = Some(service_stub(&service));
                }
            }
        }

        if line.contains("SIGILL") {
            let diagnostic = get_or_add(
                &mut diagnostics,
                "unsupported_cpu_instruction",
                "Illegal instruction encountered by the ARM64 translation path",
                "Inspect the reported program-counter offset in Digitalis/Berberis and add or correct support for the ARM64 instruction at that location.",
            );
            add_evidence(diagnostic, line_number, &line);
            if let Some(offset) = capture(OFFSET_REGEX.get_or_init(offset_regex), &line, 1) {
                diagnostic
                    .details
                    .entry("instruction_offset".to_owned())
                    .or_insert(offset);
            }
        }

        if line.contains("NoSuchMethodError") || line.contains("ClassNotFoundException") {
            let diagnostic = get_or_add(
                &mut diagnostics,
                "missing_oem_framework_api",
                "OEM framework class or method is unavailable",
                "Locate the OEM framework JAR containing the missing API and add it as an oem-runner overlay; verify the overlay is visible to the affected process.",
            );
            add_evidence(diagnostic, line_number, &line);
            if let Some(class) = capture(CLASS_REGEX.get_or_init(class_regex), &line, 1) {
                diagnostic
                    .details
                    .entry("missing_class".to_owned())
                    .or_insert(class);
            }
            if let Some(jar) = capture(JAR_REGEX.get_or_init(jar_regex), &line, 1) {
                diagnostic
                    .details
                    .entry("framework_jar".to_owned())
                    .or_insert(jar);
            }
        }
    }

    for diagnostic in diagnostics.iter_mut() {
        if diagnostic.signature == "missing_oem_framework_api"
            && !diagnostic.details.contains_key("framework_jar")
        {
            diagnostic.details.insert(
                "framework_jar".to_owned(),
                "framework.jar or OEM framework extension JAR".to_owned(),
            );
        }
    }

    Ok(Report {
        log_file: log_file.into(),
        diagnostics,
    })
}

fn get_or_add<'a>(
    diagnostics: &'a mut Vec<Diagnostic>,
    signature: &str,
    summary: &str,
    recommendation: &str,
) -> &'a mut Diagnostic {
    if let Some(index) = diagnostics
        .iter()
        .position(|diagnostic| diagnostic.signature == signature)
    {
        return &mut diagnostics[index];
    }

    diagnostics.push(Diagnostic {
        signature: signature.to_owned(),
        summary: summary.to_owned(),
        evidence: Vec::new(),
        details: BTreeMap::new(),
        recommendation: recommendation.to_owned(),
        code_snippet: None,
    });
    diagnostics.last_mut().expect("diagnostic was just added")
}

fn add_evidence(diagnostic: &mut Diagnostic, line_number: usize, line: &str) {
    if diagnostic.evidence.len() < MAX_EVIDENCE_PER_DIAGNOSTIC {
        diagnostic.evidence.push(Evidence {
            line: line_number,
            text: line.to_owned(),
        });
    }
}

fn capture(regex: &Regex, line: &str, group: usize) -> Option<String> {
    regex
        .captures(line)
        .and_then(|captures| captures.get(group))
        .map(|capture| {
            capture
                .as_str()
                .trim_end_matches([':', ',', ';'])
                .to_owned()
        })
}

fn service_stub(service: &str) -> String {
    let type_name = service
        .split(['.', '/', '-'])
        .filter(|part| !part.is_empty())
        .map(|part| {
            let mut chars = part.chars();
            chars
                .next()
                .map(|first| first.to_uppercase().collect::<String>() + chars.as_str())
                .unwrap_or_default()
        })
        .collect::<String>();
    let type_name = if type_name.is_empty() {
        "MissingService".to_owned()
    } else {
        format!("{}Mock", type_name)
    };

    format!(
        "#[derive(Default)]\npub struct {type_name};\n\nimpl HalService for {type_name} {{\n    fn descriptor(&self) -> &'static str {{\n        \"{service}\"\n    }}\n\n    fn transact(&self, _request: &str) -> String {{\n        \"unavailable\".to_owned()\n    }}\n}}"
    )
}

static LIBRARY_REGEX: OnceLock<Regex> = OnceLock::new();
static SYMBOL_REGEX: OnceLock<Regex> = OnceLock::new();
static SERVICE_REGEX: OnceLock<Regex> = OnceLock::new();
static OFFSET_REGEX: OnceLock<Regex> = OnceLock::new();
static CLASS_REGEX: OnceLock<Regex> = OnceLock::new();
static JAR_REGEX: OnceLock<Regex> = OnceLock::new();

fn library_regex() -> Regex {
    Regex::new(r#"(?i)(?:library|file)\s+["']?([^ "'<>]+\.so)"#).expect("valid library regex")
}

fn symbol_regex() -> Regex {
    Regex::new(r#"(?i)(?:cannot locate symbol|undefined symbol)\s*:?\s*['"]?([^'"\s]+)"#)
        .expect("valid symbol regex")
}

fn service_regex() -> Regex {
    Regex::new(r"(?i)(vendor\.[A-Za-z0-9_./-]+)").expect("valid service regex")
}

fn offset_regex() -> Regex {
    Regex::new(r"(?i)(?:\bpc\b|\boffset\b|instruction(?: pointer)?(?: at)?)\s*(?:=|:)?\s*(0x[0-9a-f]+|[0-9a-f]{6,})")
        .expect("valid offset regex")
}

fn class_regex() -> Regex {
    Regex::new(r"(?:ClassNotFoundException:\s*|NoSuchMethodError:\s*)([A-Za-z0-9_$.]+)")
        .expect("valid class regex")
}

fn jar_regex() -> Regex {
    Regex::new(r"([A-Za-z0-9_./-]+\.jar)").expect("valid jar regex")
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::{analyze_log, service_stub};

    #[test]
    fn identifies_missing_library_and_c_abi_symbol() {
        let report = analyze_log(
            Cursor::new(
                "E AndroidRuntime: java.lang.UnsatisfiedLinkError: dlopen failed: library \"libvendor.camera.so\" not found\n\
                 E linker: cannot locate symbol \"oem_camera_init\"\n",
            ),
            "native-crash.log",
        )
        .unwrap();

        assert_eq!(report.diagnostics.len(), 1);
        assert_eq!(
            report.diagnostics[0].signature,
            "missing_native_library_or_symbol"
        );
        assert_eq!(
            report.diagnostics[0].details.get("missing_library"),
            Some(&"libvendor.camera.so".to_owned())
        );
        assert_eq!(
            report.diagnostics[0].details.get("missing_symbol"),
            Some(&"oem_camera_init".to_owned())
        );
        assert!(
            report.diagnostics[0]
                .recommendation
                .contains("proxy-bridge")
        );
    }

    #[test]
    fn builds_hal_stub_for_waiting_vendor_service() {
        let report = analyze_log(
            Cursor::new(
                "W ServiceManager: Waiting for service vendor.oem.hardware.fastcharge/default\n",
            ),
            "hal-crash.log",
        )
        .unwrap();

        let diagnostic = &report.diagnostics[0];
        assert_eq!(diagnostic.signature, "missing_oem_hardware_service");
        assert_eq!(
            diagnostic.details.get("service"),
            Some(&"vendor.oem.hardware.fastcharge/default".to_owned())
        );
        let snippet = diagnostic.code_snippet.as_deref().unwrap();
        assert!(snippet.contains("impl HalService for VendorOemHardwareFastchargeDefaultMock"));
        assert!(snippet.contains("\"vendor.oem.hardware.fastcharge/default\""));
        assert!(snippet.contains("\"unavailable\".to_owned()"));
    }

    #[test]
    fn extracts_sigill_instruction_offset() {
        let report = analyze_log(
            Cursor::new(
                "Fatal signal 4 (SIGILL), code 1, fault addr 0x1234; pc 0000007f00abcdef\n",
            ),
            "jit-crash.log",
        )
        .unwrap();

        assert_eq!(
            report.diagnostics[0].signature,
            "unsupported_cpu_instruction"
        );
        assert_eq!(
            report.diagnostics[0].details.get("instruction_offset"),
            Some(&"0000007f00abcdef".to_owned())
        );
        assert!(
            report.diagnostics[0]
                .recommendation
                .contains("Digitalis/Berberis")
        );
    }

    #[test]
    fn flags_missing_framework_class_and_jar() {
        let report = analyze_log(
            Cursor::new(
                "E AndroidRuntime: java.lang.ClassNotFoundException: com.oem.camera.Feature\n\
                 E AndroidRuntime: NoSuchMethodError: com.oem.camera.Feature.open() in /system/framework/oem-camera.jar\n",
            ),
            "framework-crash.log",
        )
        .unwrap();

        let diagnostic = &report.diagnostics[0];
        assert_eq!(diagnostic.signature, "missing_oem_framework_api");
        assert_eq!(
            diagnostic.details.get("missing_class"),
            Some(&"com.oem.camera.Feature".to_owned())
        );
        assert_eq!(
            diagnostic.details.get("framework_jar"),
            Some(&"/system/framework/oem-camera.jar".to_owned())
        );
        assert!(diagnostic.recommendation.contains("oem-runner"));
    }

    #[test]
    fn caps_evidence_and_returns_empty_diagnostics_for_clean_logs() {
        let noisy = (0..8)
            .map(|_| "E linker: dlopen failed: library \"libmissing.so\" not found\n")
            .collect::<String>();
        let report = analyze_log(Cursor::new(noisy), "noisy.log").unwrap();
        assert_eq!(report.diagnostics[0].evidence.len(), 5);

        let clean = analyze_log(Cursor::new("I boot: system ready\n"), "clean.log").unwrap();
        assert!(clean.diagnostics.is_empty());
    }

    #[test]
    fn emits_snippet_with_expected_hal_mocks_trait_shape() {
        let snippet = service_stub("vendor.oem.hardware.sensors/default");
        assert!(snippet.contains("fn descriptor(&self) -> &'static str"));
        assert!(snippet.contains("fn transact(&self, _request: &str) -> String"));
    }
}

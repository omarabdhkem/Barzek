use std::{
    error::Error,
    fmt, fs,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

use crate::hal_scanner::HalService;

/// Portability classification assigned to every discovered artifact.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Classification {
    /// Already host-compatible (x86_64 ELF or pure Java/DEX APK).
    DirectPort,
    /// ARM64/ARM code that must run through an ARM64 translation layer.
    TranslateArm64,
    /// Needs a proxy/bridge because an OEM HAL dependency could not be resolved.
    ProxyRequired,
    /// OEM HAL service that needs a mock/stub implementation.
    MockHalNeeded,
}

impl Classification {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::DirectPort => "DIRECT_PORT",
            Self::TranslateArm64 => "TRANSLATE_ARM64",
            Self::ProxyRequired => "PROXY_REQUIRED",
            Self::MockHalNeeded => "MOCK_HAL_NEEDED",
        }
    }
}

impl fmt::Display for Classification {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Aggregate counts for each classification.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Summary {
    pub total_files: usize,
    pub direct_port: usize,
    pub translate_arm64: usize,
    pub proxy_required: usize,
    pub mock_hal_needed: usize,
}

/// One discovered ELF, APK, or HAL descriptor file and its bridge plan entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FilePlan {
    pub path: String,
    pub kind: String,
    pub classification: Classification,
    pub reason: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub architecture: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dependencies: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub vendor_libraries: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub missing_oem_hals: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub native_libraries: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub has_arm64_native_libs: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub is_pure_java_dex: Option<bool>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hal_services: Vec<String>,
}

/// Machine-readable bridge plan serialized to `bridge-plan.json`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct BridgePlan {
    pub schema_version: u32,
    pub summary: Summary,
    pub files: Vec<FilePlan>,
    pub hal_services: Vec<HalService>,
    pub vendor_libraries: Vec<String>,
}

impl BridgePlan {
    pub fn new(
        mut files: Vec<FilePlan>,
        mut hal_services: Vec<HalService>,
        mut vendor_libraries: Vec<String>,
    ) -> Self {
        files.sort_by(|left, right| {
            left.path
                .cmp(&right.path)
                .then_with(|| left.kind.cmp(&right.kind))
        });
        hal_services.sort_by(|left, right| {
            left.name
                .cmp(&right.name)
                .then_with(|| left.source.cmp(&right.source))
        });
        vendor_libraries.sort();
        vendor_libraries.dedup();

        let mut summary = Summary {
            total_files: files.len(),
            ..Summary::default()
        };
        for file in &files {
            match file.classification {
                Classification::DirectPort => summary.direct_port += 1,
                Classification::TranslateArm64 => summary.translate_arm64 += 1,
                Classification::ProxyRequired => summary.proxy_required += 1,
                Classification::MockHalNeeded => summary.mock_hal_needed += 1,
            }
        }

        Self {
            schema_version: 1,
            summary,
            files,
            hal_services,
            vendor_libraries,
        }
    }
}

/// Paths of the report files written to disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReportPaths {
    pub json: PathBuf,
    pub markdown: PathBuf,
}

/// Write `bridge-plan.json` and `BRIDGE_REPORT.md` into `output_dir`.
pub fn write_reports(plan: &BridgePlan, output_dir: &Path) -> Result<ReportPaths, Box<dyn Error>> {
    fs::create_dir_all(output_dir)?;

    let json_path = output_dir.join("bridge-plan.json");
    let markdown_path = output_dir.join("BRIDGE_REPORT.md");

    fs::write(&json_path, render_json(plan)?)?;
    fs::write(&markdown_path, render_markdown(plan))?;

    Ok(ReportPaths {
        json: json_path,
        markdown: markdown_path,
    })
}

/// Render the bridge plan as pretty-printed JSON.
pub fn render_json(plan: &BridgePlan) -> Result<String, Box<dyn Error>> {
    let mut json = serde_json::to_string_pretty(plan)?;
    json.push('\n');
    Ok(json)
}

/// Render the bridge plan as a Markdown report.
pub fn render_markdown(plan: &BridgePlan) -> String {
    let mut output = String::new();
    output.push_str("# Android OEM Bridge Report\n\n");
    output.push_str("Generated by `rom-analyzer`.\n\n");

    output.push_str("## Summary\n\n");
    output.push_str("| Classification | Count |\n");
    output.push_str("| --- | ---: |\n");
    output.push_str(&format!(
        "| `DIRECT_PORT` | {} |\n",
        plan.summary.direct_port
    ));
    output.push_str(&format!(
        "| `TRANSLATE_ARM64` | {} |\n",
        plan.summary.translate_arm64
    ));
    output.push_str(&format!(
        "| `PROXY_REQUIRED` | {} |\n",
        plan.summary.proxy_required
    ));
    output.push_str(&format!(
        "| `MOCK_HAL_NEEDED` | {} |\n",
        plan.summary.mock_hal_needed
    ));
    output.push_str(&format!(
        "| **Total** | **{}** |\n\n",
        plan.summary.total_files
    ));

    output.push_str("## Files\n\n");
    if plan.files.is_empty() {
        output.push_str("No ELF binaries, APKs, or OEM HAL descriptors were found.\n\n");
    } else {
        output.push_str("| Path | Kind | Classification | Architecture | Details |\n");
        output.push_str("| --- | --- | --- | --- | --- |\n");
        for file in &plan.files {
            output.push_str(&format!(
                "| `{}` | {} | `{}` | {} | {} |\n",
                escape_markdown(&file.path),
                escape_markdown(&file.kind),
                file.classification.as_str(),
                escape_markdown(file.architecture.as_deref().unwrap_or("-")),
                escape_markdown(&file_details(file)),
            ));
        }
        output.push('\n');
    }

    output.push_str("## OEM HAL Services\n\n");
    if plan.hal_services.is_empty() {
        output.push_str("No OEM HAL services were detected.\n\n");
    } else {
        output.push_str("| Service | Vendor | Source | File Kind |\n");
        output.push_str("| --- | --- | --- | --- |\n");
        for service in &plan.hal_services {
            output.push_str(&format!(
                "| `{}` | {} | `{}` | {} |\n",
                escape_markdown(&service.name),
                escape_markdown(&service.vendor),
                escape_markdown(&service.source),
                escape_markdown(&service.file_kind),
            ));
        }
        output.push('\n');
    }

    output.push_str("## Vendor Libraries\n\n");
    if plan.vendor_libraries.is_empty() {
        output
            .push_str("No `libmiui*`, `liboplus*`, or `libsamsung*` libraries were detected.\n\n");
    } else {
        for library in &plan.vendor_libraries {
            output.push_str(&format!("- `{}`\n", library));
        }
        output.push('\n');
    }

    output.push_str("## Classification Guide\n\n");
    output.push_str(
        "- `DIRECT_PORT`: pure Java/DEX APK or x86_64 ELF that can run without ARM64 translation.\n",
    );
    output.push_str(
        "- `TRANSLATE_ARM64`: ARM64/ARM native code or APK native libraries that require translation.\n",
    );
    output.push_str(
        "- `PROXY_REQUIRED`: artifact has unresolved OEM HAL dependencies that need a bridge/proxy.\n",
    );
    output.push_str(
        "- `MOCK_HAL_NEEDED`: OEM HAL service declaration that should be backed by a mock implementation.\n",
    );

    output
}

fn file_details(file: &FilePlan) -> String {
    let mut details = vec![file.reason.clone()];
    if !file.dependencies.is_empty() {
        details.push(format!("DT_NEEDED: {}", file.dependencies.join(", ")));
    }
    if !file.vendor_libraries.is_empty() {
        details.push(format!("vendor libs: {}", file.vendor_libraries.join(", ")));
    }
    if !file.missing_oem_hals.is_empty() {
        details.push(format!(
            "missing OEM HALs: {}",
            file.missing_oem_hals.join(", ")
        ));
    }
    if !file.native_libraries.is_empty() {
        details.push(format!("native libs: {}", file.native_libraries.join(", ")));
    }
    if !file.hal_services.is_empty() {
        details.push(format!("services: {}", file.hal_services.join(", ")));
    }
    if let Some(pure_java) = file.is_pure_java_dex {
        details.push(format!("pure Java/DEX: {pure_java}"));
    }
    details.join("; ")
}

fn escape_markdown(value: &str) -> String {
    value.replace('|', "\\|").replace(['\r', '\n'], " ")
}

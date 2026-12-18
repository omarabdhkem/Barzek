use std::path::PathBuf;

use clap::Parser;
use rom_analyzer::{ScanOptions, report::write_reports, scan_paths_with_options};

#[derive(Debug, Parser)]
#[command(
    about = "Inspect extracted Android ROM files, APK native libraries, and OEM HAL services",
    long_about = "Scans extracted ROM directories, ELF files, APKs, HAL descriptors, and supported raw filesystem images (erofs/ext4). Generates bridge-plan.json and BRIDGE_REPORT.md with each artifact classified as DIRECT_PORT, TRANSLATE_ARM64, PROXY_REQUIRED, or MOCK_HAL_NEEDED."
)]
struct Args {
    /// Paths to scan: directories, ELF files, .apk files, HAL descriptors, or .img images.
    #[arg(required = true, value_name = "PATH")]
    paths: Vec<PathBuf>,

    /// Directory where bridge-plan.json and BRIDGE_REPORT.md are written.
    #[arg(long, value_name = "DIR", default_value = ".")]
    output_dir: PathBuf,

    /// Directory where discovered OEM HAL .so files (vendor.xiaomi/oplus/samsung) are copied.
    #[arg(long, value_name = "DIR")]
    extract_oem_hals: Option<PathBuf>,

    /// Print the report as JSON instead of the human-readable format.
    #[arg(long)]
    json: bool,
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args = Args::parse();
    let report = scan_paths_with_options(
        &args.paths,
        &ScanOptions {
            extract_oem_hals_to: args.extract_oem_hals,
        },
    )?;

    let plan = &report.bridge_plan;
    if args.json {
        println!("{}", serde_json::to_string_pretty(plan)?);
    } else {
        println!(
            "Analyzed {} artifacts: DIRECT_PORT={}, TRANSLATE_ARM64={}, PROXY_REQUIRED={}, MOCK_HAL_NEEDED={}",
            plan.summary.total_files,
            plan.summary.direct_port,
            plan.summary.translate_arm64,
            plan.summary.proxy_required,
            plan.summary.mock_hal_needed
        );

        for analysis in &report.analyses {
            println!("{} [{}]", analysis.path, analysis.architecture);
            for dependency in &analysis.dependencies {
                println!("  needs: {dependency}");
            }
            for missing in &analysis.missing_oem_hals {
                println!("  missing OEM HAL: {missing}");
            }
        }
    }

    if !report.extracted_oem_hals.is_empty() {
        println!();
        println!("Extracted OEM HALs:");
        for item in &report.extracted_oem_hals {
            println!("  {} -> {}", item.source, item.destination);
        }
    }

    let report_paths = write_reports(plan, &args.output_dir)?;
    if !args.json {
        println!();
        println!("Wrote {}", report_paths.json.display());
        println!("Wrote {}", report_paths.markdown.display());
    }

    Ok(())
}

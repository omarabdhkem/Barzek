use std::{
    error::Error,
    path::{Path, PathBuf},
};

use clap::{Parser, Subcommand};
use rom_fetcher::{Inspection, OtaFormat, generate_extract_script, inspect_ota};

#[derive(Debug, Parser)]
#[command(
    name = "rom-fetcher",
    about = "Inspect OEM OTA packages and generate selective UI partition extraction scripts"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// List OTA contents, detect the OTA layout, and report partition sizes.
    Inspect {
        /// Path to the OEM OTA .zip package.
        #[arg(value_name = "OTA_ZIP")]
        ota_zip: PathBuf,
    },
    /// Generate an optimized shell script that extracts only UI partitions.
    ExtractScript {
        /// Path to the OEM OTA .zip package.
        #[arg(value_name = "OTA_ZIP")]
        ota_zip: PathBuf,
        /// Directory where extract_ui.sh is written and extracted images go by default.
        #[arg(long, value_name = "DIR")]
        out_dir: PathBuf,
    },
}

fn main() -> Result<(), Box<dyn Error>> {
    let cli = Cli::parse();
    match cli.command {
        Command::Inspect { ota_zip } => {
            let inspection = inspect_ota(&ota_zip)?;
            print_inspection(&inspection);
        }
        Command::ExtractScript { ota_zip, out_dir } => {
            let generated = generate_extract_script(&ota_zip, &out_dir)?;
            println!("Generated extraction script: {}", generated.path.display());
            println!("OTA format: {}", generated.format);
            println!("UI partitions: {}", generated.partitions.join(", "));
            println!("Run: bash {}", shell_display(&generated.path));
            println!(
                "Output images default to the script directory; pass a directory to override."
            );
        }
    }
    Ok(())
}

fn print_inspection(inspection: &Inspection) {
    println!("OTA package: {}", inspection.path.display());
    println!("Format: {}", inspection.format);
    println!("Contents ({} entries):", inspection.entries.len());
    for entry in &inspection.entries {
        let kind = if entry.is_dir { "dir" } else { "file" };
        println!(
            "  {kind:<4} uncompressed={:>12} compressed={:>12}  {}",
            entry.uncompressed_size, entry.compressed_size, entry.name
        );
    }

    println!();
    println!("UI partitions ({}):", UI_PARTITION_LABEL);
    print_partition_group(
        inspection.present_ui_partitions(),
        Some(inspection.ui_total_bytes),
    );

    println!();
    println!("Hardware partitions ({}):", HARDWARE_PARTITION_LABEL);
    print_partition_group(
        inspection.present_hardware_partitions(),
        Some(inspection.hardware_total_bytes),
    );

    let others = inspection.other_partitions();
    if !others.is_empty() {
        println!();
        println!("Other partitions:");
        print_partition_group(others, None);
    }

    if inspection.format == OtaFormat::Unknown {
        println!();
        println!("Warning: no payload.bin or *.new.dat.br entries were found in this package.");
    }
}

const UI_PARTITION_LABEL: &str = "system, system_ext, product";
const HARDWARE_PARTITION_LABEL: &str = "vendor, odm, modem, boot";

fn print_partition_group(partitions: Vec<&rom_fetcher::PartitionUsage>, total: Option<u64>) {
    if partitions.is_empty() {
        println!("  (none detected)");
        return;
    }
    for usage in partitions {
        println!(
            "  {:<12} {:>14} bytes  [{}]",
            usage.name, usage.bytes, usage.source
        );
    }
    if let Some(total) = total {
        println!("  {:<12} {:>14} bytes", "TOTAL", total);
    }
}

fn shell_display(path: &Path) -> String {
    let text = path.display().to_string();
    if text.chars().any(char::is_whitespace) {
        format!("'{text}'")
    } else {
        text
    }
}

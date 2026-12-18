use std::path::PathBuf;

use clap::Parser;
use rom_analyzer::scan_paths;

#[derive(Debug, Parser)]
#[command(about = "Inspect extracted Android ROM files and APK native libraries")]
struct Args {
    #[arg(required = true, value_name = "PATH")]
    paths: Vec<PathBuf>,
    /// Print the report as JSON instead of the human-readable format.
    #[arg(long)]
    json: bool,
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args = Args::parse();
    let analyses = scan_paths(&args.paths)?;

    if args.json {
        println!("{}", serde_json::to_string_pretty(&analyses)?);
        return Ok(());
    }

    if analyses.is_empty() {
        println!("No ELF binaries or APK native libraries found.");
    }
    for analysis in &analyses {
        println!("{} [{}]", analysis.path, analysis.architecture);
        for dependency in &analysis.dependencies {
            println!("  needs: {dependency}");
        }
        for missing in &analysis.missing_oem_hals {
            println!("  missing OEM HAL: {missing}");
        }
    }

    Ok(())
}

use std::path::PathBuf;

use clap::Parser;
use test_fixtures::{Oem, generate_mock_rom};

#[derive(Debug, Parser)]
#[command(
    name = "gen-mock-rom",
    about = "Generate a synthetic ARM64 OEM ROM directory layout for testing"
)]
struct Args {
    /// OEM ROM family to simulate.
    #[arg(long, value_enum)]
    oem: Oem,

    /// Directory where the mock ROM tree will be written.
    #[arg(long, value_name = "PATH")]
    out_dir: PathBuf,
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args = Args::parse();
    let generated = generate_mock_rom(args.oem, &args.out_dir)?;

    println!(
        "Generated {} mock ROM at {} ({} files)",
        generated.oem.as_str(),
        generated.root.display(),
        generated.files.len()
    );
    for file in &generated.files {
        let relative = file.strip_prefix(&generated.root).unwrap_or(file);
        println!("  {}", relative.display());
    }

    Ok(())
}

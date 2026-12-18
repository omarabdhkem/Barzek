use std::path::PathBuf;

use clap::{Args, Parser, Subcommand};

use oem_runner::{Bundle, Options, prepare};

#[derive(Debug, Parser)]
#[command(name = "oem-runner", about = "Generate the Waydroid overlay bundle")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Prepare the bundle from a ROM dump.
    Prepare(PrepareArgs),
}

#[derive(Debug, Args)]
struct PrepareArgs {
    #[arg(long, value_name = "PATH", required = true)]
    rom_dir: PathBuf,
    #[arg(long, value_name = "PATH", required = true)]
    waydroid_dir: PathBuf,
    #[arg(long, value_name = "PATH", required = true)]
    out_dir: PathBuf,
    /// Print what would be generated without writing files.
    #[arg(long)]
    dry_run: bool,
    /// Optional rom-analyzer JSON report.
    #[arg(long, value_name = "PATH")]
    analysis: Option<PathBuf>,
}

fn main() -> anyhow::Result<()> {
    let cli = Cli::parse();
    match cli.command {
        Command::Prepare(args) => {
            let options = Options {
                rom_dir: args.rom_dir,
                waydroid_dir: args.waydroid_dir,
                out_dir: args.out_dir,
                analysis: args.analysis,
                dry_run: args.dry_run,
            };
            let bundle: Bundle = prepare(options)?;
            println!("Generated bundle:");
            println!("  mount: {}", bundle.mount_script.display());
            println!("  unmount: {}", bundle.unmount_script.display());
            println!("  prop: {}", bundle.prop.display());
            println!("  init rc: {}", bundle.init_rc.display());
        }
    }
    Ok(())
}

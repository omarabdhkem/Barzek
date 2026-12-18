use std::{
    error::Error,
    fs::File,
    io::{BufReader, IsTerminal},
    path::PathBuf,
};

use clap::{Parser, Subcommand};
use logcat_doctor::analyze_log;

#[derive(Debug, Parser)]
#[command(about = "Diagnose Android logcat crashes from OEM ports")]
struct Args {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    Analyze {
        #[arg(value_name = "LOG_FILE")]
        log_file: PathBuf,
    },
}

fn main() -> Result<(), Box<dyn Error>> {
    let Args {
        command: Command::Analyze { log_file },
    } = Args::parse();
    let report = analyze_log(
        BufReader::new(File::open(&log_file)?),
        log_file.display().to_string(),
    )?;
    let json = serde_json::to_string_pretty(&report)?;
    std::fs::write("fix-suggestions.json", format!("{json}\n"))?;
    print_summary(&report);
    println!("Suggestions written to fix-suggestions.json");
    Ok(())
}

fn print_summary(report: &logcat_doctor::Report) {
    let color = std::io::stdout().is_terminal();
    println!("Logcat diagnosis: {}", report.log_file);
    if report.diagnostics.is_empty() {
        println!("No supported OEM-porting crash signatures found.");
        return;
    }

    for diagnostic in &report.diagnostics {
        let (start, end) = if color {
            ("\x1b[1;31m", "\x1b[0m")
        } else {
            ("", "")
        };
        println!("{start}[!] {}{end}", diagnostic.summary);
        for evidence in &diagnostic.evidence {
            println!("    line {}: {}", evidence.line, evidence.text);
        }
        println!("    Fix: {}", diagnostic.recommendation);
        if let Some(snippet) = &diagnostic.code_snippet {
            println!("    Suggested hal-mocks stub:\n{snippet}");
        }
    }
}

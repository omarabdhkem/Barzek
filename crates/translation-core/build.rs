//! Stamp the engine's own commit into the artifact.
//!
//! A number from a run is only worth something if the run can say what produced
//! it, and mtimes cannot: a binary newer than every source file can still have
//! linked an older rlib. So the commit is read once at build time and compiled
//! in, where no cache and no clock can change it afterwards.
//!
//! A build outside a git checkout - a published crate, an exported tarball -
//! stamps `unknown` rather than failing: the engine is still worth building
//! there, it just cannot name itself.
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    let commit = Command::new("git")
        .args(["rev-parse", "--short=12", "HEAD"])
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .ok()
        .filter(|output| output.status.success())
        .and_then(|output| String::from_utf8(output.stdout).ok())
        .map(|text| text.trim().to_owned())
        .filter(|text| !text.is_empty())
        .unwrap_or_else(|| "unknown".to_owned());
    println!("cargo:rustc-env=BARZEK_ENGINE_COMMIT={commit}");
}

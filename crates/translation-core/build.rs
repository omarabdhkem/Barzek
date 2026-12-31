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
//!
//! This script emits one `rerun-if-changed`, and it names a path that does not
//! exist. Cargo treats a missing path as changed, so the script runs on every
//! build, which is what the stamp needs: the value it reads lives in `.git`, and
//! cargo does not track that.
//!
//! Emitting nothing at all looks like the same thing and is not. With no
//! instruction, cargo falls back to watching the package's own files, so a merge
//! commit whose tree is identical to the branch tip - which is every
//! pull-request merge in this repository - leaves the compiled-in commit naming
//! the commit before the merge. That was measured on three checkouts, not
//! reasoned about.
//!
//! Watching `.git/HEAD` and the ref file by path is the third option and the
//! worst: a detached head, a packed ref or a worktree moves the value to another
//! file, and the watch then stops silently.
use std::process::Command;

fn main() {
    // A path that never exists: cargo treats a missing watch as changed, so the
    // script reruns on every build and the stamp cannot fall behind the
    // checkout, whatever moved it.
    println!("cargo:rerun-if-changed=engine-stamp-trigger-that-never-exists");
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

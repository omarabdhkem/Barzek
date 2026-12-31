//! The compiled-in commit has to name the commit the tree is at.
//!
//! The stamp exists because a run number is worthless if the run cannot say
//! what produced it, and it is only worth something if it cannot lie. So the
//! build script must rerun whenever the checkout moves; an earlier version
//! narrowed that trigger to `build.rs` itself and the stamp then kept naming
//! the previous commit across a checkout, which is the false green this test
//! exists to catch.
use std::process::Command;

fn head_commit() -> Option<String> {
    let output = Command::new("git")
        .args(["rev-parse", "--short=12", "HEAD"])
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8(output.stdout).ok()?;
    let text = text.trim();
    if text.is_empty() {
        None
    } else {
        Some(text.to_owned())
    }
}

#[test]
fn the_stamp_names_the_checkout() {
    let Some(head) = head_commit() else {
        // No git, no checkout: the build stamped `unknown` and said so, and
        // there is nothing here to contradict.
        eprintln!("no git in this checkout; the stamp cannot be checked");
        return;
    };
    assert_ne!(
        translation_core::ENGINE_COMMIT,
        "unknown",
        "the tree is a git checkout at {head}, but the artifact stamped `unknown`"
    );
    assert_eq!(
        translation_core::ENGINE_COMMIT,
        head,
        "the artifact was built at a different commit than the one checked out: \
         the build script did not rerun when the checkout moved"
    );
}

#[test]
fn the_rerun_trigger_names_a_path_that_never_exists() {
    let build_rs = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("build.rs");
    let source = std::fs::read_to_string(&build_rs).expect("the build script is in the tree");
    // Only what the script prints matters: the comments explain the rule and
    // name it on purpose.
    let watches: Vec<&str> = source
        .lines()
        .map(str::trim)
        .filter(|line| line.starts_with("println!") || line.starts_with("print!"))
        .filter_map(|line| line.split("rerun-if-changed=").nth(1))
        .map(|rest| rest.split('"').next().unwrap_or(""))
        .collect();
    assert_eq!(
        watches.len(),
        1,
        "the stamp needs exactly one rerun trigger and no watch on a file in the \
         package, which would narrow it: got {watches:?}"
    );
    let watched = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(watches[0]);
    assert!(
        !watched.exists(),
        "{} exists, so cargo would rerun the stamp only when that file changes \
         and the stamp would fall behind the checkout again",
        watched.display()
    );
}

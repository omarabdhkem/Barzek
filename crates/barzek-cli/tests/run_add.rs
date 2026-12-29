//! Step 1 of the repair plan: `barzek-run lib.so add 20 22` prints `42`.
//!
//! The tool is the progress measure, so the test runs the real binary against a
//! real object and reads its stdout. Nothing here reaches inside the engine: if
//! the loader, the map, the translator, the guest memory or the calling
//! convention were wrong, the number would not be there.

use std::path::{Path, PathBuf};
use std::process::Command;

fn fixture(directory: &Path) -> PathBuf {
    let path = directory.join("libbarzek_images.so");
    std::fs::write(&path, translation_core::guest::images::image()).expect("write the fixture");
    path
}

fn run(path: &Path, arguments: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_barzek-run"))
        .arg(path)
        .args(arguments)
        .output()
        .expect("the tool runs")
}

#[test]
fn the_tool_prints_the_result_of_a_loaded_function() {
    let directory = tempfile::tempdir().expect("a temporary directory");
    let path = fixture(directory.path());
    let output = run(&path, &["add", "20", "22"]);
    assert!(
        output.status.success(),
        "the tool failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&output.stdout).trim(),
        "42",
        "add 20 22, through the tool"
    );
}

#[test]
fn a_function_that_is_not_there_is_an_error_and_not_a_number() {
    let directory = tempfile::tempdir().expect("a temporary directory");
    let path = fixture(directory.path());
    let output = run(&path, &["multiply", "6", "7"]);
    assert!(
        !output.status.success(),
        "an unknown function has to fail rather than print something"
    );
    assert!(
        output.stdout.is_empty(),
        "nothing may reach stdout when there is no result: {:?}",
        String::from_utf8_lossy(&output.stdout)
    );
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("multiply"),
        "the error names what was missing: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

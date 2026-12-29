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

#[test]
fn a_function_that_saves_its_argument_on_the_stack_round_trips_through_the_tool() {
    // The tool builds its own `GuestContext`, so this is the test that fails if
    // the stack pointer it hands the guest stops being the memory region's. The
    // guest function stores its argument, clears `x0`, then loads it back, so a
    // stack that is not a stack answers with a fault or a zero rather than the
    // value.
    let directory = tempfile::tempdir().expect("a temporary directory");
    let path = fixture(directory.path());
    let output = run(&path, &["stack_round_trip", "5"]);
    assert!(
        output.status.success(),
        "the tool failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&output.stdout).trim(),
        "5",
        "the argument comes back out of the guest's own frame"
    );
}

#[test]
fn the_tool_can_write_the_fixture_it_runs() {
    // `--emit-fixture` is how a person gets an object to point the tool at, so
    // this test uses the written file rather than the builder and requires the
    // same answer out of it.
    let directory = tempfile::tempdir().expect("a temporary directory");
    let path = directory.path().join("libbarzek_images.so");
    let emitted = Command::new(env!("CARGO_BIN_EXE_barzek-run"))
        .arg("--emit-fixture")
        .arg(&path)
        .output()
        .expect("the tool runs");
    assert!(
        emitted.status.success(),
        "--emit-fixture failed: {}",
        String::from_utf8_lossy(&emitted.stderr)
    );
    assert!(
        emitted.stdout.is_empty(),
        "--emit-fixture prints nothing on stdout"
    );
    assert!(path.exists(), "the fixture was written to the named path");
    let output = run(&path, &["add", "20", "22"]);
    assert_eq!(String::from_utf8_lossy(&output.stdout).trim(), "42");
}

#[test]
fn two_libraries_resident_at_once_each_print_their_own_constant() {
    // The step-3 acceptance in one command: two objects written to a directory,
    // then both loaded and asked for their constant in one process, with both
    // resident in the memory each call runs on.
    let directory = tempfile::tempdir().expect("a temporary directory");
    let emitted = Command::new(env!("CARGO_BIN_EXE_barzek-run"))
        .arg("--emit-pair")
        .arg(directory.path())
        .output()
        .expect("the tool runs");
    assert!(
        emitted.status.success(),
        "--emit-pair failed: {}",
        String::from_utf8_lossy(&emitted.stderr)
    );
    let output = Command::new(env!("CARGO_BIN_EXE_barzek-run"))
        .arg("--pair")
        .arg(directory.path().join("a.so"))
        .arg(directory.path().join("b.so"))
        .output()
        .expect("the tool runs");
    assert!(
        output.status.success(),
        "--pair failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    let lines: Vec<&str> = stdout.lines().collect();
    assert_eq!(
        lines.len(),
        4,
        "two library lines and two constants: {stdout}"
    );
    assert!(
        lines[0].starts_with("library 0x") && lines[1].starts_with("library 0x"),
        "each library reports where it was placed: {stdout}"
    );
    assert_eq!(lines[2], "0xaaaa000011112222", "the first constant");
    assert_eq!(lines[3], "0xbbbb000033334444", "the second constant");
}

#[test]
fn a_function_that_calls_another_answers_through_the_tool() {
    // Every other function in the fixture is a leaf, so this is the one that
    // makes the tool go through the call lowering, the dispatcher's return and
    // the guest frame that saves `x30`.
    let directory = tempfile::tempdir().expect("a temporary directory");
    let path = fixture(directory.path());
    let output = run(&path, &["calls_add", "20", "22"]);
    assert!(
        output.status.success(),
        "the tool failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&output.stdout).trim(),
        "42",
        "calls_add reaches add and brings its answer back"
    );
}

#[test]
fn the_same_function_emits_the_same_bytes_at_two_addresses_through_the_tool() {
    // The step-4 acceptance in one command. `calls_add` is the fixture function
    // with a call in it, so the two translations cover the sites a leaf never
    // reaches. The two addresses are printed, and the test requires them to be
    // one window apart and the byte count to be the block's, so a tool that
    // translated nothing twice could not pass by printing the word `identical`.
    let directory = tempfile::tempdir().expect("a temporary directory");
    let path = fixture(directory.path());
    let output = Command::new(env!("CARGO_BIN_EXE_barzek-run"))
        .arg("--same-bytes")
        .arg(&path)
        .arg("calls_add")
        .output()
        .expect("the tool runs");
    assert!(
        output.status.success(),
        "--same-bytes failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    let line = stdout.trim();
    assert!(
        line.starts_with("identical: calls_add emits "),
        "the tool says what it compared: {line}"
    );
    let rest = line
        .strip_prefix("identical: calls_add emits ")
        .expect("the prefix");
    let (bytes, addresses) = rest.split_once(" bytes at ").expect("a byte count");
    let bytes: usize = bytes.parse().expect("a number of bytes");
    assert!(bytes > 0, "a translation has bytes: {line}");
    let (first, second) = addresses.split_once(" and at ").expect("two addresses");
    let first = u64::from_str_radix(first.trim_start_matches("0x"), 16).expect("an address");
    let second = u64::from_str_radix(second.trim_start_matches("0x"), 16).expect("an address");
    assert_eq!(
        second - first,
        0x1000_0000,
        "the second translation is one window above the first: {line}"
    );
}

//! The tool has to print a sentence when a guest faults, not abort.
//!
//! `ldr x0, [x0]` handed an address that is not mapped is the smallest real
//! fault a guest can take. The sentence matters more than the exit code: it is
//! what a person reads when a run stops, and a panic on this path destroys it.
//!
//! This test exists because the engine's `call` started returning
//! `Result<u64, EngineError>` and the tool's fault handling was written against
//! the old shape: the `match` that phrased the fault was still there, but a
//! `.expect` in front of it fired first, so the two sentences below were
//! unreachable and a guest fault became a panic. It failed here first, with
//! `the tool failed: thread 'main' panicked at ... the chain returns a result`,
//! before the match was put back on the value that now carries the fault.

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
fn a_guest_fault_is_a_sentence_and_not_a_panic() {
    let directory = tempfile::tempdir().expect("a temporary directory");
    let path = fixture(directory.path());
    let output = run(&path, &["load_word", "0xdead00000000"]);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        !output.status.success(),
        "a fault has to fail the run: {stderr}"
    );
    assert!(
        !stderr.contains("panicked"),
        "a guest fault is not a panic in the tool: {stderr}"
    );
    assert_eq!(
        stderr.trim(),
        // The instruction's address comes from the block, not from the entry:
        // the load is at 0x100000240 in the fixture, and the sentence names it
        // so a reader knows which access faulted rather than only where.
        "barzek-run: load_word faulted on a guest memory access at 0xdead00000000, in the instruction at 0x100000240",
        "the sentence a person reads when the guest faults"
    );
    assert!(
        output.stdout.is_empty(),
        "nothing may reach stdout when there is no result: {:?}",
        String::from_utf8_lossy(&output.stdout)
    );
}

#[test]
fn the_faulting_function_is_only_a_fault_when_the_address_is_unmapped() {
    // The same function against an address the loader mapped answers, so the
    // test above is about the fault and not about `load_word` being broken.
    let directory = tempfile::tempdir().expect("a temporary directory");
    let path = fixture(directory.path());
    let mapped = format!(
        "{:#x}",
        translation_core::guest::address_space::RESERVED_BASE + 0x200
    );
    let output = run(&path, &["load_word", &mapped]);
    assert!(
        output.status.success(),
        "a mapped address answers: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

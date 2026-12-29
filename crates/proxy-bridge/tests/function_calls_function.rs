//! Step 6: a function that calls another runs through the bridge.
//!
//! The plan's acceptance test for this step is exactly this - "a function that
//! calls another" - and it has to run through the path the bridge actually
//! serves, which is not the single-block trampoline. `calls_add` is `str x30,
//! [sp, #-16]!; bl add; ldr x30, [sp], #16; ret`, so the only way it can answer
//! 42 is if the `bl` reached `add` and came back.
//!
//! Before this test could pass, the bridge's translated path was
//! `create_translated_trampoline(block, entry)`: one sealed block, translated
//! from one function's bytes. Run through it, `calls_add` did not even lower -
//! `TranslatorBackend::translate` answered
//! `invalid ARM64 branch target 0xffffffffffffffd0`, because the callee is
//! outside the bytes it was given and there was no map to resolve it in. That is
//! the red this test's first version showed: not a wrong number, a refusal to
//! translate the function at all.
//!
//! The fix is the shape `barzek-run` already uses - `code_map_for` plus
//! `TranslationRuntime` - reached through `call_map_entry`, so there is one way
//! to hold a map in this workspace and not two.

use std::path::Path;

use translation_core::guest::code_map::code_map_for;
use translation_core::guest::elf::LoadedLibrary;
use translation_core::guest::images;
use translation_core::{TranslationBackend, TranslationRequest, TranslatorBackend};

fn fixture(directory: &Path) -> std::path::PathBuf {
    let path = directory.join("libbarzek_images.so");
    std::fs::write(&path, images::image()).expect("write the fixture");
    path
}

#[test]
fn a_function_that_calls_another_answers_through_the_bridge() {
    let directory = tempfile::tempdir().expect("a temporary directory");
    let library = LoadedLibrary::load(&fixture(directory.path())).expect("load the fixture");
    let symbol = library.symbol("calls_add").expect("calls_add is defined");
    let map = code_map_for(&library).expect("a code map for the image");

    let answer =
        proxy_bridge::abi_bridge::call_map_entry(map, symbol.address, [20, 22, 0, 0, 0, 0]);

    assert_eq!(
        answer, 42,
        "calls_add(20, 22): the bl reached add and came back"
    );
}

#[test]
fn a_leaf_still_answers_through_the_same_entry() {
    // The same entry point on a function with no call in it, so the test above
    // is about the call and not about the entry being new.
    let directory = tempfile::tempdir().expect("a temporary directory");
    let library = LoadedLibrary::load(&fixture(directory.path())).expect("load the fixture");
    let symbol = library.symbol("add").expect("add is defined");
    let map = code_map_for(&library).expect("a code map for the image");

    let answer =
        proxy_bridge::abi_bridge::call_map_entry(map, symbol.address, [20, 22, 0, 0, 0, 0]);

    assert_eq!(answer, 42, "add(20, 22) through the same entry");
}

#[test]
fn one_function_cannot_carry_a_call_without_its_map() {
    // Why the map entry exists, as a run rather than a claim. `calls_add`'s own
    // bytes name a callee that is not inside them, so a translator handed one
    // function has nothing to resolve the `bl` against and refuses the branch.
    // The message it printed when this was first measured was
    // "invalid ARM64 branch target 0xffffffffffffffd0"; the assertion is on the
    // variant, because the address in the text is the encoder's own arithmetic.
    let image = images::image();
    let start = images::CALLS_ADD as usize;
    let code = &image[start..start + 16];
    let block = TranslatorBackend::new().translate(&TranslationRequest {
        code,
        guest_address: images::CALLS_ADD,
    });
    assert!(
        matches!(
            block,
            Err(translation_core::TranslationError::InvalidBranchTarget { .. })
        ),
        "one function's bytes cannot carry a call: {:?}",
        block.map(|block| block.code().map(|code| code.len()))
    );
}

#[test]
fn the_generated_stub_dispatches_through_the_map() {
    // The stub the C surface will serve: machine code that hands the runtime an
    // entry address instead of calling a sealed block, so the `bl` inside
    // `calls_add` resolves through the map. This is the same stub
    // `getTrampoline` builds once it is wired to it; the test runs it directly
    // because that wiring is the next commit.
    use std::sync::Arc;

    let directory = tempfile::tempdir().expect("a temporary directory");
    let library = LoadedLibrary::load(&fixture(directory.path())).expect("load the fixture");
    let symbol = library.symbol("calls_add").expect("calls_add is defined");
    let map = code_map_for(&library).expect("a code map for the image");
    let runtime = Arc::new(translation_core::TranslationRuntime::new(map));

    let (executable, _runtime) =
        proxy_bridge::abi_bridge::create_map_trampoline(runtime, symbol.address)
            .expect("seal the map trampoline");
    // SAFETY: the stub takes the guest arguments in the System V argument
    // registers and returns guest X0 in rax.
    let calls_add: extern "C" fn(u64, u64, u64, u64, u64, u64) -> u64 =
        unsafe { std::mem::transmute(executable.as_ptr()) };

    assert_eq!(
        calls_add(20, 22, 0, 0, 0, 0),
        42,
        "calls_add(20, 22) through the generated stub"
    );
}

#[test]
fn a_second_call_costs_no_translation() {
    // The premise of dropping the disk cache from the translated path: the
    // runtime caches a block by the address it was entered at, and the
    // trampoline holds that runtime, so a process pays one translation per
    // function entered and nothing per call. Measured, not assumed.
    use std::sync::Arc;

    let directory = tempfile::tempdir().expect("a temporary directory");
    let library = LoadedLibrary::load(&fixture(directory.path())).expect("load the fixture");
    let symbol = library.symbol("calls_add").expect("calls_add is defined");
    let map = code_map_for(&library).expect("a code map for the image");
    let runtime = Arc::new(translation_core::TranslationRuntime::new(map));

    let (executable, runtime) =
        proxy_bridge::abi_bridge::create_map_trampoline(runtime, symbol.address)
            .expect("seal the map trampoline");
    // SAFETY: the stub takes the guest arguments in the System V argument
    // registers and returns guest X0 in rax.
    let calls_add: extern "C" fn(u64, u64, u64, u64, u64, u64) -> u64 =
        unsafe { std::mem::transmute(executable.as_ptr()) };

    assert_eq!(calls_add(20, 22, 0, 0, 0, 0), 42);
    let after_first = runtime.translations();
    // One, not two: `calls_add` and `add` are one unit, and the unit is what the
    // runtime translates and caches - the call is inside the block it entered.
    assert_eq!(
        after_first, 1,
        "the first call translates the unit that holds both functions"
    );
    assert_eq!(calls_add(1, 2, 0, 0, 0, 0), 3);
    assert_eq!(
        runtime.translations(),
        after_first,
        "a second call translates nothing"
    );
}

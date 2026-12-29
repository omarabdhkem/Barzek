//! Step 3 of the repair plan: each library is loaded into a guest range reserved
//! for it, and reads its own constant out of its own image.
//!
//! The test asks for both libraries at once, with both resident in the memory
//! each call runs on, because two separate runs would prove nothing about the
//! ranges: each run builds its own guest memory and would pass even if the two
//! libraries were placed on top of each other. What it pins is that the address
//! the guest sees comes from the guest's address space rather than from the
//! host's allocator, that the two windows do not overlap, and that each library
//! reads its own eight bytes - on the interpreter and on the translator, which
//! must agree.

use translation_core::guest::address_space::{RESERVED_BASE, RESERVED_LIMIT};
use translation_core::guest::code_map::code_map_for;
use translation_core::guest::elf::LoadedLibrary;
use translation_core::guest::images::{CONSTANT_OFFSET, constant_image};
use translation_core::{
    GuestContext, GuestMemory, InterpreterBackend, MAX_EXECUTION_STEPS, TranslationBackend,
    TranslationRequest, TranslationRuntime,
};

/// The two constants, chosen so that a library reading the other's data is a
/// visible difference rather than a coincidence.
const A: u64 = 0xaaaa_0000_1111_2222;
const B: u64 = 0xbbbb_0000_3333_4444;

fn load(directory: &std::path::Path, name: &str, value: u64) -> LoadedLibrary {
    let path = directory.join(name);
    std::fs::write(&path, constant_image(value)).expect("write the fixture");
    LoadedLibrary::load(&path).expect("the loader reads the fixture")
}

/// One guest memory with both libraries mapped at the addresses they reserved.
fn resident(a: &LoadedLibrary, b: &LoadedLibrary) -> GuestMemory {
    let mut memory = GuestMemory::new().expect("guest memory");
    a.map_into(&mut memory).expect("map the first library");
    b.map_into(&mut memory).expect("map the second library");
    memory
}

fn interpreted(library: &LoadedLibrary, memory: &mut GuestMemory) -> u64 {
    let symbol = library.symbol("load_const").expect("the fixture symbol");
    let code = library
        .code_for(&symbol)
        .expect("the fixture code")
        .to_vec();
    let backend = InterpreterBackend::new();
    let block = backend
        .translate(&TranslationRequest {
            code: &code,
            guest_address: symbol.address,
        })
        .expect("the interpreter accepts the body");
    let plan = block.execution_plan().expect("the interpreter has a plan");
    plan.execute_with_state([0; 6], memory, MAX_EXECUTION_STEPS)
        .expect("the interpreter runs the body")
        .registers[0]
}

fn translated(library: &LoadedLibrary, mut memory: GuestMemory) -> u64 {
    let symbol = library.symbol("load_const").expect("the fixture symbol");
    let map = code_map_for(library).expect("the map builds");
    let runtime = TranslationRuntime::new(map);
    let mut context = GuestContext::dispatched();
    context.registers = [0; 31];
    context.sp = memory.stack_pointer();
    context.flags = 0;
    context.fault = 0;
    context.memory = &mut memory;
    context.steps = MAX_EXECUTION_STEPS as u64;
    context.thread_pointer = 0;
    context.exception = 0;
    context.exception_pc = 0;
    context.fault_address = 0;
    context.fault_address_valid = 0;
    // The return value is the failure channel now: a run that faults returns an
    // error here rather than a value with `context.fault` set beside it, so this
    // assertion is the one that pins "it ran". `context.fault` remains the block's
    // own record, which is why nothing reads it after a call any more.
    runtime
        .call(symbol.address, &mut context)
        .expect("the translated run returns a result rather than an error")
}

#[test]
fn two_libraries_each_read_their_own_constant() {
    let directory = tempfile::tempdir().expect("a temporary directory");
    let a = load(directory.path(), "libbarzek_a.so", A);
    let b = load(directory.path(), "libbarzek_b.so", B);

    // The address is the guest's, not the host's: inside the space the engine
    // hands out, and not the address of any host buffer.
    for (library, name) in [(&a, "a"), (&b, "b")] {
        assert!(
            (RESERVED_BASE..RESERVED_LIMIT).contains(&library.base()),
            "library {name} is at {:#x}, outside the reserved guest space {RESERVED_BASE:#x}..{RESERVED_LIMIT:#x}",
            library.base()
        );
    }
    let a_end = a.base() + a.image().len() as u64;
    let b_end = b.base() + b.image().len() as u64;
    assert!(
        a_end <= b.base() || b_end <= a.base(),
        "the two windows overlap: a {:#x}..{a_end:#x}, b {:#x}..{b_end:#x}",
        a.base(),
        b.base()
    );

    // Both resident, and each reads its own constant, on both backends.
    let mut memory = resident(&a, &b);
    let interpreted_a = interpreted(&a, &mut memory);
    let interpreted_b = interpreted(&b, &mut memory);
    let translated_a = translated(&a, resident(&a, &b));
    let translated_b = translated(&b, resident(&a, &b));

    assert_eq!(
        interpreted_a, A,
        "the interpreter reads library a's constant"
    );
    assert_eq!(translated_a, A, "the translator reads library a's constant");
    assert_eq!(
        interpreted_b, B,
        "the interpreter reads library b's constant"
    );
    assert_eq!(translated_b, B, "the translator reads library b's constant");
    assert_ne!(A, B, "the two constants have to be distinguishable");
    assert_eq!(
        (interpreted_a, interpreted_b),
        (translated_a, translated_b),
        "the two backends disagree about the same two libraries"
    );
}

#[test]
fn a_librarys_data_is_at_its_own_reserved_address() {
    // The address the guest computes is the reserved base plus the offset in the
    // image, and the constant is there - which is what "the library is inside the
    // guest's memory" means, checked without running any guest code.
    let directory = tempfile::tempdir().expect("a temporary directory");
    let a = load(directory.path(), "libbarzek_a.so", A);
    let mut memory = GuestMemory::new().expect("guest memory");
    a.map_into(&mut memory).expect("map the library");
    assert_eq!(
        memory
            .read_u64(a.base() + CONSTANT_OFFSET as u64)
            .expect("the constant is readable through the guest's address"),
        A
    );
}

#[test]
fn a_window_comes_back_when_a_library_is_unloaded() {
    // A process that loads and unloads in a loop - which is what the bridge's
    // lifecycle test does, and what a phone's runtime does - must not run out of
    // guest space by doing nothing wrong. The loop is longer than the space holds
    // at once, and every object is dropped before the next is loaded, so this
    // passes only if the window is given back.
    let directory = tempfile::tempdir().expect("a temporary directory");
    let path = directory.path().join("libbarzek_a.so");
    std::fs::write(&path, constant_image(A)).expect("write the fixture");
    let mut first = 0;
    for round in 0..300 {
        let library =
            LoadedLibrary::load(&path).unwrap_or_else(|error| panic!("round {round}: {error}"));
        if round == 0 {
            first = library.base();
        }
        assert!(
            (RESERVED_BASE..RESERVED_LIMIT).contains(&library.base()),
            "round {round}: base {:#x} left the reserved space",
            library.base()
        );
    }
    assert!(
        (RESERVED_BASE..RESERVED_LIMIT).contains(&first),
        "the first window is in the reserved space"
    );
}

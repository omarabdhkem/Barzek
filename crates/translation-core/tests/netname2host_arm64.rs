//! Step 5 of the Advanced SIMD milestone: the specimen the corpus-runs page had
//! to abandon, back with its callees working.
//!
//! `docs/MILESTONE-CORPUS-RUNS.md` chose `netname2host` calling `strncpy` as its
//! specimen and then withdrew it: both functions lower on their own, and neither
//! translates once its callees are supplied, because those callees refused on
//! Advanced SIMD words. `strchr` refused at `+0xc`, `strnlen` at `+0xc`, and the
//! two unnamed bodies `strncpy` reaches at `+0x28` and `+0x2c`. `jrand48_r` took
//! its place because it had one callee that could be given a body.
//!
//! This is the same call, with the callees that stopped it now running:
//! `netname2host` at `0x133e00` calls `strchr` twice and `strncpy` once;
//! `strncpy` calls `strnlen` and the body at `0xa3d00` and tail-branches to the
//! one at `0xa3300`. Six bodies, cut unaltered from the pinned libc, mapped at
//! their own addresses so every `bl` resolves as it does in the object.
//!
//! The expected answers are qemu's, from the same six bodies in a freestanding
//! aarch64 program (`scripts/netname2host-oracle-caller.py`). For the name
//! `"1.2.3.4.example.com@x"` and a length of 32: qemu returns 1 and writes
//! `"2.3.4.example.com"` - the text after the first `.`, up to the `@`, which the
//! function overwrites with a NUL.

use translation_core::{
    CodeMap, GuestContext, GuestMemory, MAX_EXECUTION_STEPS, ReferenceInterpreter,
    TranslationRuntime,
};

const STRCHR: &[u8] = include_bytes!("fixtures/libc/strchr.aarch64.bin");
const STRCPY: &[u8] = include_bytes!("fixtures/libc/strncpy.aarch64.bin");
const STRNLEN: &[u8] = include_bytes!("fixtures/libc/strnlen.aarch64.bin");
const MEMCPY: &[u8] = include_bytes!("fixtures/libc/memcpy.aarch64.bin");
const MEMSET: &[u8] = include_bytes!("fixtures/libc/memset.aarch64.bin");
const NETNAME2HOST: &[u8] = include_bytes!("fixtures/libc/netname2host.aarch64.bin");

const STRCHR_AT: u64 = 0x9d8c0;
const STRCPY_AT: u64 = 0x9fbe0;
const STRNLEN_AT: u64 = 0x9fd00;
const MEMCPY_AT: u64 = 0xa3300;
const MEMSET_AT: u64 = 0xa3d00;
const NETNAME2HOST_AT: u64 = 0x133e00;

const NAME: u64 = 0x2000_0000;
const HOST: u64 = 0x2000_1000;
const HOST_LENGTH: u64 = 32;

fn map() -> CodeMap {
    let mut map = CodeMap::new();
    for (address, bytes) in [
        (STRCHR_AT, STRCHR),
        (STRCPY_AT, STRCPY),
        (STRNLEN_AT, STRNLEN),
        (MEMCPY_AT, MEMCPY),
        (MEMSET_AT, MEMSET),
        (NETNAME2HOST_AT, NETNAME2HOST),
    ] {
        map.insert(address, bytes.to_vec()).expect("the body maps");
    }
    map
}

fn sandbox() -> GuestMemory {
    let mut memory = GuestMemory::new().expect("guest memory");
    // The name region is longer than the string: `strchr` and `strnlen` load a
    // whole sixteen-byte vector from the aligned address, and libc expects the
    // page to absorb it.
    let mut name = b"1.2.3.4.example.com@x\0".to_vec();
    name.resize(256, 0);
    memory.map_region(NAME, name).expect("the name maps");
    memory
        .map_region(HOST, vec![0x7e; 64])
        .expect("the host maps");
    memory
}

fn translated(memory: &mut GuestMemory) -> u64 {
    let runtime = TranslationRuntime::new(map());
    let mut context = GuestContext::entered_at(NETNAME2HOST_AT);
    context.registers = [0; 31];
    context.registers[0] = NAME;
    context.registers[1] = HOST;
    context.registers[2] = HOST_LENGTH;
    context.sp = memory.stack_pointer();
    context.steps = MAX_EXECUTION_STEPS as u64;
    context.memory = memory;
    runtime
        .call(NETNAME2HOST_AT, &mut context)
        .expect("the unit returns")
}

fn interpreted(memory: &mut GuestMemory) -> u64 {
    let bodies: Vec<(u64, &[u8])> = vec![
        (STRCHR_AT, STRCHR),
        (STRCPY_AT, STRCPY),
        (STRNLEN_AT, STRNLEN),
        (MEMCPY_AT, MEMCPY),
        (MEMSET_AT, MEMSET),
        (NETNAME2HOST_AT, NETNAME2HOST),
    ];
    let plan =
        ReferenceInterpreter::compile_unit(&bodies, NETNAME2HOST_AT).expect("the unit compiles");
    plan.execute_with_state(
        [NAME, HOST, HOST_LENGTH, 0, 0, 0],
        memory,
        MAX_EXECUTION_STEPS,
    )
    .expect("the interpreter runs the unit")
    .registers[0]
}

fn host(memory: &GuestMemory) -> Vec<u8> {
    (0..64)
        .map(|index| memory.read_width(HOST + index, 1).expect("a byte") as u8)
        .collect()
}

#[test]
fn the_specimen_answers_what_qemu_answers() {
    for (name, run) in [
        ("translator", translated as fn(&mut GuestMemory) -> u64),
        ("interpreter", interpreted as fn(&mut GuestMemory) -> u64),
    ] {
        let mut memory = sandbox();
        eprintln!(
            "{name}: first name byte = {:?}",
            memory.read_width(NAME, 1).unwrap_or(0) as u8 as char
        );
        let returned = run(&mut memory);
        assert_eq!(returned, 1, "{name}: the call reports success");
        let bytes = host(&memory);
        assert_eq!(
            &bytes[..18],
            b"2.3.4.example.com\0",
            "{name}: the text after the first dot, up to the @"
        );
        assert_eq!(
            &bytes[18..32],
            &[0u8; 14][..],
            "{name}: strncpy pads the destination with zeros out to the length"
        );
        assert_eq!(
            bytes[32], 0,
            "{name}: the body writes its own terminator at host[length]"
        );
        assert_eq!(
            &bytes[33..],
            &vec![0x7e; 31][..],
            "{name}: nothing past host[length] was written"
        );
    }
}

/// The same answer, printed for `scripts/netname2host-oracle-check.py` to read
/// beside qemu's. This test asserts nothing: its output is the input to the
/// comparison, and the comparison is what fails when the two sides disagree.
#[test]
fn report_the_answers_for_the_oracle_harness() {
    for (name, run) in [
        ("translator", translated as fn(&mut GuestMemory) -> u64),
        ("interpreter", interpreted as fn(&mut GuestMemory) -> u64),
    ] {
        let mut memory = sandbox();
        let returned = run(&mut memory);
        let bytes = host(&memory);
        let hex: String = bytes[..64]
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        println!("engine {name} return {returned} host {hex}");
    }
}

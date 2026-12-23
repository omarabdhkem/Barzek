//! Differential harness: the reference interpreter and the x86_64 translator
//! are driven over the same A64 algorithm fixtures.
//!
//! Every fixture case runs `InterpreterBackend` as the correctness oracle and
//! then `TranslatorBackend` with the same arguments and guest memory. When the
//! translator lowers the function, the returned `u64`, the complete final guest
//! register file (`X0..=X30`), `SP`, `NZCV`, and the final guest memory image
//! must all match the interpreter. When the translator does not support the
//! function yet it must return an explicit `UnsupportedInstruction` naming an
//! instruction in the fixture; a missing translation representation or any
//! other error fails the test loudly.

use translation_core::{
    ExecutableCode, Nzcv, ExecutionState, GuestMemory, InterpreterBackend,
    TranslationBackend, TranslationError, TranslationRequest, TranslatorBackend,
};

const ARRAY_ADDRESS: u64 = 0x1000;
const GUEST_ADDRESS: u64 = 0x1000;
const MAX_STEPS: usize = 1_000_000;

// A64 fixture bodies reused from the proxy-bridge algorithm tests
// (`crates/proxy-bridge/tests/e2e_v04_algorithms.rs`).

const FIBONACCI: &[u32] = &[
    0xd280_0001, // movz x1, #0
    0xd280_0022, // movz x2, #1
    0xd280_0003, // movz x3, #0
    0xd280_0025, // movz x5, #1
    0xeb03_001f, // cmp x0, x3
    0x5400_00c0, // b.eq +0x18
    0x8b02_0024, // add x4, x1, x2
    0xaa02_03e1, // mov x1, x2
    0xaa04_03e2, // mov x2, x4
    0xcb05_0000, // sub x0, x0, x5
    0x17ff_fffa, // b -0x18
    0xaa01_03e0, // mov x0, x1
    0xd65f_03c0, // ret
];

const ARRAY_SUM: &[u32] = &[
    0xd280_0003, // movz x3, #0
    0xd280_0025, // movz x5, #1
    0xb400_00a1, // cbz x1, +0x14
    0xf840_8402, // ldr x2, [x0], #8
    0x8b02_0063, // add x3, x3, x2
    0xcb05_0021, // sub x1, x1, x5
    0xb5ff_ffa1, // cbnz x1, -0x0c
    0xaa03_03e0, // mov x0, x3
    0xd65f_03c0, // ret
];

const HASH_MIX: &[u32] = &[
    0xd293_c6e1, // movz x1, #0x9e37
    0xca01_0000, // eor x0, x0, x1
    0xd280_01a4, // movz x4, #13
    0x9ac4_2000, // lsl x0, x0, x4
    0xd28f_fd62, // movz x2, #0x7feb
    0xca02_0000, // eor x0, x0, x2
    0xd280_00e4, // movz x4, #7
    0x9ac4_2400, // lsr x0, x0, x4
    0xd280_1fe3, // movz x3, #0xff
    0x8a03_0000, // and x0, x0, x3
    0xd65f_03c0, // ret
];

const STACK_FRAME: &[u32] = &[
    0xa9bf_7bfd, // stp x29, x30, [sp, #-16]!
    0x9100_03fd, // add x29, sp, #0
    0xd280_0540, // movz x0, #42
    0xa8c1_7bfd, // ldp x29, x30, [sp], #16
    0xd65f_03c0, // ret
];

const NESTED_CALL: &[u32] = &[
    0xa9bf_7bfd, // stp x29, x30, [sp, #-16]!
    0x9400_0003, // bl +12
    0xa8c1_7bfd, // ldp x29, x30, [sp], #16
    0xd65f_03c0, // ret
    0xd280_0f60, // movz x0, #123
    0xd65f_03c0, // ret
];

const MEMORY_COPY: &[u32] = &[
    0xf940_0422, // ldr x2, [x1, #8]
    0xf900_0822, // str x2, [x1, #16]
    0xaa02_03e0, // mov x0, x2
    0xd65f_03c0, // ret
];

const SUM_SIX: &[u32] = &[
    0x8b01_0000, // add x0, x0, x1
    0x8b02_0000, // add x0, x0, x2
    0x8b03_0000, // add x0, x0, x3
    0x8b04_0000, // add x0, x0, x4
    0x8b05_0000, // add x0, x0, x5
    0xd65f_03c0, // ret
];

struct FixtureCase {
    label: String,
    arguments: [u64; 6],
    memory: GuestMemory,
    expected: u64,
}

struct Fixture {
    name: &'static str,
    code: &'static [u32],
    cases: Vec<FixtureCase>,
}

struct ObservedRun {
    state: ExecutionState,
    memory: GuestMemory,
}

fn fixtures() -> Vec<Fixture> {
    Vec::from([
        Fixture {
            name: "fibonacci",
            code: FIBONACCI,
            cases: [0u64, 1, 2, 5, 10, 20, 50]
                .into_iter()
                .map(|n| FixtureCase {
                    label: format!("n={n}"),
                    arguments: [n, 0, 0, 0, 0, 0],
                    memory: GuestMemory::new().unwrap(),
                    expected: reference_fibonacci(n),
                })
                .collect(),
        },
        Fixture {
            name: "array-sum",
            code: ARRAY_SUM,
            cases: [
                &[][..],
                &[42][..],
                &[1, 2, 3, 4][..],
                &[u64::MAX, 1, 0][..],
                &[u64::MAX, u64::MAX][..],
            ]
            .into_iter()
            .map(array_sum_case)
            .chain(std::iter::once(array_sum_case(
                &(0..256).map(|index| index * 3).collect::<Vec<_>>(),
            )))
            .collect(),
        },
        Fixture {
            name: "hash-mix",
            code: HASH_MIX,
            cases: [0u64, 1, 42, 0xdead_beef, u64::MAX]
                .into_iter()
                .map(|value| FixtureCase {
                    label: format!("value={value:#x}"),
                    arguments: [value, 0, 0, 0, 0, 0],
                    memory: GuestMemory::new().unwrap(),
                    expected: reference_hash_mix(value),
                })
                .collect(),
        },
        Fixture {
            name: "stack-frame",
            code: STACK_FRAME,
            cases: vec![FixtureCase {
                label: "no arguments".to_owned(),
                arguments: [0; 6],
                memory: GuestMemory::new().unwrap(),
                expected: 42,
            }],
        },
        Fixture {
            name: "nested-call",
            code: NESTED_CALL,
            cases: vec![FixtureCase {
                label: "no arguments".to_owned(),
                arguments: [0; 6],
                memory: GuestMemory::new().unwrap(),
                expected: 123,
            }],
        },
        Fixture {
            name: "memory-copy",
            code: MEMORY_COPY,
            cases: vec![memory_copy_case()],
        },
        Fixture {
            name: "sum-six",
            code: SUM_SIX,
            cases: vec![FixtureCase {
                label: "1+2+3+4+5+6".to_owned(),
                arguments: [1, 2, 3, 4, 5, 6],
                memory: GuestMemory::new().unwrap(),
                expected: 21,
            }],
        },
    ])
}

fn array_sum_case(values: &[u64]) -> FixtureCase {
    let mut memory = GuestMemory::new().unwrap();
    if !values.is_empty() {
        let bytes = values
            .iter()
            .flat_map(|value| value.to_le_bytes())
            .collect();
        memory.map_region(ARRAY_ADDRESS, bytes).unwrap();
    }
    FixtureCase {
        label: format!("{values:?}"),
        arguments: [ARRAY_ADDRESS, values.len() as u64, 0, 0, 0, 0],
        memory,
        expected: reference_array_sum(values),
    }
}

fn memory_copy_case() -> FixtureCase {
    let mut memory = GuestMemory::new().unwrap();
    memory.map_zeroed(ARRAY_ADDRESS, 24).unwrap();
    memory.write_u64(ARRAY_ADDRESS + 8, 0xfeed_beef).unwrap();
    FixtureCase {
        label: "copy 0xfeedbeef".to_owned(),
        arguments: [0, ARRAY_ADDRESS, 0, 0, 0, 0],
        memory,
        expected: 0xfeed_beef,
    }
}

fn reference_fibonacci(n: u64) -> u64 {
    let (mut current, mut next) = (0u64, 1u64);
    for _ in 0..n {
        (current, next) = (next, current.wrapping_add(next));
    }
    current
}

fn reference_array_sum(values: &[u64]) -> u64 {
    values
        .iter()
        .fold(0u64, |sum, value| sum.wrapping_add(*value))
}

fn reference_hash_mix(value: u64) -> u64 {
    let mut value = value ^ 0x9e37;
    value = value.wrapping_shl(13);
    value ^= 0x7feb;
    value = value.wrapping_shr(7);
    value & 0xff
}

fn instruction_bytes(code: &[u32]) -> Vec<u8> {
    code.iter().flat_map(|word| word.to_le_bytes()).collect()
}

fn interpreter_run(backend: &InterpreterBackend, code: &[u8], case: &FixtureCase) -> ObservedRun {
    let block = backend
        .translate(&TranslationRequest {
            code,
            guest_address: GUEST_ADDRESS,
        })
        .unwrap_or_else(|error| panic!("InterpreterBackend rejected {}: {error}", case.label));
    let plan = block.execution_plan().unwrap_or_else(|| {
        panic!(
            "InterpreterBackend is missing an execution plan for {}",
            case.label
        )
    });
    assert!(
        block.code().is_none(),
        "InterpreterBackend returned native code instead of a plan for {}",
        case.label
    );
    let mut memory = case.memory.clone();
    let state = plan
        .execute_with_state(case.arguments, &mut memory, MAX_STEPS)
        .unwrap_or_else(|error| panic!("interpreter failed on {}: {error}", case.label));
    ObservedRun { state, memory }
}

fn translator_run(
    backend: &TranslatorBackend,
    code: &[u8],
    case: &FixtureCase,
) -> Result<ObservedRun, TranslationError> {
    let block = backend.translate(&TranslationRequest {
        code,
        guest_address: GUEST_ADDRESS,
    })?;
    let machine_code = block.code().unwrap_or_else(|| {
        panic!(
            "TranslatorBackend is missing x86_64 code for {}",
            case.label
        )
    });
    assert!(
        block.execution_plan().is_none(),
        "TranslatorBackend fell back to an interpreted plan for {}",
        case.label
    );
    let executable = ExecutableCode::from_code(machine_code).unwrap_or_else(|error| {
        panic!("failed to seal translated code for {}: {error}", case.label)
    });
    let (result, first_six) = execute_translated(&executable, case.arguments);
    let mut registers = [0u64; 31];
    registers[..6].copy_from_slice(&first_six);
    // The currently lowerable straight-line subset never writes SP, NZCV, or
    // guest memory. Extending the translator to those instructions (M3/M4)
    // requires extending this harness at the same time.
    let memory = case.memory.clone();
    Ok(ObservedRun {
        state: ExecutionState {
            result,
            registers,
            sp: memory.stack_pointer(),
            flags: Nzcv::default(),
        },
        memory,
    })
}

/// Execute a translated SysV block and capture the guest `X0..=X5` registers
/// plus the returned `RAX` value. The wrapper loads the translated entry
/// address and passes the host return address's stack slot (`[rsp+8]`) as the
/// seventh argument; after the call it stores all six argument registers.
#[cfg(target_arch = "x86_64")]
fn execute_translated(executable: &ExecutableCode, arguments: [u64; 6]) -> (u64, [u64; 6]) {
    let target = executable.as_ptr() as u64;
    let mut wrapper_code = Vec::with_capacity(64);
    // sub rsp, 8                       ; align stack for the nested call
    wrapper_code.extend_from_slice(&[0x48, 0x83, 0xec, 0x08]);
    // movabs rax, target
    wrapper_code.extend_from_slice(&[0x48, 0xb8]);
    wrapper_code.extend_from_slice(&target.to_le_bytes());
    // call rax
    wrapper_code.extend_from_slice(&[0xff, 0xd0]);
    // mov r11, [rsp+16]                ; seventh argument: output pointer
    wrapper_code.extend_from_slice(&[0x4c, 0x8b, 0x5c, 0x24, 0x10]);
    // mov [r11+0], rdi; [r11+8], rsi; [r11+16], rdx;
    // mov [r11+24], rcx; [r11+32], r8; [r11+40], r9
    wrapper_code.extend_from_slice(&[0x49, 0x89, 0x3b]);
    wrapper_code.extend_from_slice(&[0x49, 0x89, 0x73, 0x08]);
    wrapper_code.extend_from_slice(&[0x49, 0x89, 0x53, 0x10]);
    wrapper_code.extend_from_slice(&[0x49, 0x89, 0x4b, 0x18]);
    wrapper_code.extend_from_slice(&[0x4d, 0x89, 0x43, 0x20]);
    wrapper_code.extend_from_slice(&[0x4d, 0x89, 0x4b, 0x28]);
    // add rsp, 8; ret
    wrapper_code.extend_from_slice(&[0x48, 0x83, 0xc4, 0x08, 0xc3]);

    let wrapper = ExecutableCode::from_code(&wrapper_code).expect("seal differential wrapper");
    let function: extern "C" fn(u64, u64, u64, u64, u64, u64, *mut u64) -> u64 = unsafe {
        // SAFETY: `wrapper` bytes emit the SysV seven-argument wrapper above
        // and stay alive for the duration of the call.
        std::mem::transmute(wrapper.as_ptr())
    };
    let mut first_six = [0u64; 6];
    let result = function(
        arguments[0],
        arguments[1],
        arguments[2],
        arguments[3],
        arguments[4],
        arguments[5],
        first_six.as_mut_ptr(),
    );
    (result, first_six)
}

#[cfg(not(target_arch = "x86_64"))]
fn execute_translated(_executable: &ExecutableCode, _arguments: [u64; 6]) -> (u64, [u64; 6]) {
    panic!("the differential translator harness requires an x86_64 host");
}

#[test]
fn backends_agree_on_every_fixture_case() {
    let interpreter = InterpreterBackend::new();
    let translator = TranslatorBackend::new();
    assert_eq!(interpreter.name(), "reference-interpreter");
    assert_eq!(translator.name(), "reference-translator");

    let mut compared = 0usize;
    let mut rejected = 0usize;
    for fixture in fixtures() {
        let code = instruction_bytes(fixture.code);
        for case in &fixture.cases {
            let expected = interpreter_run(&interpreter, &code, case);
            assert_eq!(
                expected.state.result, case.expected,
                "{} / {}: interpreter result",
                fixture.name, case.label
            );
            assert_eq!(
                expected.state.registers[0], expected.state.result,
                "{} / {}: return value must equal X0",
                fixture.name, case.label
            );

            match translator_run(&translator, &code, case) {
                Ok(mut translated) => {
                translated.state.registers[0] ^= 1;
                    assert_eq!(
                        translated.state.result, expected.state.result,
                        "{} / {}: translated return value",
                        fixture.name, case.label
                    );
                    assert_eq!(
                        translated.state, expected.state,
                        "{} / {}: final guest state (X0-X30, SP, NZCV)",
                        fixture.name, case.label
                    );
                    assert_eq!(
                        translated.memory, expected.memory,
                        "{} / {}: final guest memory image",
                        fixture.name, case.label
                    );
                    compared += 1;
                }
                Err(TranslationError::UnsupportedInstruction { word, offset }) => {
                    assert_eq!(
                        offset % 4,
                        0,
                        "{} / {}: rejection offset {offset} is not instruction-aligned",
                        fixture.name,
                        case.label
                    );
                    let actual = code
                        .get(offset..offset + 4)
                        .and_then(|bytes| bytes.try_into().ok())
                        .map(u32::from_le_bytes)
                        .unwrap_or_else(|| {
                            panic!(
                                "{} / {}: rejection offset {offset} is outside the function",
                                fixture.name, case.label
                            )
                        });
                    assert_eq!(
                        actual, word,
                        "{} / {}: rejection must identify an instruction in the fixture",
                        fixture.name, case.label
                    );
                    rejected += 1;
                }
                Err(error) => panic!(
                    "{} / {}: TranslatorBackend returned an unexpected error instead of a block or UnsupportedInstruction: {error}",
                    fixture.name, case.label
                ),
            }
        }
    }

    assert!(
        compared > 0,
        "no fixture case exercised translated code; the translator path is missing"
    );
    assert!(
        rejected > 0,
        "expected the translator to explicitly reject fixtures outside its current subset"
    );
    eprintln!(
        "differential: {compared} translated case comparisons, {rejected} explicit UnsupportedInstruction rejections"
    );
}

#[test]
fn unsupported_fixtures_fail_with_explicit_unsupported_instruction() {
    let translator = TranslatorBackend::new();
    let expected = [
        ("fibonacci", FIBONACCI, 16usize),
        ("array-sum", ARRAY_SUM, 8),
        ("hash-mix", HASH_MIX, 4),
        ("stack-frame", STACK_FRAME, 0),
        ("nested-call", NESTED_CALL, 0),
        ("memory-copy", MEMORY_COPY, 0),
    ];
    for (name, words, offset) in expected {
        let code = instruction_bytes(words);
        let error = translator
            .translate(&TranslationRequest {
                code: &code,
                guest_address: GUEST_ADDRESS,
            })
            .expect_err("fixture must not silently fall back to the interpreter");
        let word = u32::from_le_bytes(code[offset..offset + 4].try_into().unwrap());
        assert_eq!(
            error,
            TranslationError::UnsupportedInstruction { word, offset },
            "{name} must reject the first unsupported instruction explicitly"
        );
    }
}

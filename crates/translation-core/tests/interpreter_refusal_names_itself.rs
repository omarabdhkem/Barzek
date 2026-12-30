//! The interpreter's refusal says it is the interpreter.
//!
//! Two instructions have a lowering and no interpreter arm: `MSR TPIDR_EL0, Xt`
//! writes the guest thread pointer through the context, and `DC ZVA, Xt` zeroes
//! a cache line through the memory bridge. Both are executed by the translated
//! path. The interpreter used to refuse them with `word: 0`, which reads as the
//! decoder's refusal for a word the decoder accepts - the one thing the
//! two-layer refusal exists to prevent.
//!
//! This test pins the asymmetry as it stands, on both backends: the translated
//! path runs the word, the interpreter refuses it and names itself and the word.
//! The day the interpreter executes them, the second half of each case fails,
//! which is the intended way for a gap like this to close.

use translation_core::{
    CodeMap, EngineError, GuestContext, GuestMemory, MAX_EXECUTION_STEPS, ReferenceInterpreter,
    TranslationError, TranslationRuntime,
};

const BODY: u64 = 0x1000;
const LINE: u64 = 0x8000;

/// `msr tpidr_el0, x0` and `dc zva, x3`, each followed by `ret`.
const CASES: [(u32, &str); 2] = [
    (0xd51b_d040, "msr tpidr_el0, x0"),
    (0xd50b_7423, "dc zva, x3"),
];

fn words(case: u32) -> Vec<u8> {
    [case, 0xd65f_03c0]
        .iter()
        .flat_map(|word| word.to_le_bytes())
        .collect()
}

fn sandbox() -> GuestMemory {
    let mut memory = GuestMemory::new().expect("guest memory");
    // A whole cache line plus slack, because `dc zva` writes one line and the
    // bridge moves sixteen bytes at a time.
    memory
        .map_region(LINE, vec![0x5a; 256])
        .expect("the line maps");
    memory
}

fn translated(memory: &mut GuestMemory, case: u32) -> Result<u64, EngineError> {
    let mut map = CodeMap::new();
    map.insert(BODY, words(case)).expect("the body maps");
    let runtime = TranslationRuntime::new(map);
    let mut context = GuestContext::entered_at(BODY);
    context.registers = [0; 31];
    context.registers[0] = LINE;
    context.registers[3] = LINE;
    context.sp = memory.stack_pointer();
    context.steps = MAX_EXECUTION_STEPS as u64;
    context.memory = memory;
    runtime.call(BODY, &mut context)
}

fn interpreted(memory: &mut GuestMemory, case: u32) -> Result<u64, TranslationError> {
    let body = words(case);
    let plan = ReferenceInterpreter::compile_at(&body, BODY).expect("the body compiles");
    plan.execute_with_state([LINE, 0, 0, LINE, 0, 0], memory, MAX_EXECUTION_STEPS)
        .map(|state| state.result)
}

#[test]
fn the_interpreter_refuses_what_only_the_translator_runs() {
    for (case, name) in CASES {
        let mut memory = sandbox();
        let translated = translated(&mut memory, case);
        assert!(
            translated.is_ok(),
            "{name}: the translated path runs it, got {translated:?}"
        );

        let mut memory = sandbox();
        let error = interpreted(&mut memory, case)
            .expect_err("the interpreter has no arm for this instruction");
        assert_eq!(
            error,
            TranslationError::NotExecuted {
                word: case,
                offset: 0
            },
            "{name}: the refusal names the word and the side that refused"
        );
        let text = error.to_string();
        assert!(
            text.contains("decodes"),
            "{name}: it says the decoder read the word: {text}"
        );
        assert!(
            text.contains("reference interpreter"),
            "{name}: and that the interpreter is what stopped: {text}"
        );
        assert!(
            !text.contains("unsupported ARM64 instruction"),
            "{name}: it does not read like a decoder refusal: {text}"
        );
    }
}

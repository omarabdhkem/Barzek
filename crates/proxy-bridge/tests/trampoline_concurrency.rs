use std::sync::{Arc, Barrier};

use proxy_bridge::abi_bridge::create_translated_trampoline;
use translation_core::{TranslationBackend, TranslationRequest, TranslatorBackend};

#[test]
#[cfg(target_arch = "x86_64")]
fn concurrent_trampoline_calls_use_independent_guest_memory() {
    // ldr x0, [x1]; add x0, x0, x2; str x0, [x1]; ret
    let bytes: Vec<u8> = [0xf940_0020u32, 0x8b02_0000, 0xf900_0020, 0xd65f_03c0]
        .into_iter()
        .flat_map(u32::to_le_bytes)
        .collect();
    let block = TranslatorBackend::new()
        .translate(&TranslationRequest {
            code: &bytes,
            guest_address: 0,
        })
        .expect("translate guest-memory increment");
    let executable = create_translated_trampoline(block.code().unwrap(), 0)
        .expect("create translated trampoline");

    // SAFETY: the trampoline takes six u64 arguments and returns the guest X0
    // value in RAX.
    let increment: extern "C" fn(u64, u64, u64, u64, u64, u64) -> u64 =
        unsafe { std::mem::transmute(executable.as_ptr()) };
    assert_eq!(increment(0, 0x7fff_0000_0000 - 8, 1, 0, 0, 0), 1);
    let start = Arc::new(Barrier::new(3));
    let workers: Vec<_> = (0..2)
        .map(|_| {
            let start = Arc::clone(&start);
            std::thread::spawn(move || {
                start.wait();
                increment(0, 0x7fff_0000_0000 - 8, 1, 0, 0, 0)
            })
        })
        .collect();

    start.wait();
    for worker in workers {
        assert_eq!(worker.join().expect("trampoline worker must not panic"), 1);
    }
}

//! On-demand translation of call targets.
//!
//! A call that leaves the body being translated is not resolved when the body is
//! translated. The emitted block carries the address of the [`TranslationRuntime`]
//! that produced it and calls [`dispatch_call`], which translates the target the
//! first time it executes and caches the block by the address it was entered at.
//!
//! The dispatcher follows the shape the memory helpers already use: the emitter
//! binds an `extern "C"` function with `sym` (see `read_memory_helper8` in
//! [`crate::translator`]) and passes it the guest address and the context. So the
//! block ABI is unchanged: guest state still lives in [`GuestContext`] and the
//! entry sequence is still the guest `X0..=X5` in the System V argument registers
//! plus the context as the seventh. What travels in addition is the runtime's own
//! address, which the translator knows when it emits the block.

use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::code_map::CodeMap;
use crate::error::TranslationError;
use crate::exec_mem::ExecutableCode;
use crate::translator::{GuestContext, translate_from_map_on_demand};

/// The fault recorded when a call target cannot be translated at run time.
///
/// Distinct from the guest memory and branch-target fault, which is `1`, and
/// from [`crate::STEP_BUDGET_FAULT`], which is `2`.
pub const CALL_TARGET_FAULT: u64 = 3;

type BlockEntry = extern "C" fn(u64, u64, u64, u64, u64, u64, *mut GuestContext) -> u64;

struct CachedBlock {
    /// Kept alive for as long as the entry is reachable: dropping it unmaps the
    /// executable pages the entry points into.
    _code: ExecutableCode,
    entry: BlockEntry,
}

/// The map and the cache a block calls through when a call leaves its own body.
///
/// A block names the runtime that produced it, so a block is valid only while
/// its runtime is alive, and the cache keyed by address is per-runtime.
pub struct TranslationRuntime {
    map: CodeMap,
    cache: Mutex<HashMap<u64, CachedBlock>>,
    translations: AtomicUsize,
    refusal: Mutex<Option<TranslationError>>,
    /// The emission shape every block this runtime produces is translated with.
    options: crate::translator::Options,
}

impl TranslationRuntime {
    /// Create a runtime over a code map with an empty cache.
    pub fn new(map: CodeMap) -> Self {
        Self {
            map,
            cache: Mutex::new(HashMap::new()),
            translations: AtomicUsize::new(0),
            refusal: Mutex::new(None),
            options: crate::translator::Options::default(),
        }
    }

    /// Create a runtime whose blocks are emitted with an explicit shape.
    pub fn with_options(map: CodeMap, options: crate::translator::Options) -> Self {
        Self {
            options,
            ..Self::new(map)
        }
    }

    /// How many targets have been translated on first execution.
    ///
    /// A cache hit is not a translation, so this counts misses: the number is
    /// what the cache is checkable against, not a call count.
    pub fn translations(&self) -> usize {
        self.translations.load(Ordering::SeqCst)
    }

    /// The addresses the cache holds, sorted.
    pub fn cached_addresses(&self) -> Vec<u64> {
        let mut addresses: Vec<u64> = self
            .cache
            .lock()
            .expect("cache lock")
            .keys()
            .copied()
            .collect();
        addresses.sort_unstable();
        addresses
    }

    /// The last run-time refusal, if the last dispatch could not lower its target.
    ///
    /// This is how a refusal names its address without changing the guest state
    /// layout: the block records the fault, and the caller reads the reason here.
    pub fn refusal(&self) -> Option<TranslationError> {
        self.refusal.lock().expect("refusal lock").clone()
    }

    /// The entry for `target`, translated and cached on first use.
    ///
    /// A refusal is not cached: an address that cannot be translated now may be
    /// translatable after the map changes, and a negative entry would hide that.
    fn block_for(&self, target: u64) -> Result<BlockEntry, TranslationError> {
        if let Some(block) = self.cache.lock().expect("cache lock").get(&target) {
            return Ok(block.entry);
        }
        let bytes = translate_from_map_on_demand(
            &self.map,
            target,
            self as *const Self as u64,
            self.options,
        )?;
        let code = ExecutableCode::from_code(&bytes).map_err(|error| {
            TranslationError::BackendUnavailable {
                reason: error.to_string(),
            }
        })?;
        let entry: BlockEntry = unsafe {
            // SAFETY: the bytes were produced by this crate's translator, which
            // emits the block ABI documented on `translate`.
            std::mem::transmute(code.as_ptr())
        };
        self.translations.fetch_add(1, Ordering::SeqCst);
        self.cache
            .lock()
            .expect("cache lock")
            .insert(target, CachedBlock { _code: code, entry });
        Ok(entry)
    }

    /// Whether `target` lowers, translating it on demand.
    ///
    /// This is the on-demand question a caller asks about its callee: the
    /// answer is cached by address, so a second ask costs a lookup, and the
    /// error is the callee's own refusal rather than the caller's.
    pub fn translates(&self, target: u64) -> Result<(), TranslationError> {
        self.block_for(target).map(|_| ())
    }

    /// Run the block at `target` against `context` and return the guest `X0`.
    ///
    /// The callee is entered with `X30 = 0`, so its outermost `ret` leaves to
    /// the host and control comes back here rather than into the caller's own
    /// block; the caller's return address is restored before returning. A
    /// non-recursive chain terminates for that reason, and a recursive one is
    /// step 4's chain budget rather than this function's.
    pub fn call(&self, target: u64, context: &mut GuestContext) -> u64 {
        // The host boundary is where a chain begins, so it is where the
        // allowance is set. Everything the chain enters from here shares it.
        context.steps = crate::MAX_EXECUTION_STEPS as u64;
        self.enter(target, context)
    }

    /// Enter `target` without touching the chain's allowance.
    ///
    /// This is what a call from inside a chain uses: the callee continues the
    /// budget its caller was given rather than starting a new one. `call` is the
    /// host boundary and sets the allowance before coming here; nothing else may.
    fn enter(&self, target: u64, context: &mut GuestContext) -> u64 {
        let entry = match self.block_for(target) {
            Ok(entry) => entry,
            Err(error) => {
                *self.refusal.lock().expect("refusal lock") = Some(error);
                context.fault = CALL_TARGET_FAULT;
                return 0;
            }
        };
        let saved_return = context.registers[30];
        context.registers[30] = 0;
        let [x0, x1, x2, x3, x4, x5] = [
            context.registers[0],
            context.registers[1],
            context.registers[2],
            context.registers[3],
            context.registers[4],
            context.registers[5],
        ];
        let result = entry(x0, x1, x2, x3, x4, x5, context);
        context.registers[0] = result;
        context.registers[30] = saved_return;
        result
    }
}

/// The entry an emitted block calls when a call leaves its own body.
///
/// # Safety
///
/// `runtime` must point at a live [`TranslationRuntime`] and `context` at a live
/// [`GuestContext`]; both are supplied by the block, which the translator emits
/// with the runtime's address baked in.
pub unsafe extern "C" fn dispatch_call(
    runtime: *const TranslationRuntime,
    target: u64,
    context: *mut GuestContext,
) -> u64 {
    // SAFETY: the caller guarantees both pointers are live for the call.
    let (runtime, context) = unsafe { (&*runtime, &mut *context) };
    runtime.enter(target, context)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::memory::GuestMemory;

    const CALLEE: [u32; 2] = [0xd280_0f60, 0xd65f_03c0]; // movz x0, #123; ret

    fn map_of(address: u64, words: &[u32]) -> CodeMap {
        let bytes: Vec<u8> = words.iter().flat_map(|word| word.to_le_bytes()).collect();
        let mut map = CodeMap::new();
        map.insert(address, bytes).expect("one region");
        map
    }

    fn context(memory: &mut GuestMemory) -> GuestContext {
        GuestContext {
            registers: [0; 31],
            sp: memory.stack_pointer(),
            flags: 0,
            fault: 0,
            steps: crate::MAX_EXECUTION_STEPS as u64,
            memory,
        }
    }

    /// `stp; bl +0xfc (-> 0x1100); ldp; ret`
    const CALLER: [u32; 4] = [0xa9bf_7bfd, 0x9400_003f, 0xa8c1_7bfd, 0xd65f_03c0];

    fn two_regions(callee: &[u32]) -> CodeMap {
        let mut map = CodeMap::new();
        let caller: Vec<u8> = CALLER.iter().flat_map(|word| word.to_le_bytes()).collect();
        let callee: Vec<u8> = callee.iter().flat_map(|word| word.to_le_bytes()).collect();
        map.insert(0x1000, caller).expect("caller region");
        map.insert(0x1100, callee).expect("callee region");
        map
    }

    #[test]
    fn a_call_into_another_body_is_resolved_when_it_executes() {
        let runtime = TranslationRuntime::new(two_regions(&CALLEE));
        let mut memory = GuestMemory::new().expect("guest memory");
        let mut context = context(&mut memory);
        assert_eq!(
            runtime.call(0x1000, &mut context),
            123,
            "the callee's value comes back through the caller"
        );
        assert_eq!(context.fault, 0);
        assert_eq!(
            runtime.translations(),
            2,
            "the caller and then the callee, each on first execution"
        );
        assert_eq!(runtime.cached_addresses(), vec![0x1000, 0x1100]);
    }

    #[test]
    fn a_caller_whose_callee_cannot_lower_still_lowers_and_refuses_at_execution() {
        // `svc #0` is outside the supported subset, so the callee cannot be
        // translated. The caller must not inherit that: it lowers, and the
        // refusal arrives when the call executes, naming the address.
        let unsupported: [u32; 2] = [0xd400_0001, 0xd65f_03c0];
        let runtime = TranslationRuntime::new(two_regions(&unsupported));
        let mut memory = GuestMemory::new().expect("guest memory");
        let mut context = context(&mut memory);
        let result = runtime.call(0x1000, &mut context);
        assert_eq!(context.fault, CALL_TARGET_FAULT, "the call faulted");
        assert_eq!(result, 0);
        assert!(
            runtime.cached_addresses().contains(&0x1000),
            "the caller was translated and cached"
        );
        assert!(
            !runtime.cached_addresses().contains(&0x1100),
            "the callee was refused and is not cached"
        );
        match runtime.refusal() {
            Some(TranslationError::UnsupportedInstruction { .. }) => {}
            other => panic!("expected the callee's refusal, got {other:?}"),
        }
    }

    #[test]
    fn a_conditional_branch_out_of_the_body_dispatches_only_when_taken() {
        // `cbz x0, +0x100` to the callee at 0x1100, then `movz x0, #7; ret`.
        const CALLER: [u32; 4] = [0xb400_0800, 0xd280_00e0, 0xd65f_03c0, 0xd503_201f];
        let mut map = CodeMap::new();
        let caller: Vec<u8> = CALLER.iter().flat_map(|word| word.to_le_bytes()).collect();
        let callee: Vec<u8> = CALLEE.iter().flat_map(|word| word.to_le_bytes()).collect();
        map.insert(0x1000, caller).expect("caller region");
        map.insert(0x1100, callee).expect("callee region");

        let runtime = TranslationRuntime::new(map);
        let mut memory = GuestMemory::new().expect("guest memory");
        let mut taken = context(&mut memory);
        assert_eq!(
            runtime.call(0x1000, &mut taken),
            123,
            "x0 == 0 takes the branch"
        );

        let mut memory = GuestMemory::new().expect("guest memory");
        let mut fallthrough = context(&mut memory);
        fallthrough.registers[0] = 1;
        assert_eq!(
            runtime.call(0x1000, &mut fallthrough),
            7,
            "x0 != 0 stays in the body"
        );
    }

    #[test]
    fn a_target_is_translated_once_and_then_cached() {
        let runtime = TranslationRuntime::new(map_of(0x1000, &CALLEE));
        let mut memory = GuestMemory::new().expect("guest memory");
        let mut context = context(&mut memory);
        assert_eq!(runtime.call(0x1000, &mut context), 123);
        assert_eq!(runtime.translations(), 1, "one target translated");
        assert_eq!(runtime.cached_addresses(), vec![0x1000]);
        assert_eq!(runtime.call(0x1000, &mut context), 123);
        assert_eq!(
            runtime.translations(),
            1,
            "the second call is a cache hit, not a translation"
        );
        assert_eq!(context.fault, 0);
    }

    #[test]
    fn a_target_outside_every_region_is_refused_by_address_and_not_cached() {
        let runtime = TranslationRuntime::new(map_of(0x1000, &CALLEE));
        let mut memory = GuestMemory::new().expect("guest memory");
        let mut context = context(&mut memory);
        assert_eq!(runtime.call(0x9000, &mut context), 0);
        assert_eq!(context.fault, CALL_TARGET_FAULT);
        assert_eq!(
            runtime.refusal(),
            Some(TranslationError::CallTargetOutsideImage { target: 0x9000 })
        );
        assert!(
            runtime.cached_addresses().is_empty(),
            "a refusal is not cached"
        );
        assert_eq!(runtime.translations(), 0);
    }

    /// A PLT-shaped stub: `adrp x16, #0x3000; add x16, x16, #0x18; ldr x17,
    /// [x16]; br x17`. The register names no callee; the slot does.
    const PLT_STUB: [u32; 4] = [0xd000_0010, 0x9100_6210, 0xf940_0211, 0xd61f_0220];

    #[test]
    fn an_indirect_call_to_an_address_outside_the_image_is_refused_by_address() {
        // The slot the loader recorded holds an address no region covers. The
        // refusal names that address, at the moment it is known, and the call
        // does not run: no panic, and no jump to a value the map cannot vouch
        // for.
        let mut map = map_of(0x1000, &PLT_STUB);
        map.insert_slot(0x3018, 0x9000);
        let runtime = TranslationRuntime::new(map);
        let mut memory = GuestMemory::new().expect("guest memory");
        // The stub's `ldr` reads the slot, so the page it lives in has to be
        // there; what it reads is not what the call goes through, the map is.
        memory.map_zeroed(0x3000, 0x100).expect("slot page");
        let mut context = context(&mut memory);
        assert_eq!(runtime.call(0x1000, &mut context), 0);
        assert_eq!(context.fault, CALL_TARGET_FAULT);
        assert_eq!(
            runtime.refusal(),
            Some(TranslationError::CallTargetOutsideImage { target: 0x9000 }),
            "the refusal names the address the slot held"
        );
        assert_eq!(
            runtime.cached_addresses(),
            vec![0x1000],
            "only the caller was translated; the refused target never was"
        );
    }

    #[test]
    fn the_callee_returns_to_its_caller_with_the_callers_return_address_restored() {
        let runtime = TranslationRuntime::new(map_of(0x1000, &CALLEE));
        let mut memory = GuestMemory::new().expect("guest memory");
        let mut context = context(&mut memory);
        context.registers[30] = 0x2000;
        assert_eq!(runtime.call(0x1000, &mut context), 123);
        assert_eq!(
            context.registers[30], 0x2000,
            "the caller's return address is restored"
        );
    }
}

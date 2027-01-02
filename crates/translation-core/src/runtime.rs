//! On-demand translation of call targets.
//!
//! A call that leaves the body being translated is not resolved when the body is
//! translated. The emitted block carries the address of the [`TranslationRuntime`]
//! that produced it hands the address back to the dispatcher loop in
//! [`TranslationRuntime`], which translates the target the first time it
//! executes, caches the block by the address it was entered at, and enters it in
//! the same host frame.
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

use crate::code_map::{CodeMap, CodeMapError};
use crate::error::TranslationError;
use crate::exec_mem::ExecutableCode;
use crate::interpreter::{ExecutionStop, GuestState, Nzcv, ReferenceInterpreter};
use crate::memory::GuestMemory;
use crate::translator::{GuestContext, translate_from_map_on_demand};

/// The fault recorded when a call target cannot be translated at run time.
///
/// Distinct from the guest memory and branch-target fault, which is `1`, and
/// from [`crate::STEP_BUDGET_FAULT`], which is `2`.
pub const CALL_TARGET_FAULT: u64 = 3;

/// The return address the chain root's frame carries, and the only one that
/// ends a chain.
///
/// It is not a guest address: a loader places an image far below this, so a
/// `br` or `blr` here faults like any other address no body starts at. [`call`]
/// writes it into `X30` before it enters the root, so the outermost `ret` names
/// it - and a guest that returns to zero, which is what a null return address or
/// a corrupted stack looks like, no longer names the host's frame by accident.
///
/// Zero was the marker before this, and zero is a guest address a program can
/// really branch to: that is the defect the previous commit fixed for branches
/// and this one fixes for returns.
pub const HOST_FRAME: u64 = u64::MAX;

/// What ended a guest run without a result.
///
/// The engine's own failure channel, separate from the value: a run either
/// returns the guest's `X0` or one of these, and never a value that has to be
/// read against a second field to know which it is. The fault codes stay on
/// [`GuestContext`] because they are the block ABI's own record; this is the
/// answer built from them.
///
/// `Internal` exists because a defect in this crate is not a guest fault, and a
/// person reading a log at three in the morning must not be sent looking at the
/// guest for it. The boundary still has one channel to report through, so an
/// internal defect leaves through it too - with wording that says where to look.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EngineError {
    /// The guest touched memory it does not own.
    ///
    /// The address is the one the guest used, when the block recorded one: the
    /// entry guard and the fault a body falls into when it runs off its end name
    /// no address, because nothing the guest did named one.
    GuestMemory {
        /// The address the guest used, when the block recorded one.
        address: Option<u64>,
        /// The guest address of the instruction that touched it, when the
        /// block recorded one.
        ///
        /// The same validity flag guards both: a block that names an address
        /// has already stored the instruction it belongs to, and a fault with
        /// no address is a fault no instruction caused - the entry guard, or a
        /// body that ran off its end.
        pc: Option<u64>,
    },
    /// The guest used up the chain's step budget.
    StepBudget {
        /// The budget the chain was given, which it used up.
        max_steps: u64,
    },
    /// The guest branched, called or returned to an address no body starts at.
    CallTarget {
        /// The address the guest tried to enter.
        target: u64,
        /// The translator's own refusal for that address, when it produced one.
        refusal: Option<crate::TranslationError>,
    },
    /// The guest raised an exception, breakpoint or halt with an instruction.
    Exception {
        /// The fault code the block recorded: exception, breakpoint or halt.
        code: u64,
        /// The immediate of the instruction that raised it.
        immediate: u64,
        /// The guest address of that instruction.
        pc: u64,
    },
    /// A defect in the engine or the bridge, not in the guest.
    Internal {
        /// What the engine found wrong with itself, in its own words.
        what: String,
    },
}

impl std::fmt::Display for EngineError {
    /// The one place a run's failure becomes text.
    ///
    /// The bridge renders its error string from here rather than assembling its
    /// own, so the same failure cannot read two ways depending on which path
    /// reported it. Wording that names a fault code is deliberately not used:
    /// the code is an ABI detail, and the reader wants to know what happened.
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::GuestMemory {
                address: Some(address),
                pc: Some(pc),
            } => write!(
                formatter,
                "guest memory access failed at {address:#x}, in the instruction at {pc:#x}"
            ),
            Self::GuestMemory {
                address: Some(address),
                pc: None,
            } => write!(formatter, "guest memory access failed at {address:#x}"),
            Self::GuestMemory { address: None, .. } => {
                write!(
                    formatter,
                    "guest memory access failed at an address the guest did not name"
                )
            }
            Self::StepBudget { max_steps } => write!(
                formatter,
                "execution fault: the step budget of {max_steps} steps is exhausted"
            ),
            Self::CallTarget {
                target,
                refusal: Some(refusal),
            } => write!(formatter, "call target {target:#x} was refused: {refusal}"),
            Self::CallTarget {
                target,
                refusal: None,
            } => write!(
                formatter,
                "call target {target:#x} is not a body this map holds"
            ),
            Self::Exception { immediate, pc, .. } => write!(
                formatter,
                "the guest raised an exception (immediate {immediate}) at {pc:#x}"
            ),
            Self::Internal { what } => {
                write!(formatter, "engine defect, not a guest fault: {what}")
            }
        }
    }
}

/// What a block hands back to the chain's dispatcher.
///
/// The block ABI: guest `X0..=X5` arrive in the host argument registers, the
/// context arrives seventh, and this comes back in `rax:rdx`. `next` is the
/// guest address the chain continues at, or zero when a `ret` returned through
/// the chain root - a fact the block states in `GuestContext::returned`, since
/// zero is also a guest address a branch can name. `result` is the guest `X0`
/// the chain ended with.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Outcome {
    /// The guest `X0` the chain ended with.
    ///
    /// First, so it comes back in `rax` where the block ABI has always put the
    /// result: a caller that enters a block directly, without a dispatcher, reads
    /// the guest `X0` exactly as it did before this type existed.
    pub result: u64,
    /// The guest address the chain continues at, or zero when a `ret` returned
    /// through the chain root.
    ///
    /// Second, in `rdx`, which the block ABI did not previously define. Only the
    /// dispatcher loop reads it, and it is the one thing a direct caller cannot
    /// act on: it has no map to enter the address through.
    ///
    /// Zero on its own does not end a chain. The dispatcher reads
    /// [`GuestContext::returned`](crate::GuestContext) beside it, because a
    /// `blr` or `br` to address zero hands back the same zero and is a branch to
    /// an address no body starts at, which faults.
    pub next: u64,
}

/// The block ABI as a callable: guest `X0..=X5`, then the context.
///
/// Public because a benchmark measures the block without the dispatcher, and
/// `#[doc(hidden)]` with [`TranslationRuntime::entry`] for the same reason the
/// fixtures module is: it is test support, it is not API, and nothing in the
/// engine calls it.
#[doc(hidden)]
pub type BlockEntry = extern "C" fn(u64, u64, u64, u64, u64, u64, *mut GuestContext) -> Outcome;

struct CachedBlock {
    /// Kept alive for as long as the entry is reachable: dropping it unmaps the
    /// executable pages the entry points into.
    _code: ExecutableCode,
    entry: BlockEntry,
    /// The guest ranges this translation covers, as the translator reported them.
    ///
    /// A body discovered after the block was cached may sit inside one of these,
    /// and then the block is running bytes that are no longer the map's answer.
    /// The ranges come from the translator rather than from the map because the
    /// translator is what decided where the block ends.
    covered: Vec<(u64, u64)>,
}

/// One body the run entered, with the guest stack pointer it was entered at.
///
/// The address alone says where the guest went; the stack pointer says what it
/// thought its frame was when it got there. A chain that walks into a body with
/// a zero or wandering SP looks exactly like a healthy chain in a list of
/// addresses, and this is what tells the two apart.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TraceEntry {
    /// The body's first guest address.
    pub body: u64,
    /// The guest stack pointer at the moment the dispatcher entered the body.
    pub sp: u64,
}

impl std::fmt::Display for TraceEntry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:#018x} sp={:#018x}", self.body, self.sp)
    }
}

/// The map and the cache a block calls through when a call leaves its own body.
///
/// A block names the runtime that produced it, so a block is valid only while
/// its runtime is alive, and the cache keyed by address is per-runtime.
/// The guest state at one body's entry, kept so a fault can be replayed.
///
/// A host arms [`TranslationRuntime::arm_snapshots`] before a run, reads
/// [`TranslationRuntime::snapshot`] after it, and asks
/// [`TranslationRuntime::first_divergence`] where the translated path and the
/// reference interpreter first disagree in that body.
#[derive(Clone, Debug)]
pub struct BodySnapshot {
    /// The body's entry address.
    pub pc: u64,
    /// Guest `X0..=X30` at the entry.
    pub registers: [u64; 31],
    /// The guest stack pointer at the entry.
    pub sp: u64,
    /// The guest flags at the entry, in the low byte.
    pub flags: u64,
    /// The whole memory image at the entry.
    pub memory: GuestMemory,
}

/// The guest state at one body's entry, without the memory.
///
/// [`BodySnapshot`] carries a clone of guest memory, which is what a replay needs when it may
/// read or write anywhere - and what makes capturing *every* entry cost more than the defect
/// it would find: `busybox stat /` enters 81 bodies, so a snapshot per entry is 81 copies of
/// the address space. This is the same entry state minus the memory, which is enough to start
/// a replay that runs against the live memory and stops at its first store.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EntryState {
    /// The body's entry address.
    pub pc: u64,
    /// Guest `X0..=X30` at the entry.
    pub registers: [u64; 31],
    /// The guest stack pointer at the entry.
    pub sp: u64,
    /// The guest flags at the entry, in the low byte.
    pub flags: u64,
}

/// What a replay of one entry found, and how far it looked.
#[derive(Clone, Debug, Default)]
pub struct EntryReplay {
    /// How many instructions the two paths agreed on before the walk stopped.
    pub compared: usize,
    /// The address of the first instruction that writes memory, when the walk stopped there
    /// instead of at a disagreement. The walk does not execute it, so nothing after it in
    /// this body was compared.
    pub store_at: Option<u64>,
    /// The first instruction where the two paths disagreed, if they did.
    pub divergence: Option<Divergence>,
}

/// What a whole-body comparison found.
///
/// The body is run twice from the same entry state, each path on its own copy of the memory,
/// so a store is compared rather than ending the walk. `compared` is how many instructions the
/// two paths agreed on, `memory` is the first byte they wrote differently, and `stopped_at`
/// says where the walk ended without reaching the body's own end - a branch out of the body, a
/// word that does not decode, or the instruction budget.
#[derive(Clone, Debug, Default)]
pub struct BodyReplay {
    /// Instructions the two paths agreed on.
    pub compared: usize,
    /// The first instruction where the two paths disagreed, if they did.
    pub divergence: Option<Divergence>,
    /// The first byte the two paths wrote differently: its address and each side's value.
    pub memory: Option<(u64, u8, u8)>,
    /// Where the walk stopped without reaching the body's end, if it did.
    pub stopped_at: Option<u64>,
}

/// The first byte two memories disagree on, with each side's value.
///
/// Regions are compared in the order the memory reports them, so the answer is deterministic
/// for a given pair of memories. A region present on one side and not the other is a
/// difference at its first byte, which is what a store into unmapped memory would look like.
fn first_differing_byte(left: &GuestMemory, right: &GuestMemory) -> Option<(u64, u8, u8)> {
    let left: Vec<(u64, &[u8])> = left.regions().collect();
    let right: Vec<(u64, &[u8])> = right.regions().collect();
    for ((left_base, left_bytes), (right_base, right_bytes)) in left.iter().zip(right.iter()) {
        if left_base != right_base || left_bytes.len() != right_bytes.len() {
            return Some((*left_base, 0, 0));
        }
        if let Some(index) = left_bytes
            .iter()
            .zip(right_bytes.iter())
            .position(|(a, b)| a != b)
        {
            return Some((
                left_base + index as u64,
                left_bytes[index],
                right_bytes[index],
            ));
        }
    }
    None
}

/// Whether an instruction writes guest memory.
///
/// A replay that reads the live memory can run until the first store and no further: after a
/// store the two paths may legitimately differ in memory and there is no second copy to give
/// them. The list is the decoder's own variants - a new store form added there has to be
/// added here too, or a walk will step over it and compare a memory it has already changed.
fn writes_memory(word: u32) -> bool {
    use crate::arm64::Arm64Instruction as I;
    match crate::arm64::decode(word, 0) {
        Ok(I::Store { .. }) | Ok(I::StoreSized { .. }) | Ok(I::StoreExclusive { .. }) => true,
        Ok(I::LoadStoreRegisterOffset { load, .. })
        | Ok(I::LoadStoreIndexed { load, .. })
        | Ok(I::LoadStorePair { load, .. })
        | Ok(I::VectorLoadStore { load, .. })
        | Ok(I::VectorLoadStoreRegisterOffset { load, .. })
        | Ok(I::VectorLoadStorePair { load, .. }) => !load,
        _ => false,
    }
}

/// Where the translated path and the reference interpreter first disagree.
#[derive(Clone, Debug)]
pub struct Divergence {
    /// How many instructions ran before the one that differs.
    pub instruction: usize,
    /// The address of the instruction that differs.
    pub pc: u64,
    /// The word at that address.
    pub word: u32,
    /// The registers the translated path reached.
    pub translated: [u64; 31],
    /// The registers the interpreter reached from the same entry.
    pub interpreted: [u64; 31],
    /// The stack pointer the translated path reached.
    pub translated_sp: u64,
    /// The stack pointer the interpreter reached.
    pub interpreted_sp: u64,
    /// The flags the translated path reached, in the low byte.
    pub translated_flags: u64,
    /// The flags the interpreter reached.
    pub interpreted_flags: Nzcv,
}

/// A cache of translated blocks over one code map, with the dispatcher that
/// enters them, the instruments a host can turn on, and the refusal a failed
/// translation leaves behind.
pub struct TranslationRuntime {
    map: CodeMap,
    cache: Mutex<HashMap<u64, CachedBlock>>,
    translations: AtomicUsize,
    refusal: Mutex<Option<TranslationError>>,
    /// The emission shape every block this runtime produces is translated with.
    options: crate::translator::Options,
    /// The bodies this run entered, newest last, when a host asked for them.
    ///
    /// Off by default, because a normal run should not pay for it: the field is
    /// `None` and recording is one branch on a null check per entry. A host that
    /// wants to bisect a fault turns it on, runs, and reads [`Self::trace`] -
    /// nothing is printed, and nothing changes about the run itself.
    trace: Mutex<Option<std::collections::VecDeque<TraceEntry>>>,
    /// The most recent body entry, when a host asked for snapshots.
    ///
    /// One clone alive at a time: each body entry replaces the last, so a run
    /// pays one memory copy per body and a fault can be replayed from the body
    /// that produced it. Nothing is captured until [`Self::arm_snapshots`].
    snapshot: Mutex<Option<BodySnapshot>>,
    snapshot_armed: std::sync::atomic::AtomicBool,
    /// The entry range snapshots are taken in, when a host narrowed them.
    ///
    /// A snapshot copies the address space, so arming it for a whole run is a copy per body.
    /// A host that knows which body it wants narrows it here and pays for the entries in that
    /// range only.
    snapshot_range: Mutex<Option<(u64, u64)>>,
    /// How many snapshots were taken, so a narrowed range can say whether it matched anything.
    snapshots_taken: std::sync::atomic::AtomicUsize,
    /// Every body entry's state, newest last, when a host asked for them.
    ///
    /// The cheap half of [`BodySnapshot`]: the same entry state without the memory clone, so
    /// a run can keep one per entry rather than one in total. Nothing is recorded until
    /// [`Self::arm_entry_states`].
    entry_states: Mutex<Option<std::collections::VecDeque<EntryState>>>,
}

/// One guest store that landed in a watched address range.
#[derive(Clone, Copy, Debug)]
pub struct StoreHit {
    /// Where the store wrote.
    pub address: u64,
    /// How many bytes it wrote.
    pub width: u64,
    /// The value it wrote, in the low bytes.
    pub value: u64,
    /// The guest `X0..=X30` at the store.
    pub registers: [u64; 31],
    /// The guest stack pointer at the store.
    pub sp: u64,
    /// The guest `pc` the block was entered at.
    pub pc: u64,
    /// The guest address of the instruction that made the store, which the translator
    /// writes into `fault_pc` before every memory helper call.
    pub instruction: u64,
}

struct StoreWatch {
    start: u64,
    end: u64,
    capacity: usize,
    hits: std::collections::VecDeque<StoreHit>,
    total: u64,
}

static STORE_WATCH_ARMED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static STORE_WATCH: std::sync::Mutex<Option<StoreWatch>> = std::sync::Mutex::new(None);

/// Record every store that lands in `start..end`, with the register file at the store.
///
/// This is the instrument for a call the dispatcher never sees: the formatter that builds a
/// line inside one translated block has no entry state of its own, but the stores that fill
/// its output buffer are made by the block, and the argument is still in a register there.
pub fn arm_store_watch(start: u64, end: u64, capacity: usize) {
    let mut watch = STORE_WATCH.lock().expect("store watch lock");
    *watch = Some(StoreWatch {
        start,
        end,
        capacity,
        hits: std::collections::VecDeque::with_capacity(capacity.min(1 << 16)),
        total: 0,
    });
    STORE_WATCH_ARMED.store(true, std::sync::atomic::Ordering::SeqCst);
}

/// The stores recorded since [`arm_store_watch`], oldest first, and how many were made in all.
///
/// A bounded deque keeps the newest; `total` counts every store in the range, so a caller can
/// tell "nothing was recorded" from "the range was entered and the oldest records fell out".
pub fn store_watch_records() -> (Vec<StoreHit>, u64) {
    let watch = STORE_WATCH.lock().expect("store watch lock");
    match watch.as_ref() {
        Some(watch) => (watch.hits.iter().copied().collect(), watch.total),
        None => (Vec::new(), 0),
    }
}

/// Record one store if a watch is armed. Called from the translated store helpers.
pub(crate) fn record_store_watch(
    address: u64,
    width: u64,
    value: u64,
    registers: [u64; 31],
    sp: u64,
    pc: u64,
    instruction: u64,
) {
    if !STORE_WATCH_ARMED.load(std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    let mut watch = STORE_WATCH.lock().expect("store watch lock");
    let Some(watch) = watch.as_mut() else { return };
    if address < watch.start || address >= watch.end {
        return;
    }
    watch.total += 1;
    if watch.hits.len() == watch.capacity {
        watch.hits.pop_front();
    }
    watch.hits.push_back(StoreHit {
        address,
        width,
        value,
        registers,
        sp,
        pc,
        instruction,
    });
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
            trace: Mutex::new(None),
            snapshot: Mutex::new(None),
            snapshot_armed: std::sync::atomic::AtomicBool::new(false),
            snapshot_range: Mutex::new(None),
            snapshots_taken: std::sync::atomic::AtomicUsize::new(0),
            entry_states: Mutex::new(None),
        }
    }

    /// Replay one entry's body against the live memory, stopping at the first store.
    ///
    /// The same comparison as [`Self::first_divergence_against`] with two differences that
    /// make it affordable once per entry instead of once per run: it starts from an
    /// [`EntryState`] rather than a [`BodySnapshot`], so the caller keeps no copy of the
    /// address space, and it reads the live memory - one clone, taken here - rather than
    /// replaying against a snapshot's copy.
    ///
    /// **What it cannot see past:** the walk stops before the first instruction that writes
    /// memory, and reports that address in [`EntryReplay::store_at`]. A body that stores and
    /// then computes is compared only up to its store, because after a store the two paths
    /// may legitimately differ in memory and this replay has no second copy to give them.
    /// A caller that reports this as whole-body agreement would be claiming more than it
    /// measured.
    pub fn divergence_before_store(
        &self,
        entry: &EntryState,
        against: &[u8],
        memory: &GuestMemory,
        max_instructions: usize,
    ) -> EntryReplay {
        let mut registers = entry.registers;
        let mut sp = entry.sp;
        let mut flags_byte = entry.flags;
        let mut flags = Nzcv {
            n: entry.flags & 0x8 != 0,
            z: entry.flags & 0x4 != 0,
            c: entry.flags & 0x2 != 0,
            v: entry.flags & 0x1 != 0,
        };
        // One clone for the whole walk: nothing before the first store changes it, and the
        // store is where the walk ends.
        let mut memory = memory.clone();
        let mut pc = entry.pc;
        for index in 0..max_instructions {
            let Some(offset) = pc.checked_sub(entry.pc).map(|value| value as usize) else {
                return EntryReplay {
                    compared: index,
                    store_at: None,
                    divergence: None,
                };
            };
            let Some((body_start, body_offset)) = self.map.region_of(pc) else {
                return EntryReplay {
                    compared: index,
                    store_at: None,
                    divergence: None,
                };
            };
            let Some(body) = self.map.body_at(body_start) else {
                return EntryReplay {
                    compared: index,
                    store_at: None,
                    divergence: None,
                };
            };
            let Some(word) = body
                .get(body_offset..body_offset + 4)
                .map(|bytes| u32::from_le_bytes(bytes.try_into().expect("four bytes")))
            else {
                return EntryReplay {
                    compared: index,
                    store_at: None,
                    divergence: None,
                };
            };
            if writes_memory(word) {
                return EntryReplay {
                    compared: index,
                    store_at: Some(pc),
                    divergence: None,
                };
            }
            let interpreted_word = against
                .get(offset..offset + 4)
                .map(|bytes| u32::from_le_bytes(bytes.try_into().expect("four bytes")))
                .unwrap_or(word);

            let mut map = CodeMap::new();
            if map.insert(pc, word.to_le_bytes().to_vec()).is_err() {
                return EntryReplay {
                    compared: index,
                    store_at: None,
                    divergence: None,
                };
            }
            let step = TranslationRuntime::new(map);
            let mut context = GuestContext {
                registers,
                sp,
                flags: flags_byte,
                fault: 0,
                memory: &mut memory,
                steps: crate::MAX_EXECUTION_STEPS as u64,
                thread_pointer: 0,
                exception: 0,
                exception_pc: 0,
                fault_address: 0,
                fault_pc: 0,
                fault_address_valid: 0,
                returned: 0,
                pc,
            };
            let next = step.call(pc, &mut context);

            let Ok(interpreter) =
                ReferenceInterpreter::compile_at(&interpreted_word.to_le_bytes(), pc)
            else {
                return EntryReplay {
                    compared: index,
                    store_at: None,
                    divergence: None,
                };
            };
            let Ok(interpreted) = interpreter.execute_stepwise(
                &GuestState {
                    registers,
                    sp,
                    flags,
                },
                &mut memory,
                1,
            ) else {
                return EntryReplay {
                    compared: index,
                    store_at: None,
                    divergence: None,
                };
            };
            let interpreted = match interpreted {
                ExecutionStop::Returned(state) | ExecutionStop::BudgetExhausted(state) => state,
            };

            let translated_flags = context.flags & 0xff;
            let interpreted_flags = u64::from(interpreted.flags.n) << 3
                | u64::from(interpreted.flags.z) << 2
                | u64::from(interpreted.flags.c) << 1
                | u64::from(interpreted.flags.v);
            // X30 is not compared, and the reason is the instrument rather than the engine:
            // the translated step enters a fresh runtime, which seeds the chain root's frame
            // into X30, so X30 reads `HOST_FRAME` on the translated side and the entry's own
            // value on the interpreter's side. That difference is in how the two paths are
            // started here, not in what the instruction did. Everything else is compared.
            let registers_differ =
                (0..30).any(|index| context.registers[index] != interpreted.registers[index]);
            if registers_differ
                || context.sp != interpreted.sp
                || translated_flags != interpreted_flags
            {
                return EntryReplay {
                    compared: index,
                    store_at: None,
                    divergence: Some(Divergence {
                        instruction: index,
                        pc,
                        word,
                        translated: context.registers,
                        interpreted: interpreted.registers,
                        translated_sp: context.sp,
                        interpreted_sp: interpreted.sp,
                        translated_flags,
                        interpreted_flags: interpreted.flags,
                    }),
                };
            }
            registers = context.registers;
            sp = context.sp;
            flags_byte = context.flags;
            flags = interpreted.flags;
            let next = next.unwrap_or(0);
            pc = if next != 0 { next } else { pc + 4 };
        }
        EntryReplay {
            compared: max_instructions,
            store_at: None,
            divergence: None,
        }
    }

    /// Run one body twice, each path on its own copy of the memory, and compare everything.
    ///
    /// This is the comparison that can see past a store, which
    /// [`Self::divergence_before_store`] cannot: the memory is copied **once per body** and
    /// each path keeps its own copy for the whole walk, so a store is executed on both sides
    /// and the bytes they wrote are compared instead of ending the comparison. One pair of
    /// copies per body is what makes that affordable - the per-instruction form of
    /// [`Self::first_divergence_against`] would copy the address space twice per instruction.
    ///
    /// The report carries both sides' bytes for the first difference rather than a count: a
    /// count says there is a problem and the byte says what it is. `stopped_at` is where the
    /// walk ended without reaching the body's end, so a caller can say how much of the body
    /// was compared instead of implying all of it was.
    pub fn compare_body(
        &self,
        entry: &EntryState,
        against: &[u8],
        memory: &GuestMemory,
        max_instructions: usize,
    ) -> BodyReplay {
        let mut registers = entry.registers;
        let mut sp = entry.sp;
        let mut flags_byte = entry.flags;
        let mut flags = Nzcv {
            n: entry.flags & 0x8 != 0,
            z: entry.flags & 0x4 != 0,
            c: entry.flags & 0x2 != 0,
            v: entry.flags & 0x1 != 0,
        };
        // One copy per path, kept for the whole body.
        let mut translated_memory = memory.clone();
        let mut interpreted_memory = memory.clone();
        let mut pc = entry.pc;
        let mut compared = 0usize;
        for index in 0..max_instructions {
            let Some(offset) = pc.checked_sub(entry.pc).map(|value| value as usize) else {
                // The walk stopped before the body's end, and the bytes written up to here
                // are still part of what this body did: a store before a branch out is a
                // difference worth reporting even though the walk did not finish.
                return BodyReplay {
                    compared,
                    memory: first_differing_byte(&translated_memory, &interpreted_memory),
                    stopped_at: Some(pc),
                    ..BodyReplay::default()
                };
            };
            let Some((body_start, body_offset)) = self.map.region_of(pc) else {
                // The walk stopped before the body's end, and the bytes written up to here
                // are still part of what this body did: a store before a branch out is a
                // difference worth reporting even though the walk did not finish.
                return BodyReplay {
                    compared,
                    memory: first_differing_byte(&translated_memory, &interpreted_memory),
                    stopped_at: Some(pc),
                    ..BodyReplay::default()
                };
            };
            let Some(body) = self.map.body_at(body_start) else {
                // The walk stopped before the body's end, and the bytes written up to here
                // are still part of what this body did: a store before a branch out is a
                // difference worth reporting even though the walk did not finish.
                return BodyReplay {
                    compared,
                    memory: first_differing_byte(&translated_memory, &interpreted_memory),
                    stopped_at: Some(pc),
                    ..BodyReplay::default()
                };
            };
            let Some(word) = body
                .get(body_offset..body_offset + 4)
                .map(|bytes| u32::from_le_bytes(bytes.try_into().expect("four bytes")))
            else {
                // The walk stopped before the body's end, and the bytes written up to here
                // are still part of what this body did: a store before a branch out is a
                // difference worth reporting even though the walk did not finish.
                return BodyReplay {
                    compared,
                    memory: first_differing_byte(&translated_memory, &interpreted_memory),
                    stopped_at: Some(pc),
                    ..BodyReplay::default()
                };
            };
            let interpreted_word = against
                .get(offset..offset + 4)
                .map(|bytes| u32::from_le_bytes(bytes.try_into().expect("four bytes")))
                .unwrap_or(word);

            let mut map = CodeMap::new();
            if map.insert(pc, word.to_le_bytes().to_vec()).is_err() {
                // The walk stopped before the body's end, and the bytes written up to here
                // are still part of what this body did: a store before a branch out is a
                // difference worth reporting even though the walk did not finish.
                return BodyReplay {
                    compared,
                    memory: first_differing_byte(&translated_memory, &interpreted_memory),
                    stopped_at: Some(pc),
                    ..BodyReplay::default()
                };
            }
            let step = TranslationRuntime::new(map);
            let mut context = GuestContext {
                registers,
                sp,
                flags: flags_byte,
                fault: 0,
                memory: &mut translated_memory,
                steps: crate::MAX_EXECUTION_STEPS as u64,
                thread_pointer: 0,
                exception: 0,
                exception_pc: 0,
                fault_address: 0,
                fault_pc: 0,
                fault_address_valid: 0,
                returned: 0,
                pc,
            };
            let next = step.call(pc, &mut context);

            let Ok(interpreter) =
                ReferenceInterpreter::compile_at(&interpreted_word.to_le_bytes(), pc)
            else {
                // The walk stopped before the body's end, and the bytes written up to here
                // are still part of what this body did: a store before a branch out is a
                // difference worth reporting even though the walk did not finish.
                return BodyReplay {
                    compared,
                    memory: first_differing_byte(&translated_memory, &interpreted_memory),
                    stopped_at: Some(pc),
                    ..BodyReplay::default()
                };
            };
            let Ok(interpreted) = interpreter.execute_stepwise(
                &GuestState {
                    registers,
                    sp,
                    flags,
                },
                &mut interpreted_memory,
                1,
            ) else {
                // The walk stopped before the body's end, and the bytes written up to here
                // are still part of what this body did: a store before a branch out is a
                // difference worth reporting even though the walk did not finish.
                return BodyReplay {
                    compared,
                    memory: first_differing_byte(&translated_memory, &interpreted_memory),
                    stopped_at: Some(pc),
                    ..BodyReplay::default()
                };
            };
            let interpreted = match interpreted {
                ExecutionStop::Returned(state) | ExecutionStop::BudgetExhausted(state) => state,
            };

            let translated_flags = context.flags & 0xff;
            let interpreted_flags = u64::from(interpreted.flags.n) << 3
                | u64::from(interpreted.flags.z) << 2
                | u64::from(interpreted.flags.c) << 1
                | u64::from(interpreted.flags.v);
            // X30 is not compared, for the reason given in `divergence_before_store`: a fresh
            // runtime per instruction seeds the chain root's frame into it.
            let registers_differ =
                (0..30).any(|index| context.registers[index] != interpreted.registers[index]);
            if registers_differ
                || context.sp != interpreted.sp
                || translated_flags != interpreted_flags
            {
                return BodyReplay {
                    compared,
                    divergence: Some(Divergence {
                        instruction: index,
                        pc,
                        word,
                        translated: context.registers,
                        interpreted: interpreted.registers,
                        translated_sp: context.sp,
                        interpreted_sp: interpreted.sp,
                        translated_flags,
                        interpreted_flags: interpreted.flags,
                    }),
                    memory: first_differing_byte(&translated_memory, &interpreted_memory),
                    stopped_at: None,
                };
            }
            compared += 1;
            registers = context.registers;
            sp = context.sp;
            flags_byte = context.flags;
            flags = interpreted.flags;
            let next = next.unwrap_or(0);
            pc = if next != 0 { next } else { pc + 4 };
        }
        BodyReplay {
            compared,
            divergence: None,
            memory: first_differing_byte(&translated_memory, &interpreted_memory),
            stopped_at: None,
        }
    }

    /// Replay a body through the reference interpreter and report where the two
    /// paths first disagree.
    ///
    /// One instruction at a time on both sides: the translated step runs a map
    /// holding exactly the word being executed, the interpreter is compiled from
    /// the same word and asked for one step. `against` is the code the
    /// interpreter reads - the map's own body in the ordinary case, and a
    /// deliberately different body in the test that proves this reports
    /// something rather than nothing.
    pub fn first_divergence_against(
        &self,
        snapshot: &BodySnapshot,
        against: &[u8],
        max_instructions: usize,
    ) -> Option<Divergence> {
        let mut registers = snapshot.registers;
        let mut sp = snapshot.sp;
        let mut flags_byte = snapshot.flags;
        let mut flags = Nzcv {
            n: snapshot.flags & 0x8 != 0,
            z: snapshot.flags & 0x4 != 0,
            c: snapshot.flags & 0x2 != 0,
            v: snapshot.flags & 0x1 != 0,
        };
        let mut memory = snapshot.memory.clone();
        let mut pc = snapshot.pc;
        for index in 0..max_instructions {
            // A branch may leave the body backwards, and then there is no
            // instruction in `against` to compare against.
            let offset = pc.checked_sub(snapshot.pc).map(|value| value as usize)?;
            // The word the guest executes comes from the map; the interpreter
            // reads `against` at the same offset.
            let (body_start, body_offset) = self.map.region_of(pc)?;
            let body = self.map.body_at(body_start)?;
            let word = body
                .get(body_offset..body_offset + 4)
                .map(|bytes| u32::from_le_bytes(bytes.try_into().expect("four bytes")))?;
            let interpreted_word = against
                .get(offset..offset + 4)
                .map(|bytes| u32::from_le_bytes(bytes.try_into().expect("four bytes")))
                .unwrap_or(word);

            let mut map = CodeMap::new();
            map.insert(pc, word.to_le_bytes().to_vec()).ok()?;
            let step = TranslationRuntime::new(map);
            let mut translated_memory = memory.clone();
            let mut context = GuestContext {
                registers,
                sp,
                flags: flags_byte,
                fault: 0,
                memory: &mut translated_memory,
                steps: crate::MAX_EXECUTION_STEPS as u64,
                thread_pointer: 0,
                exception: 0,
                exception_pc: 0,
                fault_address: 0,
                fault_pc: 0,
                fault_address_valid: 0,
                returned: 0,
                pc,
            };
            let next = step.call(pc, &mut context);

            let interpreter =
                ReferenceInterpreter::compile_at(&interpreted_word.to_le_bytes(), pc).ok()?;
            let mut interpreted_memory = memory.clone();
            let interpreted = interpreter
                .execute_stepwise(
                    &GuestState {
                        registers,
                        sp,
                        flags,
                    },
                    &mut interpreted_memory,
                    1,
                )
                .ok()?;
            let interpreted = match interpreted {
                ExecutionStop::Returned(state) | ExecutionStop::BudgetExhausted(state) => state,
            };

            let translated_flags = context.flags & 0xff;
            let interpreted_flags = u64::from(interpreted.flags.n) << 3
                | u64::from(interpreted.flags.z) << 2
                | u64::from(interpreted.flags.c) << 1
                | u64::from(interpreted.flags.v);
            // X30 is not compared, for the same reason `divergence_before_store` and
            // `compare_body` exclude it: the translated step enters a fresh runtime, which
            // seeds the chain root's frame into X30, so X30 reads `HOST_FRAME` on that side
            // and the entry's own value on the interpreter's. Comparing it reported a
            // divergence in the exit path of every busybox run - the last body entered, at
            // instruction 0 - which is the artefact and not a defect in the applet.
            let registers_differ =
                (0..30).any(|index| context.registers[index] != interpreted.registers[index]);
            if registers_differ
                || context.sp != interpreted.sp
                || translated_flags != interpreted_flags
            {
                return Some(Divergence {
                    instruction: index,
                    pc,
                    word,
                    translated: context.registers,
                    interpreted: interpreted.registers,
                    translated_sp: context.sp,
                    interpreted_sp: interpreted.sp,
                    translated_flags,
                    interpreted_flags: interpreted.flags,
                });
            }
            registers = context.registers;
            sp = context.sp;
            flags_byte = context.flags;
            flags = interpreted.flags;
            memory = translated_memory;
            // A step that faults names no next address, which is the same zero
            // the value channel used to produce; the comparison below is what
            // reports the difference, so the walk continues either way.
            let next = next.unwrap_or(0);
            pc = if next != 0 { next } else { pc + 4 };
        }
        None
    }

    /// The same comparison against the map's own body at the snapshot's entry.
    pub fn first_divergence(
        &self,
        snapshot: &BodySnapshot,
        max_instructions: usize,
    ) -> Option<Divergence> {
        let code = self.map.body_at(snapshot.pc)?.to_vec();
        self.first_divergence_against(snapshot, &code, max_instructions)
    }

    /// Watch one guest register.
    ///
    /// With a register set, every instruction that writes it ends with a call
    /// that records the instruction's guest address and the value it left in
    /// the register, and [`GuestMemory::register_history`] answers with those
    /// in order. Which register is watched is a choice made while blocks are
    /// translated, so setting it clears the block cache: blocks translated
    /// before the watch was set carry no record. `31` watches the stack
    /// pointer, which the stack-pointer ring records as well.
    pub fn watch_register(&mut self, register: Option<u8>) {
        if let Some(index) = register {
            assert!(
                index < 32,
                "a watch names one of the thirty-one guest registers, or 31 for the stack pointer"
            );
        }
        if self.options.watched_register == register {
            return;
        }
        self.options.watched_register = register;
        self.cache.lock().expect("cache").clear();
    }

    /// The register this runtime is watching, if any.
    pub fn watched_register(&self) -> Option<u8> {
        self.options.watched_register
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

    /// The resolved entry for `target`, translating it on first use.
    ///
    /// The dispatcher's own question, without the loop: a benchmark calls this
    /// once outside its measurement so it can time the block alone, and the
    /// difference between that number and `call`'s is the boundary, the lock, the
    /// lookup and the outcome handling. Test support; nothing in the engine calls
    /// it.
    #[doc(hidden)]
    pub fn entry(&self, target: u64) -> Result<BlockEntry, TranslationError> {
        self.block_for(target)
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
        let (bytes, covered) = translate_from_map_on_demand(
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
        self.cache.lock().expect("cache lock").insert(
            target,
            CachedBlock {
                _code: code,
                entry,
                covered,
            },
        );
        Ok(entry)
    }

    /// The bytes this runtime translated for `entry`, when it holds them.
    ///
    /// The copy is read back out of the sealed executable mapping rather than
    /// from a side buffer, which is fine here and not everywhere: a platform
    /// that refuses to read pages mapped execute-only will need the runtime to
    /// keep the bytes it emitted. That is a change to the translation path, not
    /// to the cache, so it is not made here.
    ///
    /// A host that keeps a disk cache writes these out and, in the next process,
    /// hands them back with [`seed`](Self::seed). They are the unit's bytes, and
    /// a unit is built from the entry it was entered at - so the entry is part of
    /// what determines them, not a label on them.
    pub fn translated_bytes(&self, entry: u64) -> Option<Vec<u8>> {
        let cache = self.cache.lock().expect("cache lock");
        let block = cache.get(&entry)?;
        let bytes = unsafe {
            // SAFETY: the mapping is owned by the cached block, is at least
            // `len` bytes long, and stays mapped while the block is reachable
            // through the guard we hold.
            std::slice::from_raw_parts(block._code.as_ptr(), block._code.len())
        };
        Some(bytes.to_vec())
    }

    /// Put a unit this runtime did not translate into its cache.
    ///
    /// This is the other half of a disk cache: the bytes come from a previous
    /// process, so nothing is translated here and
    /// [`translations`](Self::translations) does not move. `entry` must be the
    /// address the bytes were translated for: the code reads its own address at
    /// run time, but the deltas inside it were measured from that entry, so
    /// seeding the right bytes at the wrong entry runs a plausible wrong program.
    /// Insert a body the map did not have when this runtime was built.
    ///
    /// A discovery path finds bodies the loader's map did not name, and rebuilding
    /// the whole map for each one costs a full translation pass: about 330 ms at
    /// forty thousand bodies, which is a guest that looks hung.
    ///
    /// What the map holds at an address, for a diagnostic rather than a decision.
    ///
    /// A walk that discovers a body and is refused has three possible situations and
    /// they need opposite handling: the address is inside a body the map already
    /// holds (the walk is chasing something it has), a region starts just after it
    /// (the body it found is real and the trim destroyed it), or nothing is near it
    /// (the discovery is looking at an address the map knows nothing about). The
    /// refusal alone cannot tell them apart, so the walk asks.
    pub fn describe_address(&self, address: u64) -> String {
        if let Some((start, offset)) = self.map.region_of(address) {
            let length = self.map.body_at(start).map(<[u8]>::len).unwrap_or(0);
            return format!("inside a body at {start:#x} of {length} bytes, {offset} bytes in");
        }
        match self.map.next_start_after(address) {
            Some(next) => format!(
                "no body covers it; the next region starts {:#x} bytes on, at {next:#x}",
                next.saturating_sub(address)
            ),
            None => "no body covers it and no region starts after it".to_owned(),
        }
    }

    /// Two things make this more than an insert. The body may land inside a region
    /// the map already holds, so that region is split at the address and the part
    /// after the new body is kept. And every cached translation whose range the
    /// insertion touches is dropped: a block translated over the old bytes would
    /// keep running them, which trades a slow run for a wrong one. The rule is
    /// overlap, not equality - a cached block can begin before the new body and
    /// end after it, and that is the common case where two objects' bodies meet.
    pub fn insert_body(&mut self, address: u64, bytes: Vec<u8>) -> Result<(), CodeMapError> {
        let mut bytes = bytes;
        // A caller walking a region does not know where the next body starts, and
        // a body that runs into it is refused as an overlap. Trim to the next
        // start the map already holds: the translator stops at a terminator, so
        // the trim bounds the work rather than the body.
        if let Some(next) = self.map.next_start_after(address) {
            let limit = (next - address) as usize;
            if bytes.len() > limit {
                bytes.truncate(limit);
            }
        }
        if bytes.is_empty() {
            return Err(CodeMapError::EmptyRegion { address });
        }
        let end = address.saturating_add(bytes.len() as u64);
        if let Some((start, offset)) = self.map.region_of(address)
            && offset != 0
        {
            let code = self
                .map
                .body_at(start)
                .expect("a region the lookup found")
                .to_vec();
            let head = code[..offset].to_vec();
            let tail_start = end;
            let tail = if tail_start < start + code.len() as u64 {
                code[(tail_start - start) as usize..].to_vec()
            } else {
                Vec::new()
            };
            self.map.remove_region(start);
            self.map.insert(start, head)?;
            self.map.insert(address, bytes)?;
            if !tail.is_empty() {
                self.map.insert(tail_start, tail)?;
            }
        } else {
            self.map.insert(address, bytes)?;
        }
        let mut cache = self.cache.lock().expect("cache lock");
        cache.retain(|_, block| {
            !block
                .covered
                .iter()
                .any(|(start, covered_end)| *start < end && address < *covered_end)
        });
        Ok(())
    }

    /// Put a unit this runtime did not translate into its cache.
    ///
    /// This is the other half of a disk cache: the bytes come from a previous
    /// process, so nothing is translated here and
    /// [`translations`](Self::translations) does not move. `entry` must be the
    /// address the bytes were translated for: the code reads its own address at
    /// run time, but the deltas inside it were measured from that entry, so
    /// seeding the right bytes at the wrong entry runs a plausible wrong program.
    pub fn seed(&self, entry: u64, bytes: &[u8]) -> Result<(), TranslationError> {
        let code = ExecutableCode::from_code(bytes).map_err(|error| {
            TranslationError::BackendUnavailable {
                reason: error.to_string(),
            }
        })?;
        let block_entry: BlockEntry = unsafe {
            // SAFETY: the bytes come from this crate's translator (or from a
            // cache of its output), which emits the block ABI documented on
            // `translate`.
            std::mem::transmute(code.as_ptr())
        };
        self.cache.lock().expect("cache lock").insert(
            entry,
            CachedBlock {
                _code: code,
                entry: block_entry,
                // A seeded block arrives as translated bytes, and bytes do not
                // say where the translation ends. It therefore carries no range
                // and `insert_body` cannot evict it; a disk cache that wants
                // that has to store the range beside the bytes.
                covered: Vec::new(),
            },
        );
        Ok(())
    }

    /// Whether `target` lowers, translating it on demand.
    ///
    /// This is the on-demand question a caller asks about its callee: the
    /// answer is cached by address, so a second ask costs a lookup, and the
    /// error is the callee's own refusal rather than the caller's.
    pub fn translates(&self, target: u64) -> Result<(), TranslationError> {
        self.block_for(target).map(|_| ())
    }

    /// Run the chain entered at `target` against `context` and return the guest
    /// `X0`.
    ///
    /// This is the host boundary, so it is where the chain's allowance is set
    /// and where `X30` is cleared: the outermost `ret` then names zero, which is
    /// the one address a chain cannot continue at, so the chain ends instead of
    /// returning into a host frame that is not there. A chain that returned
    /// through the root puts the host's `X30` back; one that stopped on a fault
    /// keeps the guest's, which the resume will need.
    ///
    /// That asymmetry is deliberate, and it is the contract a host is held to:
    /// a context a faulting `call` returned is a live guest, not a finished one,
    /// so a host that faults and then reuses it must continue through
    /// [`resume`](Self::resume) rather than treating the context as spent.
    ///
    /// Enter a block as a continuation of a chain that is already running.
    ///
    /// The difference from [`call`](Self::call) is the guest's `X30`. A chain
    /// root clears it, so the outermost `ret` names zero and the chain ends. A
    /// host that answered a supervisor call and is continuing the same guest
    /// must not clear it: the guest's return address is live, and clearing it
    /// makes the wrapper's own `ret` look like the root returning, which ends
    /// the run as if the process had finished - silently, with no fault.
    pub fn resume(&self, target: u64, context: &mut GuestContext) -> Result<u64, EngineError> {
        context.steps = crate::MAX_EXECUTION_STEPS as u64;
        context.fault = 0;
        context.exception = 0;
        context.exception_pc = 0;
        context.fault_address = 0;
        context.fault_address_valid = 0;
        self.run_chain(target, context)
    }

    /// Run the chain entered at `target` as a new root.
    pub fn call(&self, target: u64, context: &mut GuestContext) -> Result<u64, EngineError> {
        context.steps = crate::MAX_EXECUTION_STEPS as u64;
        // A call is a fresh run, so the fault outputs belong to it and not to the
        // run before. Without this a host that resumes with the context it was
        // handed - which is what answering a supervisor call and continuing
        // looks like - enters a block whose memory helpers see the old fault and
        // leave at the first access, silently dropping the rest of the body.
        context.fault = 0;
        context.exception = 0;
        context.exception_pc = 0;
        context.fault_address = 0;
        context.fault_address_valid = 0;
        let saved_return = context.registers[30];
        context.registers[30] = HOST_FRAME;
        let result = self.run_chain(target, context);
        if context.fault == 0 {
            // The chain returned through the root, so the guest is finished with
            // this entry and the host's own X30 goes back. A chain that stopped
            // on a fault has not finished: its X30 is the return address the
            // guest will need when the host resumes it, and putting the host's
            // value back here is what lost it.
            context.registers[30] = saved_return;
        }
        result
    }

    /// The error a finished run recorded, or `None` when it returned a result.
    ///
    /// One place turns the context's fault record into the engine's error. The
    /// fault codes stay on the context because they are the block ABI; this is
    /// the only reader that decides what each one means to a caller.
    fn outcome(&self, context: &GuestContext) -> Option<EngineError> {
        match context.fault {
            0 => None,
            crate::GUEST_MEMORY_FAULT => Some(EngineError::GuestMemory {
                address: (context.fault_address_valid != 0).then_some(context.fault_address),
                pc: (context.fault_address_valid != 0).then_some(context.fault_pc),
            }),
            crate::STEP_BUDGET_FAULT => Some(EngineError::StepBudget {
                max_steps: crate::MAX_EXECUTION_STEPS as u64,
            }),
            CALL_TARGET_FAULT => Some(EngineError::CallTarget {
                target: context.fault_address,
                refusal: self.refusal(),
            }),
            crate::translator::EXCEPTION_FAULT
            | crate::translator::BREAKPOINT_FAULT
            | crate::translator::HALT_FAULT
            | crate::translator::UNDEFINED_FAULT => Some(EngineError::Exception {
                code: context.fault,
                immediate: context.exception,
                pc: context.exception_pc,
            }),
            other => Some(EngineError::Internal {
                what: format!(
                    "a run ended with fault code {other}, which no part of the engine sets"
                ),
            }),
        }
    }

    /// [`call`](Self::call), with the failure in the return value.
    ///
    /// The run either returns the guest's `X0` or an [`EngineError`]. Nothing
    /// about the run changes: this reads the record the same `call` leaves on the
    /// context, and the context still carries it for a host that resumes.
    pub fn call_checked(
        &self,
        target: u64,
        context: &mut GuestContext,
    ) -> Result<u64, EngineError> {
        self.call(target, context)
    }

    /// [`resume`](Self::resume), with the failure in the return value.
    pub fn resume_checked(
        &self,
        target: u64,
        context: &mut GuestContext,
    ) -> Result<u64, EngineError> {
        self.resume(target, context)
    }

    /// Start keeping the guest state at each body entry, so a fault can be
    /// replayed from the body that produced it.
    pub fn arm_snapshots(&self) {
        // Arming a capture clears what the last one kept: a caller that arms, runs and reads
        // must get this run's entry, not the previous run's.
        *self.snapshot.lock().expect("snapshot lock") = None;
        self.snapshot_armed
            .store(true, std::sync::atomic::Ordering::Relaxed);
    }

    /// Arm snapshots for entries in `start..end` only.
    ///
    /// A snapshot copies the address space, so arming it for a whole run is one copy per
    /// body. A host that wants one body - a routine it suspects, a formatting loop it has
    /// located by step count - narrows the range and pays for the entries in it alone.
    ///
    /// [`Self::snapshots_taken`] is how a caller tells a range that matched nothing from a
    /// range whose body simply agreed: both are silent otherwise, and that silence is the
    /// shape of a check that proves nothing.
    pub fn arm_snapshots_in(&self, start: u64, end: u64) {
        *self.snapshot_range.lock().expect("snapshot range lock") = Some((start, end));
        self.snapshots_taken
            .store(0, std::sync::atomic::Ordering::Relaxed);
        self.arm_snapshots();
        debug_assert!(self.snapshot().is_none(), "arming starts from nothing");
    }

    /// How many entry snapshots have been taken since arming.
    pub fn snapshots_taken(&self) -> usize {
        self.snapshots_taken
            .load(std::sync::atomic::Ordering::Relaxed)
    }

    /// The most recent body entry's state, if snapshots are armed.
    pub fn snapshot(&self) -> Option<BodySnapshot> {
        self.snapshot.lock().expect("snapshot lock").clone()
    }

    /// Record every body entry's state, keeping the last `capacity`.
    ///
    /// The memory is not copied, so this is affordable per entry where [`Self::arm_snapshots`]
    /// is not. Calling it again replaces what was recorded.
    pub fn arm_entry_states(&self, capacity: usize) {
        let mut states = self.entry_states.lock().expect("entry states lock");
        *states = Some(std::collections::VecDeque::with_capacity(capacity));
        if let Some(states) = states.as_mut() {
            states.reserve(capacity);
        }
    }

    /// The body entries recorded since [`Self::arm_entry_states`], oldest first.
    pub fn entry_states(&self) -> Vec<EntryState> {
        self.entry_states
            .lock()
            .expect("entry states lock")
            .as_ref()
            .map(|states| states.iter().copied().collect())
            .unwrap_or_default()
    }

    fn record_snapshot(&self, target: u64, context: &GuestContext) {
        {
            let mut states = self.entry_states.lock().expect("entry states lock");
            if let Some(states) = states.as_mut() {
                if states.len() == states.capacity() {
                    states.pop_front();
                }
                states.push_back(EntryState {
                    pc: target,
                    registers: context.registers,
                    sp: context.sp,
                    flags: context.flags,
                });
            }
        }
        if !self
            .snapshot_armed
            .load(std::sync::atomic::Ordering::Relaxed)
        {
            return;
        }
        if let Some((start, end)) = *self.snapshot_range.lock().expect("snapshot range lock")
            && !(start..end).contains(&target)
        {
            return;
        }
        self.snapshots_taken
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        // SAFETY: the context owns the memory pointer for the whole call, and
        // the snapshot is taken while no block is running.
        let memory = unsafe { &*context.memory }.clone();
        *self.snapshot.lock().expect("snapshot lock") = Some(BodySnapshot {
            pc: target,
            registers: context.registers,
            sp: context.sp,
            flags: context.flags,
            memory,
        });
    }

    fn record_entry(&self, target: u64, sp: u64) {
        let mut trace = self.trace.lock().expect("trace lock");
        if let Some(trace) = trace.as_mut() {
            if trace.len() == trace.capacity() {
                trace.pop_front();
            }
            trace.push_back(TraceEntry { body: target, sp });
        }
    }

    /// Record the bodies this runtime enters, keeping the last `capacity`.
    ///
    /// A host that has a fault with no address can dump the trace and see the
    /// path the guest took to get there. Nothing is recorded until this is
    /// called, and calling it again replaces the trace.
    pub fn enable_trace(&self, capacity: usize) {
        let mut trace = self.trace.lock().expect("trace lock");
        *trace = Some(std::collections::VecDeque::with_capacity(capacity));
        if let Some(trace) = trace.as_mut() {
            trace.reserve(capacity);
        }
    }

    /// The bodies entered since [`Self::enable_trace`], oldest first.
    pub fn trace(&self) -> Vec<u64> {
        self.trace_entries()
            .into_iter()
            .map(|entry| entry.body)
            .collect()
    }

    /// The bodies entered since [`Self::enable_trace`] with their stack
    /// pointers, oldest first.
    ///
    /// Same entries [`Self::trace`] returns, each carrying the guest SP the body
    /// was entered at. Printing the entries prints both, so a dump of a chain
    /// shows the frame the guest was standing on at every step.
    pub fn trace_entries(&self) -> Vec<TraceEntry> {
        self.trace
            .lock()
            .expect("trace lock")
            .as_ref()
            .map(|trace| trace.iter().copied().collect())
            .unwrap_or_default()
    }

    /// The dispatcher: one host frame for the whole chain.
    ///
    /// Each iteration enters one block and reads the address it handed back. A
    /// block returns to this loop rather than calling the next block, so a chain
    /// of any depth runs inside the frame this loop already occupies, and what
    /// bounds it is the guest's own budget and stack rather than the host's.
    ///
    /// An address is entered only when the map holds a *body* there. A return
    /// address the guest computed itself can be anything, and translating from a
    /// mid-body address would run a plausible wrong program instead of reporting
    /// the fault the same return reports today.
    fn run_chain(&self, mut target: u64, context: &mut GuestContext) -> Result<u64, EngineError> {
        loop {
            self.record_entry(target, context.sp);
            self.record_snapshot(target, context);
            // The block computes every address it emits from the address it was
            // entered at. This is that address: a block the persistent cache
            // serves to a second load, at a base other than the one it was
            // compiled for, reads it here and names the right addresses.
            context.pc = target;
            let entry = match self.block_for(target) {
                Ok(entry) => entry,
                Err(error) => {
                    *self.refusal.lock().expect("refusal lock") = Some(error.clone());
                    context.fault = CALL_TARGET_FAULT;
                    return Err(EngineError::CallTarget {
                        target,
                        refusal: Some(error),
                    });
                }
            };
            let [x0, x1, x2, x3, x4, x5] = [
                context.registers[0],
                context.registers[1],
                context.registers[2],
                context.registers[3],
                context.registers[4],
                context.registers[5],
            ];
            let outcome = entry(x0, x1, x2, x3, x4, x5, context);
            if context.fault != 0 {
                // The block recorded what went wrong and committed the state it
                // faulted in; a fault ends the chain.
                return Err(self.outcome(context).expect("the block set a fault code"));
            }
            if outcome.next == HOST_FRAME && context.returned != 0 {
                // The chain ended: the block returned through the root, and it
                // said so. A zero alone is not enough, because zero is also an
                // address a branch or a call can name, and a call through a
                // null function pointer used to end the chain here and hand
                // back the caller's `X0` as if the program had finished.
                context.registers[0] = outcome.result;
                return Ok(outcome.result);
            }
            if self.map.body_at(outcome.next).is_none() {
                // The chain may enter only an address the map names as a body.
                // Two different cases arrive here, and they are two different
                // facts about the address rather than two ways of saying it
                // failed:
                //
                // - an address outside every mapped region, which is what a call
                //   to an address the image does not hold has always been: the
                //   refusal names it and says it is outside the image;
                // - an address inside a region that no body starts at, which a
                //   computed branch can land on: the refusal names it and says
                //   it is inside the image but not where a body starts.
                //
                // Neither is a memory fault. Nothing read either address, and a
                // run that reports one is a wrong answer about what went wrong.
                // Translating from the middle of a region would be worse: it
                // would run a plausible wrong program.
                let error = if self.map.region_of(outcome.next).is_none() {
                    self.block_for(outcome.next).err().unwrap_or(
                        TranslationError::CallTargetOutsideImage {
                            target: outcome.next,
                        },
                    )
                } else {
                    TranslationError::NoBodyAtAddress {
                        target: outcome.next,
                    }
                };
                *self.refusal.lock().expect("refusal lock") = Some(error);
                context.fault = CALL_TARGET_FAULT;
                context.fault_address = outcome.next;
                context.fault_address_valid = 1;
                return Err(EngineError::CallTarget {
                    target: outcome.next,
                    refusal: self.refusal(),
                });
            }
            target = outcome.next;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::memory::GuestMemory;
    use crate::translator::{BREAKPOINT_FAULT, EXCEPTION_FAULT, HALT_FAULT, UNDEFINED_FAULT};

    const CALLEE: [u32; 2] = [0xd280_0f60, 0xd65f_03c0]; // movz x0, #123; ret

    fn map_of(address: u64, words: &[u32]) -> CodeMap {
        let bytes: Vec<u8> = words.iter().flat_map(|word| word.to_le_bytes()).collect();
        let mut map = CodeMap::new();
        map.insert(address, bytes).expect("one region");
        map
    }

    fn context(memory: &mut GuestMemory) -> GuestContext {
        let mut context = GuestContext::dispatched();
        context.registers = [0; 31];
        context.sp = memory.stack_pointer();
        context.memory = memory;
        context.steps = crate::MAX_EXECUTION_STEPS as u64;
        context
    }

    /// `svc #0; ret`.
    const SUPERVISOR_CALL: [u32; 2] = [0xd400_0001, 0xd65f_03c0];

    /// Three moves and a return: sixteen bytes, and a block that covers all of
    /// them because the return is the terminator.
    const SPANNING: [u32; 4] = [0xd280_0020, 0xd280_0040, 0xd280_0060, 0xd65f_03c0];

    #[test]
    fn a_body_inserted_inside_a_cached_block_evicts_it() {
        // The block begins before the new body and ends after it, which is the
        // case an equality-keyed removal would pass and the real one fails: the
        // cache is keyed by the address the block starts at, and the new body
        // starts in the middle.
        let mut runtime = TranslationRuntime::new(map_of(0x1000, &SPANNING));
        runtime.entry(0x1000).expect("the body lowers");
        assert_eq!(runtime.translations(), 1, "one block, translated once");

        runtime
            .insert_body(0x1008, 0xd65f_03c0u32.to_le_bytes().to_vec())
            .expect("the body lands inside the region");

        // Both pieces are bodies now, and the block that covered the old bytes is
        // gone: translating the start again is a second translation, not a hit.
        runtime.entry(0x1008).expect("the inserted body lowers");
        assert_eq!(runtime.translations(), 2, "the inserted body translates");
        runtime.entry(0x1000).expect("the split head still lowers");
        assert_eq!(
            runtime.translations(),
            3,
            "the stale block was evicted rather than reused"
        );
    }

    #[test]
    fn every_entry_state_is_recorded_without_its_memory() {
        // A body that branches into another through a register, which is the case the dispatcher
        // has to enter separately: two entries, and the second one's state is what a replay from
        // it needs to start - registers, sp and flags. The type carries no memory, which
        // is the whole point: an entry state per body has to be cheap enough to keep for every
        // entry, where `BodySnapshot` copies the address space and is kept one at a time.
        let mut map = CodeMap::new();
        map.insert(
            0x1000,
            [0xd61f_0020u32]
                .iter()
                .flat_map(|word| word.to_le_bytes())
                .collect(),
        )
        .expect("the caller");
        map.insert(
            0x1008,
            [0xd280_00e0u32, 0xd65f_03c0]
                .iter()
                .flat_map(|word| word.to_le_bytes())
                .collect(),
        )
        .expect("the callee");
        let runtime = TranslationRuntime::new(map);
        let mut memory = GuestMemory::new().expect("memory");
        let mut guest = context(&mut memory);
        guest.registers[1] = 0x1008;
        guest.registers[30] = crate::HOST_FRAME;

        runtime.arm_entry_states(4);
        runtime.call(0x1000, &mut guest).expect("the chain runs");
        let states = runtime.entry_states();
        assert_eq!(states.len(), 2, "both entries are recorded");
        assert_eq!(states[0].pc, 0x1000, "oldest first");
        assert_eq!(
            states[1].pc, 0x1008,
            "the branch target is the second entry"
        );
        assert_eq!(
            states[0].sp, states[1].sp,
            "a branch does not move the stack pointer"
        );
        assert_eq!(
            states[0].registers[1], 0x1008,
            "the caller was entered with the target it branched through"
        );
        assert_eq!(
            states[1].registers[1], 0x1008,
            "and the callee inherited the register the branch left it"
        );

        // The capacity bounds what is kept, and it keeps the newest: a host that asks for one
        // entry is asking about the body the run stopped in, not the one it started at.
        runtime.arm_entry_states(1);
        runtime
            .call(0x1000, &mut guest)
            .expect("the chain runs again");
        let last = runtime.entry_states();
        assert_eq!(last.len(), 1, "one is the capacity");
        assert_eq!(last[0].pc, 0x1008, "and it is the newest");

        // Nothing is recorded until a host asks: an entry state per body is only free because
        // it is off by default.
        let quiet = TranslationRuntime::new(CodeMap::new());
        assert!(quiet.entry_states().is_empty(), "nothing was armed");
    }

    #[test]
    fn two_bodies_that_touch_end_to_start_are_both_kept() {
        // Two objects' bodies meet at a boundary: the second starts exactly where
        // the first ends. That is not an overlap, and a refusal here would make
        // the multi-object map impossible to build.
        let mut runtime = TranslationRuntime::new(map_of(0x1000, &CALLEE));
        runtime.entry(0x1000).expect("the first body lowers");
        runtime
            .insert_body(
                0x1008,
                CALLEE.iter().flat_map(|w| w.to_le_bytes()).collect(),
            )
            .expect("a body that starts where the last one ends is not an overlap");
        runtime.entry(0x1008).expect("the second body lowers");
        assert_eq!(runtime.translations(), 2);
    }

    #[test]
    fn a_branch_out_of_every_carried_body_is_the_dispatchers_question() {
        // `b 0x9000`, an address the map does not hold at all. The refusal has to
        // name 0x9000 and come from the dispatcher, with the state the guest had
        // when it branched. Refusing at translation time instead blames the unit
        // that contained the branch, and it makes a function untranslatable
        // because of where one of its tail branches happens to point - which is
        // how busybox's exit epilogue became unreachable.
        let runtime = TranslationRuntime::new(map_of(0x1000, &[0x1400_2000, 0xd65f_03c0]));
        let mut memory = GuestMemory::new().expect("guest memory");
        let mut context = context(&mut memory);

        let error = runtime
            .call(0x1000, &mut context)
            .expect_err("nowhere to go");
        match error {
            EngineError::CallTarget { target, refusal } => {
                assert_eq!(
                    target, 0x9000,
                    "the dispatcher names the address the guest branched to"
                );
                assert!(
                    matches!(
                        refusal,
                        Some(TranslationError::CallTargetOutsideImage { .. })
                    ),
                    "and says the address is outside the image: {refusal:?}"
                );
            }
            other => panic!("expected a call-target refusal, got {other:?}"),
        }
    }

    #[test]
    fn fcmp_sets_the_guest_flags_from_a_double_comparison() {
        // `fcmp d0, d1; movz x0, #0; ret`, for the three cases that separate the
        // flags: less than, equal, and unordered. The host's `ucomisd` sets ZF,
        // PF and CF with different meanings, so this is where a translation that
        // passed the host flags through would be visibly wrong.
        for (left, right, expected, why) in [
            (1.0f64, 2.0f64, 0u64, "less than: no Z, no C, no V"),
            (
                2.0f64,
                2.0f64,
                6,
                "equal: Z and C, because C is greater-than-or-equal",
            ),
            (f64::NAN, 1.0f64, 3, "unordered: C and V, no Z"),
        ] {
            let runtime =
                TranslationRuntime::new(map_of(0x1000, &[0x1e61_2000, 0xd280_0000, 0xd65f_03c0]));
            let mut memory = GuestMemory::new().expect("guest memory");
            let mut context = context(&mut memory);
            let mut a = [0u8; 16];
            a[..8].copy_from_slice(&left.to_le_bytes());
            let mut b = [0u8; 16];
            b[..8].copy_from_slice(&right.to_le_bytes());
            memory.set_vector_register(0, a);
            memory.set_vector_register(1, b);

            runtime.call(0x1000, &mut context).expect("the chain runs");
            assert_eq!(context.flags & 0xf, expected, "{why}");
        }
    }

    #[test]
    fn fadd_adds_two_doubles_and_zeroes_the_upper_half() {
        // `fadd d0, d1, d2; ret`. The result is a double, and a write to a `D`
        // register zeroes the upper half of the vector register - a lowering
        // that stored eight bytes without clearing would leave whatever the
        // destination held before.
        let runtime = TranslationRuntime::new(map_of(0x1000, &[0x1e62_2820, 0xd65f_03c0]));
        let mut memory = GuestMemory::new().expect("guest memory");
        let mut context = context(&mut memory);
        let mut one_and_a_half = [0u8; 16];
        one_and_a_half[..8].copy_from_slice(&1.5f64.to_le_bytes());
        one_and_a_half[8..].copy_from_slice(&[0xaa; 8]);
        let mut two_and_a_quarter = [0u8; 16];
        two_and_a_quarter[..8].copy_from_slice(&2.25f64.to_le_bytes());
        memory.set_vector_register(1, one_and_a_half);
        memory.set_vector_register(2, two_and_a_quarter);
        let mut destination = [0u8; 16];
        destination[8..].copy_from_slice(&[0xff; 8]);
        memory.set_vector_register(0, destination);

        runtime.call(0x1000, &mut context).expect("the chain runs");

        let value = memory.vector_register(0);
        let got = f64::from_le_bytes(value[..8].try_into().unwrap());
        assert_eq!(
            got, 3.75,
            "the two doubles were added, got {got:?} in {value:?}"
        );
        assert_eq!(&value[8..], &[0u8; 8], "and the upper half was zeroed");
    }

    #[test]
    fn fneg_flips_the_sign_bit_and_leaves_the_payload_alone() {
        // `fneg d0, d1; ret`. A negation is a sign-bit operation, so a NaN keeps
        // its payload and `0.0` becomes `-0.0` - a lowering that computed `0.0 -
        // x` would get the sign of a zero operand wrong.
        let runtime = TranslationRuntime::new(map_of(0x1000, &[0x1e61_4020, 0xd65f_03c0]));
        let mut memory = GuestMemory::new().expect("guest memory");
        let mut context = context(&mut memory);
        let mut source = [0u8; 16];
        source[..8].copy_from_slice(&0.0f64.to_le_bytes());
        memory.set_vector_register(1, source);

        runtime.call(0x1000, &mut context).expect("the chain runs");

        let value = memory.vector_register(0);
        let negated = f64::from_le_bytes(value[..8].try_into().unwrap());
        assert!(negated.is_sign_negative(), "the sign bit was flipped");
        assert_eq!(negated, 0.0, "and the value is still a zero");
    }

    #[test]
    fn a_post_indexed_ldp_loads_x30_and_returns_through_it() {
        // `ldp x29, x30, [sp], #0x20; ret`: the load writes both registers and
        // the post-index moves SP after it. A lowering that read the pair after
        // the increment, or dropped the second register, would leave X30 as the
        // caller's own return address and the `ret` would go back into the body
        // it just left.
        let mut map = CodeMap::new();
        let epilogue: Vec<u8> = [0xa8c2_7bfdu32, 0xd65f_03c0]
            .iter()
            .flat_map(|word| word.to_le_bytes())
            .collect();
        map.insert(0x1000, epilogue).expect("the epilogue");
        // `movz x0, #42; movn x30, #0 (the host frame); ret`: the callee answers, then ends the
        // chain, so the only way to reach 42 is through the loaded X30.
        let callee: Vec<u8> = [0xd280_0540u32, 0x9280_001e, 0xd65f_03c0]
            .iter()
            .flat_map(|word| word.to_le_bytes())
            .collect();
        map.insert(0x2000, callee).expect("the callee");
        let runtime = TranslationRuntime::new(map);
        let mut memory = GuestMemory::new().expect("guest memory");
        let mut context = context(&mut memory);
        let sp = context.sp - 0x20;
        context.sp = sp;
        memory.write_u64(sp, 0x29).expect("saved x29");
        memory.write_u64(sp + 8, 0x2000).expect("saved x30");
        context.registers[30] = 0x1004;

        let result = runtime.call(0x1000, &mut context).expect("the chain runs");
        assert_eq!(context.sp, sp + 0x20, "the post-index moved SP");
        assert_eq!(result, 42, "and the ret went where the stack said");
    }

    #[test]
    fn a_unit_whose_last_branch_is_not_taken_reaches_the_body_at_its_end() {
        // The shape busybox's atexit loop has: the unit ends with a conditional
        // branch, the branch is not taken, and the address it would have fallen
        // through to is a body the map holds. The chain has somewhere to go, so
        // it must go there - ending the chain instead would be a clean return
        // the guest never made.
        //
        //   0x0ff0  ret
        //   0x1000  subs x0, x0, #1
        //   0x1004  b.ne 0x0ff0
        //   0x1008  movz x0, #42
        //   0x100c  ret
        let mut map = CodeMap::new();
        map.insert(0x0ff0, 0xd65f_03c0u32.to_le_bytes().to_vec())
            .expect("the branch target's body");
        let unit: Vec<u8> = [0xf100_0400u32, 0x54ff_ff61]
            .iter()
            .flat_map(|word| word.to_le_bytes())
            .collect();
        map.insert(0x1000, unit).expect("the unit");
        let tail: Vec<u8> = [0xd280_0540u32, 0xd65f_03c0]
            .iter()
            .flat_map(|word| word.to_le_bytes())
            .collect();
        map.insert(0x1008, tail).expect("the body after it");
        let runtime = TranslationRuntime::new(map);
        let mut memory = GuestMemory::new().expect("guest memory");
        let mut context = context(&mut memory);
        context.registers[0] = 1;
        runtime.enable_trace(64);

        let result = runtime.call(0x1000, &mut context).expect("the chain runs");
        assert_eq!(
            runtime.trace(),
            vec![0x1000, 0x1008],
            "the chain entered the body at the unit's end"
        );
        assert_eq!(result, 42, "and the body's own answer came back");
    }

    #[test]
    fn a_supervisor_call_ends_the_block_with_its_immediate_and_leaves_the_guest_whole() {
        let runtime = TranslationRuntime::new(map_of(0x1000, &SUPERVISOR_CALL));
        let mut memory = GuestMemory::new().expect("guest memory");
        let mut context = context(&mut memory);
        context.registers[0] = 0xfeed;
        context.registers[7] = 42;
        let budget = context.steps;

        let error = runtime
            .call(0x1000, &mut context)
            .expect_err("this run faults");
        assert!(
            matches!(error, EngineError::Exception { .. }),
            "the fault is the guest's own exception, not an engine defect: {error}"
        );
        assert_eq!(
            context.registers[0], 0xfeed,
            "the guest's x0 comes back as it stood: the engine answered nothing"
        );
        assert_eq!(
            context.fault, EXCEPTION_FAULT,
            "a supervisor call is its own fault code, not a memory fault"
        );
        assert_eq!(
            context.exception, 0,
            "the immediate is the instruction's own"
        );
        assert_eq!(
            context.registers[7], 42,
            "the register file is as the guest left it"
        );
        assert!(
            context.steps < budget,
            "the step the exception cost was charged"
        );
    }

    #[test]
    fn a_signed_high_multiply_answers_the_high_half_of_a_signed_product() {
        // `smulh x7, x0, x4; ret`. A decoder that ignored `op31` would treat the
        // word as `madd` and answer the low half in x7; a lowering that used the
        // unsigned multiply would answer the high half of a huge positive number.
        // Both are wrong here and neither is zero, which is why the operands are
        // chosen negative rather than merely unequal.
        //
        // The operands are `-1` and `1`, which is the pair that separates the two
        // instructions completely: the signed product is -1 and its high half is
        // all ones, while the unsigned product is 2^64-1 and its high half is
        // zero. With `-1` and `2` the unsigned answer would be 1 rather than 0,
        // which is a difference but not the cleanest one.
        const SMULH: [u32; 2] = [0x9b44_7c07, 0xd65f_03c0];
        const UMULH: [u32; 2] = [0x9bc4_7c07, 0xd65f_03c0];
        let signed_runtime = TranslationRuntime::new(map_of(0x1000, &SMULH));
        let unsigned_runtime = TranslationRuntime::new(map_of(0x1000, &UMULH));
        let mut signed_memory = GuestMemory::new().expect("guest memory");
        let mut signed_context = context(&mut signed_memory);
        signed_context.registers[0] = u64::MAX; // -1
        signed_context.registers[4] = 1;
        signed_runtime
            .call(0x1000, &mut signed_context)
            .expect("the block runs to its return");
        assert_eq!(
            signed_context.registers[7],
            u64::MAX,
            "(-1 * 1) >> 64 is all ones: the high half of a signed product"
        );
        // The same operands through the other row: a lowering that routed both
        // opcodes to one encoder would answer all ones here too.
        let mut unsigned_memory = GuestMemory::new().expect("guest memory");
        let mut unsigned_context = context(&mut unsigned_memory);
        unsigned_context.registers[0] = u64::MAX; // -1, read unsigned as 2^64-1
        unsigned_context.registers[4] = 1;
        unsigned_runtime
            .call(0x1000, &mut unsigned_context)
            .expect("the block runs to its return");
        assert_eq!(
            unsigned_context.registers[7], 0,
            "((2^64-1) * 1) >> 64 is zero: the unsigned row still answers unsigned"
        );
    }

    #[test]
    fn ldpsw_sign_extends_both_words_and_the_plain_pair_does_not() {
        // `ldpsw x3, x2, [x0, #0x14]` and `ldp w3, w2, [x0, #0x14]`: the same row
        // of the pair family with `opc` 0b01 and 0b00. Both load the two words at
        // 0x8000, and the words are `-1` and `-2`, so the two instructions must
        // answer different 64-bit values for the same bytes. A lowering that routed
        // `opc` 0b01 to the zero-extending path answers 0x0000_0000_ffff_ffff and
        // passes any case written with a positive word.
        const LDPSW: [u32; 2] = [0x6942_8803, 0xd65f_03c0];
        const LDP: [u32; 2] = [0x2942_8803, 0xd65f_03c0];

        let signed_runtime = TranslationRuntime::new(map_of(0x1000, &LDPSW));
        let mut memory = GuestMemory::new().expect("guest memory");
        let base = memory.stack_pointer() - 0x40;
        memory
            .write_width(base + 0x14, 4, 0xffff_ffff)
            .expect("the first word");
        memory
            .write_width(base + 0x18, 4, 0xffff_fffe)
            .expect("the second word");
        let mut signed_context = context(&mut memory);
        signed_context.registers[0] = base;
        signed_runtime
            .call(0x1000, &mut signed_context)
            .expect("the block runs to its return");
        assert_eq!(
            signed_context.registers[3],
            u64::MAX,
            "ldpsw sign-extends the word -1 into all sixty-four bits"
        );
        assert_eq!(
            signed_context.registers[2],
            u64::MAX - 1,
            "and the second word -2 into all ones but the lowest bit"
        );

        let unsigned_runtime = TranslationRuntime::new(map_of(0x1000, &LDP));
        let mut memory = GuestMemory::new().expect("guest memory");
        let base = memory.stack_pointer() - 0x40;
        memory
            .write_width(base + 0x14, 4, 0xffff_ffff)
            .expect("the first word");
        memory
            .write_width(base + 0x18, 4, 0xffff_fffe)
            .expect("the second word");
        let mut unsigned_context = context(&mut memory);
        unsigned_context.registers[0] = base;
        unsigned_runtime
            .call(0x1000, &mut unsigned_context)
            .expect("the block runs to its return");
        assert_eq!(
            unsigned_context.registers[3], 0xffff_ffff,
            "the plain pair zero-extends the same word, so the two opcodes are not one lowering"
        );
    }

    #[test]
    fn the_exception_immediate_travels_with_the_fault() {
        // `svc #64; ret`: the immediate is not always zero, and a code path that
        // hardcodes zero would pass the test above.
        let runtime = TranslationRuntime::new(map_of(0x1000, &[0xd400_0801, 0xd65f_03c0]));
        let mut memory = GuestMemory::new().expect("guest memory");
        let mut context = context(&mut memory);
        runtime
            .call(0x1000, &mut context)
            .expect_err("this run faults");
        assert_eq!(context.fault, EXCEPTION_FAULT);
        assert_eq!(context.exception, 64, "the immediate the encoding carries");
    }

    #[test]
    fn a_breakpoint_and_a_halt_are_distinguishable_from_a_supervisor_call() {
        for (word, code, name) in [
            (0xd420_0000u32, BREAKPOINT_FAULT, "brk #0"),
            (0xd440_0000, HALT_FAULT, "hlt #0"),
        ] {
            let runtime = TranslationRuntime::new(map_of(0x1000, &[word, 0xd65f_03c0]));
            let mut memory = GuestMemory::new().expect("guest memory");
            let mut context = context(&mut memory);
            runtime
                .call(0x1000, &mut context)
                .expect_err("this run faults");
            assert_eq!(context.fault, code, "{name} has its own fault code");
            assert_ne!(context.fault, EXCEPTION_FAULT, "{name} is not an svc");
        }
    }

    #[test]
    fn a_permanently_undefined_word_traps_instead_of_refusing_the_body() {
        // `udf #0; ret`. A body that carries alignment padding ends in these
        // words, and refusing the word refused the whole function: `__set_
        // thread_area` in a musl static binary is twelve bytes of code in a
        // sixteen-byte range, and every musl program stopped in startup because
        // of the two zero words after its `ret`.
        let words: [u32; 2] = [0x0000_0000, 0xd65f_03c0];
        let runtime = TranslationRuntime::new(map_of(0x1000, &words));
        let mut memory = GuestMemory::new().expect("guest memory");
        let mut context = context(&mut memory);
        let error = runtime
            .call(0x1000, &mut context)
            .expect_err("this run faults");
        assert!(
            matches!(error, EngineError::Exception { .. }),
            "the word is the guest's own trap, not an engine defect: {error}"
        );
        assert_eq!(
            context.fault, UNDEFINED_FAULT,
            "a udf is its own fault code, not an svc and not a memory fault"
        );
        assert_eq!(context.exception, 0, "the immediate the encoding carries");

        // The interpreter has to say the same thing about the same words, or the
        // two paths disagree about what the architecture means.
        let bytes: Vec<u8> = words.iter().flat_map(|word| word.to_le_bytes()).collect();
        let function = crate::interpreter::ReferenceInterpreter::compile_at(&bytes, 0x1000)
            .expect("the interpreter takes the body");
        let mut memory = GuestMemory::new().expect("guest memory");
        match function.execute_with_state([0; 6], &mut memory, 100) {
            Err(crate::error::TranslationError::GuestException { kind, immediate }) => {
                assert_eq!(
                    kind,
                    crate::arm64::ExceptionKind::Undefined,
                    "the interpreter calls it what the decoder calls it"
                );
                assert_eq!(immediate, 0);
            }
            other => panic!("the interpreter should trap on udf: {other:?}"),
        }
    }

    /// `udf #7` carries its immediate, so a path that hardcodes zero fails.
    #[test]
    fn the_undefined_immediate_is_the_encodings_own() {
        let runtime = TranslationRuntime::new(map_of(0x1000, &[0x0000_0007, 0xd65f_03c0]));
        let mut memory = GuestMemory::new().expect("guest memory");
        let mut context = context(&mut memory);
        runtime
            .call(0x1000, &mut context)
            .expect_err("this run faults");
        assert_eq!(context.fault, UNDEFINED_FAULT);
        assert_eq!(context.exception, 7, "the immediate the encoding carries");
    }

    /// `mrs x0, tpidr_el0; ret`.
    const READ_THREAD_POINTER: [u32; 2] = [0xd53b_d040, 0xd65f_03c0];

    #[test]
    fn the_thread_pointer_is_read_from_the_context_so_two_threads_differ() {
        let runtime = TranslationRuntime::new(map_of(0x1000, &READ_THREAD_POINTER));
        let mut first_memory = GuestMemory::new().expect("guest memory");
        let mut second_memory = GuestMemory::new().expect("guest memory");
        let mut first = context(&mut first_memory);
        let mut second = context(&mut second_memory);
        first.thread_pointer = 0x7f00_0000_1000;
        second.thread_pointer = 0x7f00_0000_2000;

        assert_eq!(
            runtime
                .call(0x1000, &mut first)
                .expect("the chain returns a result"),
            0x7f00_0000_1000,
            "the guest reads the thread pointer the engine set for its thread"
        );
        assert_eq!(
            runtime
                .call(0x1000, &mut second)
                .expect("the chain returns a result"),
            0x7f00_0000_2000,
            "a second thread has its own thread pointer"
        );
        assert_eq!(
            first.registers[0], 0x7f00_0000_1000,
            "the value is in the guest's register file, not in a host register"
        );
    }

    #[test]
    fn falling_off_the_end_of_a_body_reports_the_site_it_ran_off() {
        // A body with no terminator: the guard fires, and the address recorded is
        // the address the body was trying to continue at - the site, which is a
        // translation-time constant rather than anything the guest named.
        let words: [u32; 2] = [0xd280_0020, 0xd280_0040]; // mov x0, #1; mov x0, #2
        let runtime = TranslationRuntime::new(map_of(0x1000, &words));
        let mut memory = GuestMemory::new().expect("memory");
        let make_context = context;
        let mut context = make_context(&mut memory);
        runtime
            .call(0x1000, &mut context)
            .expect_err("this run faults");
        assert_ne!(context.fault, 0, "running off the end faults");
        assert_eq!(
            context.fault_address, 0x1000,
            "and the fault names the body it happened in"
        );
        assert_eq!(
            context.fault_address_valid, 1,
            "the site is a valid address"
        );
    }

    #[test]
    fn a_continuation_entered_after_a_helper_carrying_body_keeps_its_frame() {
        // Body A takes a frame and enters B through a register; B carries the
        // image's CAS word and returns; the dispatcher then enters A's
        // continuation, which reads SP. Nothing the guest executes moves SP
        // across that boundary, so the continuation has to see the frame A
        // pushed. This is the shape the census caught: entry 15 on a real
        // frame, entry 16 on a zero SP.
        let mut map = CodeMap::new();
        map.insert(
            0x4000,
            [0xd100_43ffu32, 0xd63f_0120] // sub sp, sp, #16; blr x9
                .iter()
                .flat_map(|word| word.to_le_bytes())
                .collect(),
        )
        .expect("body A");
        map.insert(
            0x4008,
            [0x9100_03e2u32, 0x9280_001e, 0xd65f_03c0] // mov x2, sp; movn x30, #0 (the host frame); ret
                .iter()
                .flat_map(|word| word.to_le_bytes())
                .collect(),
        )
        .expect("A's continuation");
        map.insert(
            0x4020,
            [0xc8a0_7c41u32, 0xd65f_03c0] // cas x0, x1, [x2]; ret
                .iter()
                .flat_map(|word| word.to_le_bytes())
                .collect(),
        )
        .expect("body B");

        let runtime = TranslationRuntime::new(map);
        let mut memory = GuestMemory::new().expect("memory");
        memory.map_region(0x8000, vec![0; 16]).expect("scratch");
        memory
            .write_width(0x8000, 8, 0x1122_3344_5566_7788)
            .expect("the compared value");
        let make_context = context;
        let mut context = make_context(&mut memory);
        let entry = context.sp;
        context.registers[0] = 0x1122_3344_5566_7788;
        context.registers[1] = 0xdead_beef_dead_beef;
        context.registers[2] = 0x8000;
        context.registers[9] = 0x4020;

        runtime.enable_trace(8);
        runtime
            .call(0x4000, &mut context)
            .expect("the chain returns a result");
        assert_eq!(
            context.fault,
            0,
            "the chain ran: {:?} at {:#x}",
            runtime.refusal(),
            context.fault_address
        );
        assert_eq!(
            runtime.trace(),
            vec![0x4000, 0x4020, 0x4008],
            "A, then B, then A's continuation"
        );
        let entries = runtime.trace_entries();
        assert_eq!(
            entries[1].sp,
            entry - 16,
            "B entered on A's frame: {}",
            entries[1]
        );
        assert_eq!(
            entries[2].sp,
            entry - 16,
            "and the continuation is still on it: {}",
            entries[2]
        );
        assert_eq!(
            context.registers[2],
            entry - 16,
            "which is what the continuation reads out of SP"
        );

        // The same shape with the CAS faulting instead of completing, resumed
        // at the continuation the way a host resumes after a guest fault. If
        // the loss were on the fault exit rather than on the return, this is
        // where it would show.
        let mut context = make_context(&mut memory);
        let entry = context.sp;
        context.registers[0] = 0x1122_3344_5566_7788;
        context.registers[1] = 0xdead_beef_dead_beef;
        context.registers[2] = 0x9000_0000; // unmapped
        context.registers[9] = 0x4020;
        runtime
            .call(0x4000, &mut context)
            .expect_err("this run faults");
        assert_ne!(context.fault, 0, "the CAS faulted on the unmapped address");
        assert_eq!(
            context.sp,
            entry - 16,
            "the faulting body leaves the guest's frame in the context"
        );
        runtime
            .resume(0x4008, &mut context)
            .expect("the resume continues the chain");
        assert_eq!(
            context.registers[2],
            entry - 16,
            "and a resume enters the continuation on the same frame"
        );
    }

    #[test]
    fn a_register_entered_address_inside_a_body_is_a_branch_target_fault() {
        // The census's entry 16 was a continuation inside a function, and the
        // question was whether entering a body part-way through is what loses
        // the frame. It is not reachable at all: the dispatcher enters an
        // address only where the map holds a body, so a register value that
        // points at a body's second word is a branch-target fault and not a
        // mid-body entry. That rules the shape out, and it leaves the frame
        // intact on the way out.
        let mut map = CodeMap::new();
        map.insert(
            0x4000,
            [0xd100_43ffu32, 0xd63f_0120] // sub sp, sp, #16; blr x9
                .iter()
                .flat_map(|word| word.to_le_bytes())
                .collect(),
        )
        .expect("body A");
        map.insert(
            0x5000,
            [0xd503_201fu32, 0x9100_03e2, 0xd65f_03c0] // nop; mov x2, sp; ret
                .iter()
                .flat_map(|word| word.to_le_bytes())
                .collect(),
        )
        .expect("the body a register value points into");

        let runtime = TranslationRuntime::new(map);
        let mut memory = GuestMemory::new().expect("memory");
        let make_context = context;
        let mut context = make_context(&mut memory);
        let entry = context.sp;
        context.registers[9] = 0x5004; // the body's second word, not its start
        runtime
            .call(0x4000, &mut context)
            .expect_err("this run faults");
        assert_ne!(context.fault, 0, "the entry was refused");
        // The classification here moved on 29 December 2026, and the intent of
        // this test did not. It used to assert `refusal() == None`, reading
        // "no refusal" as "a branch-target fault rather than a translator
        // refusal". That reading put two different things in one word: an
        // address that is not a place execution may enter, and a body that was
        // examined and refused. The second is a translator refusal; the first
        // is a rejected target, and it now carries why it was rejected, which
        // is what lets a caller tell a bad target from a bad address in memory.
        //
        // So the assertion is on which rejection it is, by variant:
        // `NoBodyAtAddress` for a target inside a region that no body starts at,
        // `CallTargetOutsideImage` for a target outside every region, and the
        // translator's own error for a body that was examined and refused.
        assert_eq!(
            runtime.refusal(),
            Some(TranslationError::NoBodyAtAddress { target: 0x5004 }),
            "a rejected target that says why, not a body that was refused"
        );
        assert_eq!(
            context.fault_address, 0x5004,
            "and it names the address the register held"
        );
        assert_eq!(
            context.sp,
            entry - 16,
            "the frame A pushed is still in the context"
        );
    }

    #[test]
    fn a_compare_and_swap_against_the_zero_register_leaves_the_stack_pointer_alone() {
        // 0xc85f7c40 is `ldxr x0, [x2]`. The CAS decode's mask did not look at
        // bits 23:21, so the load-exclusive group matched it and it became a CAS
        // with `Rs` = 31 - and 31 * 8 is the frame's stack pointer slot, so the
        // mismatch path wrote the loaded word into SP and the next body started
        // on a zero stack. `cas xzr, x0, [x2]` is the real `Rs` = 31 form: it
        // compares against zero and writes nothing.
        let mut memory = GuestMemory::new().expect("memory");
        memory.map_region(0x8000, vec![0; 16]).expect("scratch");
        let make_context = context;

        // `cas xzr, x0, [x2]`: compare zero against memory, mismatch, and the
        // loaded value lands in X0 while SP does not move.
        memory
            .write_width(0x8000, 8, 0x1122_3344_5566_7788)
            .expect("the compared word");
        let runtime = TranslationRuntime::new(map_of(0x6000, &[0xc8bf_7c40, 0xd65f_03c0]));
        let mut context = make_context(&mut memory);
        let entry = context.sp;
        context.registers[0] = 0xdead;
        context.registers[2] = 0x8000;
        runtime
            .call(0x6000, &mut context)
            .expect("the chain returns a result");
        assert_eq!(context.fault, 0, "it ran: {:?}", runtime.refusal());
        assert_eq!(context.sp, entry, "the stack pointer did not move");
        // `Rs` is the zero register in this word, so the observed value has
        // nowhere to go and `Rt` - x0, the value that would have been stored -
        // keeps what it had.
        assert_eq!(
            context.registers[0], 0xdead,
            "the mismatch discarded the observed word into the zero register"
        );
        assert_eq!(
            memory.read_width(0x8000, 8).expect("the word"),
            0x1122_3344_5566_7788,
            "with nothing stored"
        );

        // `cas x1, xzr, [x2]`: the compare matches, so the store lands and
        // writes zero, and Xt receives nothing because it is the zero register.
        let runtime = TranslationRuntime::new(map_of(0x6010, &[0xc8a1_7c5f, 0xd65f_03c0]));
        let mut context = make_context(&mut memory);
        let entry = context.sp;
        context.registers[1] = 0x1122_3344_5566_7788;
        context.registers[2] = 0x8000;
        runtime
            .call(0x6010, &mut context)
            .expect("the chain returns a result");
        assert_eq!(context.fault, 0, "it ran: {:?}", runtime.refusal());
        assert_eq!(context.sp, entry, "the stack pointer did not move");
        assert_eq!(
            memory.read_width(0x8000, 8).expect("the word"),
            0,
            "the matching compare stored Xt, which is zero"
        );
    }

    #[test]
    fn the_widening_multiplies_extend_their_operands_before_accumulating() {
        // 0x9b257cc5 is the image's word: `smull x5, w6, w5`. It is not
        // `madd` - bit 21 is set, which makes it the signed widening form - and
        // the difference is that both operands are the low 32 bits, sign- or
        // zero-extended to 64, before the product is accumulated.
        assert!(matches!(
            crate::arm64::decode(0x9b25_7cc5, 0),
            Ok(crate::arm64::Arm64Instruction::MultiplyLong {
                rd: 5,
                rn: 6,
                rm: 5,
                ra: 31,
                subtract: false,
                signed: true,
            })
        ));

        let cases: [(u32, u64); 5] = [
            (0x9b25_7cc5, 0xffff_ffff_ffff_fffa), // smull x5, w6, w5: -2 * 3
            (0x9b27_20c5, 0x0fff_ffff_ffff_fff2), // smaddl x5, w6, w7, x8: acc + (-2 * 7)
            (0x9ba7_20c5, 0x1000_0006_ffff_fff2), // umaddl: acc + (0xfffffffe * 7)
            (0x9b27_a0c5, 0x1000_0000_0000_000e), // smsubl: acc - (-2 * 7)
            (0x9ba7_a0c5, 0x0fff_fff9_0000_000e), // umsubl: acc - (0xfffffffe * 7)
        ];
        for (word, expected) in cases {
            // The expectations above are worked out by hand rather than taken
            // from the interpreter, because both would share one reading of the
            // widening rule: x6 is -2 as a word and 0xfffffffe as an unsigned
            // one, and that is the whole difference between the signed and the
            // unsigned pairs.
            let words = [word, 0xd65f_03c0];
            let mut memory = GuestMemory::new().expect("memory");
            let runtime = TranslationRuntime::new(map_of(0x7040, &words));
            let make_context = context;
            let mut context = make_context(&mut memory);
            context.registers[5] = 3;
            context.registers[6] = 0xffff_ffff_ffff_fffe;
            context.registers[7] = 0xffff_ffff_0000_0007;
            context.registers[8] = 0x1000_0000_0000_0000;
            runtime
                .call(0x7040, &mut context)
                .expect("the chain returns a result");
            assert_eq!(
                context.fault,
                0,
                "{word:#010x} ran: {:?}",
                runtime.refusal()
            );
            assert_eq!(context.registers[5], expected, "{word:#010x} lowered");
        }
    }

    #[test]
    fn a_call_to_a_body_that_is_only_a_ret_returns_the_callee_saved_registers() {
        // 0x25e1d0 in the image is four bytes: a single `ret`, sitting just
        // before __init_libc's prologue and called with `bl` from 0x25e2e4. It
        // is the only thing between a correct x19 and a wrong one, so: a caller
        // that calls it and then reads its callee-saved registers back.
        let mut map = CodeMap::new();
        map.insert(
            0x9600,
            [
                0x9400_0008u32, // bl 0x9620
                0xaa13_03e0,    // mov x0, x19
                0xaa14_03e1,    // mov x1, x20
                0xaa15_03e2,    // mov x2, x21
                0x9280_001e,    // movn x30, #0 (the host frame)
                0xd65f_03c0,    // ret
            ]
            .iter()
            .flat_map(|word| word.to_le_bytes())
            .collect(),
        )
        .expect("the caller");
        map.insert(
            0x9620,
            [0xd65f_03c0u32] // ret, and nothing else
                .iter()
                .flat_map(|word| word.to_le_bytes())
                .collect(),
        )
        .expect("the thunk");
        let runtime = TranslationRuntime::new(map);
        let mut memory = GuestMemory::new().expect("memory");
        let make_context = context;
        let mut context = make_context(&mut memory);
        context.sp -= 256;
        context.registers[19] = 0x1111_1111_1111_1111;
        context.registers[20] = 0x2222_2222_2222_2222;
        context.registers[21] = 0x3333_3333_3333_3333;
        runtime
            .call(0x9600, &mut context)
            .expect("the chain returns a result");
        assert_eq!(context.fault, 0, "it ran: {:?}", runtime.refusal());
        assert_eq!(context.registers[0], 0x1111_1111_1111_1111, "x19 survived");
        assert_eq!(context.registers[1], 0x2222_2222_2222_2222, "x20 survived");
        assert_eq!(context.registers[2], 0x3333_3333_3333_3333, "x21 survived");

        // And where the caller itself was reached through a register call.
        let mut map = CodeMap::new();
        map.insert(
            0x9620,
            [0xd63f_0120u32, 0xd65f_03c0] // blr x9; ret
                .iter()
                .flat_map(|word| word.to_le_bytes())
                .collect(),
        )
        .expect("the entry");
        map.insert(
            0x9630,
            [
                0x9400_000cu32, // bl 0x9660
                0xaa13_03e0,    // mov x0, x19
                0xaa14_03e1,    // mov x1, x20
                0x9280_001e,    // movn x30, #0 (the host frame)
                0xd65f_03c0,    // ret
            ]
            .iter()
            .flat_map(|word| word.to_le_bytes())
            .collect(),
        )
        .expect("the caller reached through a register");
        map.insert(
            0x9660,
            [0xd65f_03c0u32]
                .iter()
                .flat_map(|word| word.to_le_bytes())
                .collect(),
        )
        .expect("the thunk again");
        let runtime = TranslationRuntime::new(map);
        let mut context = make_context(&mut memory);
        context.sp -= 256;
        context.registers[9] = 0x9630;
        context.registers[19] = 0x1111_1111_1111_1111;
        context.registers[20] = 0x2222_2222_2222_2222;
        runtime
            .call(0x9620, &mut context)
            .expect("the chain returns a result");
        assert_eq!(context.fault, 0, "it ran: {:?}", runtime.refusal());
        assert_eq!(context.registers[0], 0x1111_1111_1111_1111, "x19 survived");
        assert_eq!(context.registers[1], 0x2222_2222_2222_2222, "x20 survived");
    }

    #[test]
    fn a_pair_store_at_a_stack_offset_writes_both_registers() {
        let words = [
            0xa901_53f3, // 0x9500: stp x19, x20, [sp, #16]
            0xd280_0013, // 0x9504: mov x19, #0
            0xd280_0014, // 0x9508: mov x20, #0
            0xa941_5bf5, // 0x950c: ldp x21, x22, [sp, #16]
            0xd65f_03c0, // 0x9510: ret
        ];
        let runtime = TranslationRuntime::new(map_of(0x9500, &words));
        let mut memory = GuestMemory::new().expect("memory");
        let make_context = context;
        let mut context = make_context(&mut memory);
        context.sp -= 256;
        context.registers[19] = 0x1111_1111_1111_1111;
        context.registers[20] = 0x2222_2222_2222_2222;
        runtime
            .call(0x9500, &mut context)
            .expect("the chain returns a result");
        assert_eq!(context.fault, 0, "it ran: {:?}", runtime.refusal());
        assert_eq!(
            context.registers[21], 0x1111_1111_1111_1111,
            "the pair store wrote the first register"
        );
        assert_eq!(
            context.registers[22], 0x2222_2222_2222_2222,
            "and the second"
        );

        // The exact sequence the failing callee used, as one body: two pair
        // stores at different offsets, the registers clobbered, then the
        // restore from the lower pair.
        let words = [
            0xa901_53f3, // 0x9540: stp x19, x20, [sp, #16]
            0xa902_53f3, // 0x9544: stp x19, x20, [sp, #32]
            0xd295_5553, // 0x9548: mov x19, #0xaaaa
            0xd297_7774, // 0x954c: mov x20, #0xbbbb
            0xa941_53f3, // 0x9550: ldp x19, x20, [sp, #16]
            0xd65f_03c0, // 0x9554: ret
        ];
        let runtime = TranslationRuntime::new(map_of(0x9540, &words));
        let mut context = make_context(&mut memory);
        context.sp -= 256;
        context.registers[19] = 0x1111_1111_1111_1111;
        context.registers[20] = 0x2222_2222_2222_2222;
        runtime
            .call(0x9540, &mut context)
            .expect("the chain returns a result");
        assert_eq!(context.fault, 0, "it ran: {:?}", runtime.refusal());
        assert_eq!(
            context.registers[19], 0x1111_1111_1111_1111,
            "two pairs and a restore: the first register"
        );
        assert_eq!(
            context.registers[20], 0x2222_2222_2222_2222,
            "two pairs and a restore: the second"
        );

        // The same instructions inside a callee that a unit carries.
        let mut map = CodeMap::new();
        map.insert(
            0x9520,
            [0x9400_0004u32, 0xd65f_03c0] // bl 0x9530; ret
                .iter()
                .flat_map(|word| word.to_le_bytes())
                .collect(),
        )
        .expect("the caller");
        map.insert(
            0x9530,
            [
                0xa901_53f3u32,
                0xd280_0013,
                0xd280_0014,
                0xa941_5bf5,
                0x9280_001e,
                0xd65f_03c0,
            ]
            .iter()
            .flat_map(|word| word.to_le_bytes())
            .collect(),
        )
        .expect("the callee");
        let runtime = TranslationRuntime::new(map);
        let mut context = make_context(&mut memory);
        context.sp -= 256;
        context.registers[19] = 0x1111_1111_1111_1111;
        context.registers[20] = 0x2222_2222_2222_2222;
        runtime
            .call(0x9520, &mut context)
            .expect("the chain returns a result");
        assert_eq!(context.fault, 0, "the unit ran: {:?}", runtime.refusal());
        assert_eq!(
            context.registers[21], 0x1111_1111_1111_1111,
            "through the unit: the first register"
        );
        assert_eq!(
            context.registers[22], 0x2222_2222_2222_2222,
            "through the unit: and the second"
        );
    }

    #[test]
    fn the_extended_register_forms_add_and_compare_at_both_widths() {
        // The family the image needs at `alloc_slot`: `subs xzr, x2, w0, sxtw`
        // is a compare against a sign-extended word, and the unflagged and
        // 32-bit shapes share the encoding.
        struct Case {
            word: u32,
            label: &'static str,
            setup: &'static [(usize, u64)],
            flags_in: u64,
            flags_out: u64,
            check: (usize, u64),
        }
        let cases: &[Case] = &[
            Case {
                word: 0xeb20_c05f, // subs xzr, x2, w0, sxtw
                label: "subs xzr, x2, w0, sxtw against a positive word",
                setup: &[(2, 10), (0, 3)],
                flags_in: 0b1111,
                // 10 - 3 does not borrow: C set, nothing else.
                flags_out: 0b0010,
                check: (2, 10),
            },
            Case {
                word: 0xeb20_c05f, // subs xzr, x2, w0, sxtw
                label: "subs xzr, x2, w0, sxtw against a negative word",
                setup: &[(2, 10), (0, 0xffff_ffff_ffff_fffe)],
                flags_in: 0b0000,
                // The low word is -2 and sxtw widens it to 64 bits, so the
                // comparison subtracts 0xfffffffffffffffe as an unsigned
                // value: the signed result is 12, but 10 is below that operand,
                // so the subtraction borrows and C is clear.
                flags_out: 0b0000,
                check: (2, 10),
            },
            Case {
                word: 0xab21_cc42, // adds x2, x2, w1, sxtw #3
                label: "adds x2, x2, w1, sxtw #3",
                setup: &[(2, 1), (1, 0xffff_ffff_ffff_fffd)],
                flags_in: 0b0000,
                // -3 shifted left by 3 is -24; 1 + -24 is negative, no carry.
                flags_out: 0b1000,
                check: (2, 0xffff_ffff_ffff_ffe9),
            },
            Case {
                word: 0x0b21_cc42, // add w2, w2, w1, sxtw #3
                label: "add w2, w2, w1, sxtw #3 zero-extends into the destination",
                setup: &[(2, 0xffff_ffff_0000_0001), (1, 0xffff_ffff_ffff_fffd)],
                flags_in: 0b1010,
                flags_out: 0b1010, // the unflagged form leaves the flags alone
                check: (2, 0x0000_0000_ffff_ffe9),
            },
            Case {
                word: 0x8b23_0442, // add x2, x2, w3, uxtb #1
                label: "add x2, x2, w3, uxtb #1 widens the low byte and shifts it",
                setup: &[(2, 0x1_0000_0000), (3, 0xffff_ffff_ffff_ffff)],
                flags_in: 0b0101,
                flags_out: 0b0101, // the unflagged form leaves the flags alone
                check: (2, 0x1_0000_01fe),
            },
        ];
        for case in cases {
            let mut memory = GuestMemory::new().expect("memory");
            let mut state = context(&mut memory);
            for &(register, value) in case.setup {
                state.registers[register] = value;
            }
            state.flags = case.flags_in;
            let runtime = TranslationRuntime::new(map_of(0x8300, &[case.word, 0xd65f_03c0]));
            runtime
                .call(0x8300, &mut state)
                .expect("the chain returns a result");
            assert_eq!(
                state.fault,
                0,
                "{}: it ran, refusal {:?}",
                case.label,
                runtime.refusal()
            );
            assert_eq!(
                state.flags & 0xf,
                case.flags_out,
                "{}: N Z C V, translated",
                case.label
            );
            assert_eq!(
                state.registers[case.check.0], case.check.1,
                "{}: register, whole 64 bits",
                case.label
            );

            let interpreter = ReferenceInterpreter::compile_at(&case.word.to_le_bytes(), 0x8300)
                .expect("compile");
            let mut interpreted_memory = GuestMemory::new().expect("memory");
            let mut registers = [0u64; 31];
            for &(register, value) in case.setup {
                registers[register] = value;
            }
            let stepped = interpreter
                .execute_stepwise(
                    &GuestState {
                        registers,
                        sp: interpreted_memory.stack_pointer(),
                        flags: Nzcv {
                            n: case.flags_in & 0b1000 != 0,
                            z: case.flags_in & 0b0100 != 0,
                            c: case.flags_in & 0b0010 != 0,
                            v: case.flags_in & 0b0001 != 0,
                        },
                    },
                    &mut interpreted_memory,
                    1,
                )
                .expect("one step");
            let stepped = match stepped {
                ExecutionStop::Returned(state) | ExecutionStop::BudgetExhausted(state) => state,
            };
            assert_eq!(
                stepped.registers[case.check.0], case.check.1,
                "{}: interpreter destination",
                case.label
            );
            let flags = u64::from(stepped.flags.n) << 3
                | u64::from(stepped.flags.z) << 2
                | u64::from(stepped.flags.c) << 1
                | u64::from(stepped.flags.v);
            assert_eq!(flags, case.flags_out, "{}: interpreter flags", case.label);
        }
    }

    #[test]
    fn every_extend_option_is_separated_by_a_source_with_its_high_bits_set() {
        // The option table has pairs that agree whenever the high bits of the
        // source are zero: UXTW and SXTW differ only when bit 31 is set, UXTB
        // and SXTB only when bit 7 is, UXTH and SXTH only when bit 15 is, and
        // at 64-bit width UXTX and SXTX are both no-ops. A swapped table would
        // pass every test whose inputs are small, so each option is given a
        // source with those bits set.
        //
        // `add x2, x2, w1, <option>` with shift 0, so the extension is the only
        // thing the result depends on.
        let cases: &[(u32, &'static str, u64, u64)] = &[
            (0x8b210042, "uxtb", 0xffff_ffff_ffff_ff80, 0x80),
            (0x8b212042, "uxth", 0xffff_ffff_ffff_8000, 0x8000),
            (0x8b214042, "uxtw", 0xffff_ffff_8000_0000, 0x8000_0000),
            (
                0x8b216042,
                "uxtx",
                0xffff_ffff_ffff_ffff,
                0xffff_ffff_ffff_ffff,
            ),
            (
                0x8b218042,
                "sxtb",
                0xffff_ffff_ffff_ff80,
                0xffff_ffff_ffff_ff80,
            ),
            (
                0x8b21a042,
                "sxth",
                0xffff_ffff_ffff_8000,
                0xffff_ffff_ffff_8000,
            ),
            (
                0x8b21c042,
                "sxtw",
                0xffff_ffff_8000_0000,
                0xffff_ffff_8000_0000,
            ),
            (
                0x8b21e042,
                "sxtx",
                0xffff_ffff_ffff_ffff,
                0xffff_ffff_ffff_ffff,
            ),
        ];
        for &(word, option, source, extended) in cases {
            let mut memory = GuestMemory::new().expect("memory");
            let mut state = context(&mut memory);
            state.registers[1] = source;
            let runtime = TranslationRuntime::new(map_of(0x8300, &[word, 0xd65f_03c0]));
            runtime
                .call(0x8300, &mut state)
                .expect("the chain returns a result");
            assert_eq!(state.fault, 0, "{option}: it ran");
            assert_eq!(
                state.registers[2], extended,
                "{option}: the extended operand, whole 64 bits"
            );

            let interpreter =
                ReferenceInterpreter::compile_at(&word.to_le_bytes(), 0x8300).expect("compile");
            let mut interpreted_memory = GuestMemory::new().expect("memory");
            let mut registers = [0u64; 31];
            registers[1] = source;
            let stepped = interpreter
                .execute_stepwise(
                    &GuestState {
                        registers,
                        sp: interpreted_memory.stack_pointer(),
                        flags: Nzcv {
                            n: false,
                            z: false,
                            c: false,
                            v: false,
                        },
                    },
                    &mut interpreted_memory,
                    1,
                )
                .expect("one step");
            let stepped = match stepped {
                ExecutionStop::Returned(state) | ExecutionStop::BudgetExhausted(state) => state,
            };
            assert_eq!(
                stepped.registers[2], extended,
                "{option}: interpreter agrees"
            );
        }
    }

    #[test]
    fn a_barrier_retires_without_changing_the_guest_state() {
        // `dmb ish` at the head of `nontrivial_free`, the word the run stopped
        // on. One guest thread, and the translator rebuilds state per body, so
        // the three barriers ask for nothing this engine does not already give.
        for (word, label) in [
            (0xd503_3bbfu32, "dmb ish"),
            (0xd503_3f9f, "dsb sy"),
            (0xd503_3fdf, "isb"),
        ] {
            let words = [word, 0x9100_0400, 0xd65f_03c0]; // barrier; add x0, x0, #1; ret
            let runtime = TranslationRuntime::new(map_of(0x8300, &words));
            let mut memory = GuestMemory::new().expect("memory");
            let mut context = context(&mut memory);
            context.registers[0] = 7;
            context.flags = 0b0101;
            let result = runtime
                .call(0x8300, &mut context)
                .expect("the chain returns a result");
            assert_eq!(
                context.fault,
                0,
                "{label}: it ran, refusal {:?}",
                runtime.refusal()
            );
            assert_eq!(result, 8, "{label}: the instruction after it ran");
            assert_eq!(
                context.flags & 0xf,
                0b0101,
                "{label}: the flags did not move"
            );

            let interpreter = ReferenceInterpreter::compile_at(
                &words
                    .iter()
                    .flat_map(|word| word.to_le_bytes())
                    .collect::<Vec<u8>>(),
                0x8300,
            )
            .expect("compile");
            let mut interpreted_memory = GuestMemory::new().expect("memory");
            let mut registers = [0u64; 31];
            registers[0] = 7;
            let state = interpreter
                .execute_stepwise(
                    &GuestState {
                        registers,
                        sp: interpreted_memory.stack_pointer(),
                        flags: Nzcv {
                            n: false,
                            z: true,
                            c: false,
                            v: true,
                        },
                    },
                    &mut interpreted_memory,
                    3,
                )
                .expect("three steps");
            let state = match state {
                ExecutionStop::Returned(state) | ExecutionStop::BudgetExhausted(state) => state,
            };
            assert_eq!(state.registers[0], 8, "{label}: the interpreter agrees");
            assert_eq!(
                (state.flags.n, state.flags.z, state.flags.c, state.flags.v),
                (false, true, false, true),
                "{label}: the interpreter's flags did not move"
            );
        }
    }

    #[test]
    fn an_add_or_subtract_reads_a_field_of_31_as_the_zero_register() {
        // With `S` set a field of 31 is the zero register in all three
        // positions, so a compare whose first operand is zero is an ordinary
        // compare - `subs xzr, xzr, x3, lsr #32`, the word the image stopped on.
        struct Case {
            word: u32,
            label: &'static str,
            setup: &'static [(usize, u64)],
            flags_in: u64,
            flags_out: u64,
            check: Option<(usize, u64)>,
        }
        let cases: &[Case] = &[
            Case {
                word: 0xeb41_83ff, // subs xzr, xzr, x3, lsr #32
                label: "subs xzr, xzr, x3, lsr #32",
                setup: &[(1, 0x0000_0002_0000_0000)],
                flags_in: 0b1111,
                // 0 - 2 borrows: N set, Z clear, C clear, V clear.
                flags_out: 0b1000,
                check: None,
            },
            Case {
                word: 0xeb03_03ff, // cmp xzr, x3
                label: "cmp xzr, x3",
                setup: &[(3, 0)],
                flags_in: 0b1000,
                // 0 - 0 is zero, and nothing borrows.
                flags_out: 0b0110,
                check: None,
            },
            Case {
                word: 0xab03_03ff, // cmn xzr, x3
                label: "cmn xzr, x3",
                setup: &[(3, 0xffff_ffff_ffff_ffff)],
                flags_in: 0b0000,
                // 0 + -1 is -1: N set, no carry out, no overflow.
                flags_out: 0b1000,
                check: None,
            },
            Case {
                word: 0x8b02_003f, // add xzr, x1, x2
                label: "add xzr, x1, x2 discards the sum",
                setup: &[(1, 0x11), (2, 0x22)],
                flags_in: 0b0111,
                flags_out: 0b0111,
                check: Some((0, 0x1234)),
            },
            Case {
                word: 0x6b41_001f, // cmp w0, w1, lsr #0
                label: "cmp w0, w1 at 32-bit width",
                setup: &[(0, 5), (1, 7)],
                flags_in: 0b0000,
                // 5 - 7 borrows: N set, C clear.
                flags_out: 0b1000,
                check: None,
            },
        ];
        for case in cases {
            let mut memory = GuestMemory::new().expect("memory");
            let mut context = context(&mut memory);
            for &(register, value) in case.setup {
                context.registers[register] = value;
            }
            context.registers[0] = if case.check.is_some() {
                0x1234
            } else {
                context.registers[0]
            };
            context.flags = case.flags_in;
            let runtime = TranslationRuntime::new(map_of(0x8300, &[case.word, 0xd65f_03c0]));
            runtime
                .call(0x8300, &mut context)
                .expect("the chain returns a result");
            assert_eq!(context.fault, 0, "{}: it ran", case.label);
            assert_eq!(
                context.flags & 0xf,
                case.flags_out,
                "{}: N Z C V, translated",
                case.label
            );
            if let Some((register, value)) = case.check {
                assert_eq!(
                    context.registers[register], value,
                    "{}: register, whole 64 bits",
                    case.label
                );
            }

            let interpreter = ReferenceInterpreter::compile_at(&case.word.to_le_bytes(), 0x8300)
                .expect("compile");
            let mut interpreted_memory = GuestMemory::new().expect("memory");
            let mut registers = [0u64; 31];
            for &(register, value) in case.setup {
                registers[register] = value;
            }
            if case.check.is_some() {
                registers[0] = 0x1234;
            }
            let state = interpreter
                .execute_stepwise(
                    &GuestState {
                        registers,
                        sp: interpreted_memory.stack_pointer(),
                        flags: Nzcv {
                            n: case.flags_in & 0b1000 != 0,
                            z: case.flags_in & 0b0100 != 0,
                            c: case.flags_in & 0b0010 != 0,
                            v: case.flags_in & 0b0001 != 0,
                        },
                    },
                    &mut interpreted_memory,
                    1,
                )
                .expect("one step");
            let state = match state {
                ExecutionStop::Returned(state) | ExecutionStop::BudgetExhausted(state) => state,
            };
            let flags = u64::from(state.flags.n) << 3
                | u64::from(state.flags.z) << 2
                | u64::from(state.flags.c) << 1
                | u64::from(state.flags.v);
            assert_eq!(flags, case.flags_out, "{}: interpreter flags", case.label);
        }
    }

    #[test]
    fn a_conditional_compare_takes_the_flags_it_names_or_the_ones_it_carries() {
        // The five conditional-compare words the census found in the image, with
        // the flags a reference computation gives them. Every one of them is the
        // immediate form, and four are `CCMN`, which adds - the operation the
        // engine refused to decode and would have lowered wrongly.
        struct Case {
            word: u32,
            label: &'static str,
            setup: &'static [(usize, u64)],
            flags_in: u64,
            flags_out: u64,
            check: Option<(usize, u64)>,
        }
        let cases: &[Case] = &[
            Case {
                word: 0xba41_0800, // ccmn x0, #1, #0, eq
                label: "ccmn x0, #1, #0, eq with the condition holding",
                setup: &[(0, 0x7fff_ffff_ffff_ffff)],
                flags_in: 0b0100,
                // 0x7fff.. + 1 overflows to the sign bit and nothing carries.
                flags_out: 0b1001,
                check: None,
            },
            Case {
                word: 0xba41_0800, // ccmn x0, #1, #0, eq
                label: "ccmn x0, #1, #0, eq with the condition failing",
                setup: &[(0, 0x7fff_ffff_ffff_ffff)],
                flags_in: 0b0000,
                // The flags are the instruction's own four bits, and only those.
                flags_out: 0b0000,
                check: Some((0, 0x7fff_ffff_ffff_ffff)),
            },
            Case {
                word: 0xba41_0804, // ccmn x0, #1, #4, eq
                label: "ccmn x0, #1, #4, eq with the condition failing",
                setup: &[(0, 1)],
                flags_in: 0b0000,
                flags_out: 0b0100,
                check: None,
            },
            Case {
                word: 0xba5f_0800, // ccmn x0, #0x1f, #0, eq
                label: "ccmn x0, #0x1f - the immediate is 31, not the zero register",
                setup: &[(0, 0)],
                flags_in: 0b0100,
                // 0 + 31 is not zero. Read as the zero register it would be.
                flags_out: 0b0000,
                check: None,
            },
            Case {
                word: 0xba44_9902, // ccmn x8, #4, #2, ls
                label: "ccmn x8, #4, #2, ls with the condition holding",
                setup: &[(8, 0xffff_ffff_ffff_fffd)],
                flags_in: 0b0100, // Z set, so `ls` holds
                // 0xffff..fd + 4 wraps to 1 and carries out.
                flags_out: 0b0010,
                check: None,
            },
            Case {
                word: 0xba44_9902, // ccmn x8, #4, #2, ls
                label: "ccmn x8, #4, #2, ls with the condition failing",
                setup: &[(8, 0)],
                flags_in: 0b0010, // C set and Z clear, so `ls` does not hold
                flags_out: 0b0010,
                check: None,
            },
            Case {
                word: 0xfa41_0800, // ccmp x0, #1, #0, eq
                label: "ccmp x0, #1, #0, eq - the subtract form",
                setup: &[(0, 0)],
                flags_in: 0b0100,
                // 0 - 1 borrows: N set, Z clear, C clear, V clear.
                flags_out: 0b1000,
                check: None,
            },
            Case {
                word: 0x7a5f_0800, // ccmp w0, #0x1f, #0, eq
                label: "ccmp w0, #0x1f, #0, eq at 32-bit width",
                setup: &[(0, 0xffff_ffff_0000_0000)],
                flags_in: 0b0100,
                // The low word is zero, so 0 - 31 borrows and sets N.
                flags_out: 0b1000,
                check: Some((0, 0xffff_ffff_0000_0000)),
            },
            Case {
                word: 0x9a83_0441, // csinc x1, x2, x3, eq
                label: "csinc x1, x2, x3, eq leaves the flags alone",
                setup: &[(2, 0x11), (3, 0x22)],
                flags_in: 0b0111,
                flags_out: 0b0111,
                check: Some((1, 0x11)),
            },
            Case {
                word: 0x1a83_0041, // csel w1, w2, w3, eq
                label: "csel w1, w2, w3, eq leaves the flags alone",
                setup: &[(2, 0x11), (3, 0x22)],
                flags_in: 0b0111,
                flags_out: 0b0111,
                check: Some((1, 0x11)),
            },
        ];
        for case in cases {
            let mut memory = GuestMemory::new().expect("memory");
            let mut context = context(&mut memory);
            for &(register, value) in case.setup {
                context.registers[register] = value;
            }
            context.flags = case.flags_in;
            let runtime = TranslationRuntime::new(map_of(0x8300, &[case.word, 0xd65f_03c0]));
            runtime
                .call(0x8300, &mut context)
                .expect("the chain returns a result");
            assert_eq!(context.fault, 0, "{}: it ran", case.label);
            assert_eq!(
                context.flags & 0xf,
                case.flags_out,
                "{}: N Z C V, translated",
                case.label
            );
            if let Some((register, value)) = case.check {
                assert_eq!(
                    context.registers[register], value,
                    "{}: register, whole 64 bits",
                    case.label
                );
            }

            let interpreter = ReferenceInterpreter::compile_at(&case.word.to_le_bytes(), 0x8300)
                .expect("compile");
            let mut interpreted_memory = GuestMemory::new().expect("memory");
            let mut registers = [0u64; 31];
            for &(register, value) in case.setup {
                registers[register] = value;
            }
            let state = interpreter
                .execute_stepwise(
                    &GuestState {
                        registers,
                        sp: interpreted_memory.stack_pointer(),
                        flags: Nzcv {
                            n: case.flags_in & 0b1000 != 0,
                            z: case.flags_in & 0b0100 != 0,
                            c: case.flags_in & 0b0010 != 0,
                            v: case.flags_in & 0b0001 != 0,
                        },
                    },
                    &mut interpreted_memory,
                    1,
                )
                .expect("one step");
            let state = match state {
                ExecutionStop::Returned(state) | ExecutionStop::BudgetExhausted(state) => state,
            };
            let flags = u64::from(state.flags.n) << 3
                | u64::from(state.flags.z) << 2
                | u64::from(state.flags.c) << 1
                | u64::from(state.flags.v);
            assert_eq!(flags, case.flags_out, "{}: interpreter flags", case.label);
        }
    }

    #[test]
    fn ands_against_a_shifted_register_sets_the_carry_the_shifter_names() {
        // The flag-setting quarter of the logical shifted-register group. The
        // carry is the part that goes wrong quietly: `lsl #n` carries out bit
        // `bits - n`, `lsr #n` carries out bit `n - 1`, `asr #n` carries out
        // the sign bit, and a shift of zero leaves the carry unchanged rather
        // than clearing it - which is why the first case sets C on the way in
        // and expects it back.
        struct Case {
            word: u32,
            label: &'static str,
            setup: &'static [(usize, u64)],
            check: (usize, u64),
            flags_in: u64,
            flags_out: u64,
        }
        let cases: &[Case] = &[
            Case {
                word: 0x6a01_0042, // ands w2, w2, w1
                label: "ands w2, w2, w1",
                setup: &[(2, 0xffff_ffff_ff00_00ff), (1, 0x0f0f_0f0f)],
                check: (2, 0x0f00_000f),
                flags_in: 0b0010,
                flags_out: 0b0010,
            },
            Case {
                word: 0x6a08_013f, // tst w9, w8 - the Rd=31 form
                label: "tst w9, w8",
                setup: &[(0, 0x1234_5678), (9, 0x8000_0000), (8, 0x8000_0000)],
                check: (0, 0x1234_5678),
                flags_in: 0,
                flags_out: 0b1000,
            },
            Case {
                word: 0xea00_02bf, // tst x21, x0 - the 64-bit form
                label: "tst x21, x0",
                setup: &[(21, 0), (0, 5)],
                check: (21, 0),
                flags_in: 0,
                flags_out: 0b0100,
            },
            Case {
                word: 0x6a5b_7d9f, // tst w12, w27, lsr #31
                label: "tst w12, w27, lsr #31",
                setup: &[(12, 0xffff_ffff), (27, 0x8000_0000)],
                check: (12, 0xffff_ffff),
                flags_in: 0,
                flags_out: 0b0000,
            },
            Case {
                word: 0x6a21_0042, // bics w2, w2, w1
                label: "bics w2, w2, w1",
                setup: &[(2, 0xffff_ffff), (1, 0x0000_00ff)],
                check: (2, 0x0000_0000_ffff_ff00),
                flags_in: 0b0010,
                flags_out: 0b1010,
            },
            Case {
                word: 0x6a01_1042, // ands w2, w2, w1, lsl #4
                label: "ands w2, w2, w1, lsl #4",
                setup: &[(2, 0xffff_ffff), (1, 0x1800_0000)],
                check: (2, 0x8000_0000),
                flags_in: 0,
                flags_out: 0b1010,
            },
            Case {
                word: 0x6a41_1042, // ands w2, w2, w1, lsr #4
                label: "ands w2, w2, w1, lsr #4",
                setup: &[(2, 0xffff_ffff), (1, 0x8)],
                check: (2, 0),
                flags_in: 0,
                flags_out: 0b0110,
            },
            Case {
                word: 0x6a81_1042, // ands w2, w2, w1, asr #4
                label: "ands w2, w2, w1, asr #4",
                setup: &[(2, 0xffff_ffff), (1, 0x8000_0000)],
                check: (2, 0xf800_0000),
                flags_in: 0,
                // N only. Arm's pseudocode: `ASR_C(x, shift)` returns
                // `carry_out = extended_x<shift-1>`, so the carry is bit 3 of 0x8000_0000,
                // which is 0. This row said C=1, the sign bit, and the interpreter said the
                // same thing - the two agreed on the wrong rule because the row was written
                // from the interpreter rather than from the architecture.
                flags_out: 0b1000,
            },
        ];
        for case in cases {
            let mut memory = GuestMemory::new().expect("memory");
            let mut context = context(&mut memory);
            for &(register, value) in case.setup {
                context.registers[register] = value;
            }
            context.flags = case.flags_in;
            let runtime = TranslationRuntime::new(map_of(0x8300, &[case.word, 0xd65f_03c0]));
            runtime
                .call(0x8300, &mut context)
                .expect("the chain returns a result");
            assert_eq!(context.fault, 0, "{}: it ran", case.label);
            assert_eq!(
                context.registers[case.check.0], case.check.1,
                "{}: destination, whole 64 bits",
                case.label
            );
            assert_eq!(
                context.flags & 0xf,
                case.flags_out,
                "{}: N Z C V, translated",
                case.label
            );

            let interpreter = ReferenceInterpreter::compile_at(&case.word.to_le_bytes(), 0x8300)
                .expect("compile");
            let mut interpreted_memory = GuestMemory::new().expect("memory");
            let mut registers = [0u64; 31];
            for &(register, value) in case.setup {
                registers[register] = value;
            }
            let state = interpreter
                .execute_stepwise(
                    &GuestState {
                        registers,
                        sp: interpreted_memory.stack_pointer(),
                        flags: Nzcv {
                            n: case.flags_in & 0b1000 != 0,
                            z: case.flags_in & 0b0100 != 0,
                            c: case.flags_in & 0b0010 != 0,
                            v: case.flags_in & 0b0001 != 0,
                        },
                    },
                    &mut interpreted_memory,
                    1,
                )
                .expect("one step");
            let state = match state {
                ExecutionStop::Returned(state) | ExecutionStop::BudgetExhausted(state) => state,
            };
            assert_eq!(
                state.registers[case.check.0], case.check.1,
                "{}: interpreter destination",
                case.label
            );
            let flags = u64::from(state.flags.n) << 3
                | u64::from(state.flags.z) << 2
                | u64::from(state.flags.c) << 1
                | u64::from(state.flags.v);
            assert_eq!(flags, case.flags_out, "{}: interpreter flags", case.label);
        }
    }

    #[test]
    fn the_bitfield_family_shifts_by_the_width_it_names_at_both_widths() {
        // A rotate and a shift agree whenever the bits rotated out are zero,
        // which is why this family survived a real image: a small size or a low
        // pointer agrees, and only a value with a non-zero top bit disagrees.
        // Every case asserts the whole 64-bit destination, so a W-register
        // write that leaves the upper half alone fails here.
        let cases: &[(u32, u64, u64, &str)] = &[
            (0x531b_7c00, 0x1, 0x0, "lsr w0, w0, #27 of 1"),
            (
                0x531b_7c00,
                0x8000_0000,
                0x10,
                "lsr w0, w0, #27 of the top bit",
            ),
            (
                0x531b_7c00,
                0x5f31_481b,
                0xb,
                "lsr w0, w0, #27 of the de Bruijn product the image faults on",
            ),
            (
                0x531b_7c00,
                0xffff_ffff,
                0x1f,
                "lsr w0, w0, #27 of all ones",
            ),
            (
                0x5300_7c00,
                0x5f31_481b,
                0x5f31_481b,
                "lsr w0, w0, #0 leaves the word alone",
            ),
            (
                0xd35b_fc00,
                0x8000_0000_0000_0000,
                0x10_0000_0000,
                "lsr x0, x0, #27 at 64-bit width",
            ),
            (
                0xd340_fc00,
                0x8000_0000_0000_0000,
                0x8000_0000_0000_0000,
                "lsr x0, x0, #0 leaves the word alone",
            ),
            (0x1380_6c00, 0x1, 0x20, "ror w0, w0, #27 stays a rotate"),
            (
                0x1380_6c00,
                0x5f31_481b,
                0xe629_036b,
                "ror w0, w0, #27 of the de Bruijn product",
            ),
            (
                0x131b_7c00,
                0x8000_0000,
                0xffff_ffff_ffff_fff0,
                "asr w0, w0, #27 of a negative word",
            ),
        ];
        // BFM, the insert form, on both paths. Capstone calls this word
        // `bfxil w0, w0, #0x1b, #5`: `imms` (31) is not below `immr` (27), so it
        // is the BFXIL alias and the field goes to bit 0. Its architectural
        // answer for 0x5f31481b is 0x5f31480b - the source's bits 31:27 are
        // 0b01011, placed at bit 0, with every bit above bit 4 kept - which is
        // also what this test asserted before the insert form was lowered.
        {
            let word = 0x331b_7c00u32; // bfxil w0, w0, #27, #5
            let interpreter =
                ReferenceInterpreter::compile_at(&word.to_le_bytes(), 0x8300).expect("compile");
            let mut memory = GuestMemory::new().expect("memory");
            let mut registers = [0u64; 31];
            registers[0] = 0x5f31_481b;
            let state = interpreter
                .execute_stepwise(
                    &GuestState {
                        registers,
                        sp: memory.stack_pointer(),
                        flags: Nzcv {
                            n: false,
                            z: false,
                            c: false,
                            v: false,
                        },
                    },
                    &mut memory,
                    1,
                )
                .expect("one step");
            let state = match state {
                ExecutionStop::Returned(state) | ExecutionStop::BudgetExhausted(state) => state,
            };
            assert_eq!(
                state.registers[0], 0x5f31_480b,
                "bfxil keeps the bits it does not cover"
            );
            let mut context = context(&mut memory);
            context.registers[0] = 0x5f31_481b;
            let runtime = TranslationRuntime::new(map_of(0x8300, &[word, 0xd65f_03c0]));
            let result = runtime
                .call(0x8300, &mut context)
                .expect("the chain returns a result");
            assert_eq!(
                context.fault, 0,
                "the translator lowers the insert form now"
            );
            assert_eq!(
                result, 0x5f31_480b,
                "and answers what the interpreter answers"
            );
        }
        for &(word, input, expected, label) in cases {
            let mut memory = GuestMemory::new().expect("memory");
            let mut context = context(&mut memory);
            context.registers[0] = input;
            let runtime = TranslationRuntime::new(map_of(0x8300, &[word, 0xd65f_03c0]));
            runtime
                .call(0x8300, &mut context)
                .expect("the chain returns a result");
            assert_eq!(context.fault, 0, "{label}: it ran");
            assert_eq!(context.registers[0], expected, "{label}: translated");

            let interpreter =
                ReferenceInterpreter::compile_at(&word.to_le_bytes(), 0x8300).expect("compile");
            let mut interpreted_memory = GuestMemory::new().expect("memory");
            let mut registers = [0u64; 31];
            registers[0] = input;
            let state = interpreter
                .execute_stepwise(
                    &GuestState {
                        registers,
                        sp: interpreted_memory.stack_pointer(),
                        flags: Nzcv {
                            n: false,
                            z: false,
                            c: false,
                            v: false,
                        },
                    },
                    &mut interpreted_memory,
                    1,
                )
                .expect("one step");
            let state = match state {
                ExecutionStop::Returned(state) | ExecutionStop::BudgetExhausted(state) => state,
            };
            assert_eq!(state.registers[0], expected, "{label}: interpreter");
        }
    }

    #[test]
    fn the_replay_reports_where_the_two_paths_part_company() {
        // The instrument: a body that agrees reports nothing, and a body the
        // interpreter reads differently reports the instruction that differs.
        // Without the second, the first would be a comparison that compares
        // nothing - which is how the first version of this passed.
        let words = [
            0xd280_0020u32, // mov x0, #1
            0xd280_0061,    // mov x1, #3
            0x8b01_0000,    // add x0, x0, x1
            0xd65f_03c0,    // ret
        ];
        let runtime = TranslationRuntime::new(map_of(0x8300, &words));
        let mut memory = GuestMemory::new().expect("memory");
        let make_context = context;
        let mut context = make_context(&mut memory);
        runtime.arm_snapshots();
        runtime
            .call(0x8300, &mut context)
            .expect("the chain returns a result");
        assert_eq!(context.fault, 0, "it ran: {:?}", runtime.refusal());
        let snapshot = runtime.snapshot().expect("the entry was captured");
        assert_eq!(snapshot.pc, 0x8300, "the snapshot is the body's entry");
        assert!(
            runtime.first_divergence(&snapshot, 8).is_none(),
            "the two paths agree on this body: {:?}",
            runtime.first_divergence(&snapshot, 8)
        );

        // The same body with one immediate changed: the paths part at that
        // instruction, and the report says which, where, and with what.
        let mut altered: Vec<u8> = words.iter().flat_map(|word| word.to_le_bytes()).collect();
        altered[4..8].copy_from_slice(&0xd280_00a1u32.to_le_bytes()); // mov x1, #5
        let divergence = runtime
            .first_divergence_against(&snapshot, &altered, 8)
            .expect("a body that differs must report where");
        assert_eq!(divergence.instruction, 1, "the second instruction differs");
        assert_eq!(divergence.pc, 0x8304, "at its own address");
        assert_eq!(
            divergence.word, 0xd280_0061,
            "with the word the guest actually executes there"
        );
        assert_eq!(
            (divergence.translated[1], divergence.interpreted[1]),
            (3, 5),
            "and both states side by side"
        );
    }

    #[test]
    fn the_entry_replay_compares_until_the_first_store_and_reports_what_it_saw() {
        // Three properties in one case, because each is a way this instrument could report
        // agreement it never established: it compares the instructions before a store, it
        // stops *at* the store instead of stepping over it, and it reports a disagreement with
        // both states rather than a count.
        let words = [
            0xd280_0020u32, // mov x0, #1
            0xd280_0061,    // mov x1, #3
            0x8b01_0000,    // add x0, x0, x1
            0xd65f_03c0,    // ret
        ];
        let runtime = TranslationRuntime::new(map_of(0x8400, &words));
        let mut memory = GuestMemory::new().expect("memory");
        let mut guest = context(&mut memory);
        runtime.arm_entry_states(4);
        runtime.call(0x8400, &mut guest).expect("the chain runs");
        let entry = runtime
            .entry_states()
            .first()
            .copied()
            .expect("the entry was recorded");
        assert_eq!(entry.pc, 0x8400, "the entry state is the body's entry");

        let code: Vec<u8> = words.iter().flat_map(|word| word.to_le_bytes()).collect();
        let agree = runtime.divergence_before_store(&entry, &code, &memory, 8);
        assert!(
            agree.divergence.is_none(),
            "the two paths agree on this body: {:?}",
            agree.divergence
        );
        assert_eq!(agree.store_at, None, "and nothing in it stores");
        assert!(
            agree.compared >= 3,
            "it compared the body's instructions, not zero of them: {}",
            agree.compared
        );

        // A store as the first instruction: the walk stops before it and says where. Zero
        // compared is the answer, and the caller has to read it as "nothing was compared",
        // which is why it is a separate field from a disagreement.
        let store_words = [0xf900_0020u32]; // str x0, [x1]
        let store_runtime = TranslationRuntime::new(map_of(0x8500, &store_words));
        let at_store = EntryState {
            pc: 0x8500,
            registers: entry.registers,
            sp: entry.sp,
            flags: entry.flags,
        };
        let store_code: Vec<u8> = store_words
            .iter()
            .flat_map(|word| word.to_le_bytes())
            .collect();
        let stopped = store_runtime.divergence_before_store(&at_store, &store_code, &memory, 8);
        assert_eq!(stopped.store_at, Some(0x8500), "the store is named");
        assert_eq!(stopped.compared, 0, "and nothing before it was compared");

        // The same body with one immediate changed: the report names the instruction, the
        // address and both states, which is the shape a caller needs to say what went wrong.
        let mut altered: Vec<u8> = words.iter().flat_map(|word| word.to_le_bytes()).collect();
        altered[4..8].copy_from_slice(&0xd280_00a1u32.to_le_bytes()); // mov x1, #5
        let diverged = runtime.divergence_before_store(&entry, &altered, &memory, 8);
        let divergence = diverged
            .divergence
            .expect("a body that differs must report where");
        assert_eq!(divergence.instruction, 1, "the second instruction differs");
        assert_eq!(divergence.pc, 0x8404, "at its own address");
        assert_eq!(
            (divergence.translated[1], divergence.interpreted[1]),
            (3, 5),
            "with both states side by side"
        );
    }

    #[test]
    fn a_narrowed_snapshot_range_keeps_only_the_entries_inside_it_and_counts_them() {
        // The instrument a located body needs: a snapshot copies the address space, so arming
        // it for a run is a copy per body. Narrowed to one address, it keeps that entry and
        // nothing else - and counts what it kept, because a range that matched nothing and a
        // range whose body agreed are otherwise the same silence.
        let words = [
            0xd280_0020u32, // mov x0, #1
            0xd61f_0020,    // br x1
        ];
        let mut map = CodeMap::new();
        map.insert(
            0x8700,
            words.iter().flat_map(|word| word.to_le_bytes()).collect(),
        )
        .expect("the caller");
        map.insert(
            0x8710,
            [0xd280_00e0u32, 0xd65f_03c0]
                .iter()
                .flat_map(|word| word.to_le_bytes())
                .collect(),
        )
        .expect("the callee");
        let runtime = TranslationRuntime::new(map);
        let mut memory = GuestMemory::new().expect("memory");
        let mut guest = context(&mut memory);
        guest.registers[1] = 0x8710;
        guest.registers[30] = crate::HOST_FRAME;

        runtime.arm_snapshots_in(0x8710, 0x8720);
        runtime.call(0x8700, &mut guest).expect("the chain runs");
        let snapshot = runtime.snapshot().expect("the in-range entry was kept");
        assert_eq!(snapshot.pc, 0x8710, "and it is the entry inside the range");
        assert_eq!(runtime.snapshots_taken(), 1, "one entry matched");

        // A range that no entry falls in keeps nothing, and says so with a zero rather than
        // with a silence that reads like agreement.
        runtime.arm_snapshots_in(0x9000, 0x9010);
        runtime.call(0x8700, &mut guest).expect("the chain runs");
        assert!(runtime.snapshot().is_none(), "nothing was in range");
        assert_eq!(runtime.snapshots_taken(), 0, "and the count says so");
    }

    #[test]
    fn the_body_comparison_sees_a_store_and_reports_both_sides_bytes() {
        // The half `divergence_before_store` cannot reach: a body that writes memory. Both
        // paths run on their own copy, so the store is compared instead of ending the walk,
        // and the report carries the byte each side wrote rather than a count.
        let words = [
            0xf900_0020u32, // str x0, [x1]
            0xd65f_03c0,    // ret
        ];
        let runtime = TranslationRuntime::new(map_of(0x8600, &words));
        let mut memory = GuestMemory::new().expect("memory");
        memory.map_region(0x9000, vec![0u8; 16]).expect("region");
        let mut guest = context(&mut memory);
        guest.registers[0] = 0x42;
        guest.registers[1] = 0x9000;
        guest.registers[30] = crate::HOST_FRAME;
        runtime.arm_entry_states(4);
        runtime.call(0x8600, &mut guest).expect("the chain runs");
        let entry = runtime
            .entry_states()
            .first()
            .copied()
            .expect("the entry was recorded");

        let code: Vec<u8> = words.iter().flat_map(|word| word.to_le_bytes()).collect();
        let agree = runtime.compare_body(&entry, &code, &memory, 8);
        assert!(
            agree.divergence.is_none(),
            "the two paths agree here: {:?}",
            agree.divergence
        );
        assert_eq!(agree.memory, None, "and they wrote the same byte");
        assert!(agree.compared >= 1, "the store itself was compared");

        // The same body with the store's source register changed: both paths write, and the
        // bytes they wrote differ. The report names the address and both values.
        let mut altered: Vec<u8> = words.iter().flat_map(|word| word.to_le_bytes()).collect();
        // `str x2, [x1]`: Rt is the low five bits and Rn the next five, so the source
        // register is in the low bits - 0xf900_0040 would be `str x0, [x2]` and would store
        // through a register holding a value rather than an address.
        altered[0..4].copy_from_slice(&0xf900_0022u32.to_le_bytes());
        let mut altered_entry = entry;
        altered_entry.registers[2] = 0x43;
        let differed = runtime.compare_body(&altered_entry, &altered, &memory, 8);
        assert_eq!(
            differed.memory,
            Some((0x9000, 0x42, 0x43)),
            "the first differing byte, with both sides (compared {}, stopped {:?}, divergence {})",
            differed.compared,
            differed.stopped_at,
            differed.divergence.is_some()
        );
    }

    #[test]
    fn a_sign_extending_load_leaves_the_loaded_value_not_the_address() {
        // The shape that would produce a wild branch: a load whose destination
        // ends up holding the address it computed instead of the value at that
        // address. Each of these asserts the whole destination register, so a
        // sign-extended value and the address cannot be confused.
        let mut memory = GuestMemory::new().expect("memory");
        // At 0x8100: -2 as a halfword, then -3 as a word, then -4 as a byte.
        // One word of -3 at the base: the halfword and the byte read from it
        // are -3 as well, so every width reads the same value at the same
        // address and only the extension differs.
        let mut bytes = vec![0u8; 64];
        bytes[0..4].copy_from_slice(&(-3i32).to_le_bytes());
        memory.map_region(0x8100, bytes).expect("data");
        let runtime = TranslationRuntime::new(map_of(
            0x8200,
            &[
                0x78e2_c820u32, // ldrsh w0, [x1, w2, sxtw]
                0x78a2_c823,    // ldrsh x3, [x1, w2, sxtw]
                0xb8a2_c824,    // ldrsw x4, [x1, w2, sxtw]
                0x38e2_c825,    // ldrsb w5, [x1, w2, sxtw]
                0x3862_c826,    // ldrb w6, [x1, w2, sxtw]
                0xd65f_03c0,    // ret
            ],
        ));
        let make_context = context;
        let mut context = make_context(&mut memory);
        context.registers[1] = 0x8100;
        context.registers[2] = 0;
        runtime
            .call(0x8200, &mut context)
            .expect("the chain returns a result");
        assert_eq!(context.fault, 0, "it ran: {:?}", runtime.refusal());
        assert_eq!(
            context.registers[0], 0xffff_fffd,
            "ldrsh w: sign-extended within 32 bits, not the address"
        );
        assert_eq!(
            context.registers[3],
            (-3i64) as u64,
            "ldrsh x: the same halfword extended to 64 bits"
        );
        assert_eq!(
            context.registers[4],
            (-3i64) as u64,
            "ldrsw x: the sign-extended word -3"
        );
        assert_eq!(
            context.registers[5], 0xffff_fffd,
            "ldrsb w: the sign-extended byte -3, in 32 bits"
        );
        assert_eq!(
            context.registers[6], 0xfd,
            "ldrb w: the same byte, zero-extended"
        );
    }

    #[test]
    fn a_store_exclusive_reports_whether_the_monitor_was_held() {
        // A store-exclusive that reports success without the monitor is the same
        // class of silent wrong as a compare and swap that loses the observed
        // value: every lock the guest builds on it would be broken. Three cases
        // per width: the monitor taken by this thread, never taken, and cleared
        // by an intervening store.
        let run = |words: &[u32], wide: bool, in_memory: u64| {
            let mut memory = GuestMemory::new().expect("memory");
            memory.map_region(0x8000, vec![0u8; 16]).expect("scratch");
            let width = if wide { 8 } else { 4 };
            memory
                .write_width(0x8000, width, in_memory)
                .expect("the word");
            let runtime = TranslationRuntime::new(map_of(0x8100, words));
            let make_context = context;
            let mut context = make_context(&mut memory);
            context.registers[1] = 0xfeed;
            context.registers[2] = 0x8000;
            context.registers[3] = 0xbeef;
            runtime
                .call(0x8100, &mut context)
                .expect("the chain returns a result");
            assert_eq!(context.fault, 0, "it ran: {:?}", runtime.refusal());
            (
                context.registers[0],
                memory.read_width(0x8000, width).expect("the word"),
            )
        };

        for (load, store, wide, desired) in [
            (0x885f_7c41u32, 0x8800_7c43u32, false, 0xbeefu64),
            (0xc85f_7c41, 0xc800_7c43, true, 0xbeef),
        ] {
            let label = if wide { "64-bit" } else { "32-bit" };
            // Held: the load takes the monitor, the store lands and reports 0.
            assert_eq!(
                run(&[load, store, 0xd65f_03c0], wide, 0x1122),
                (0, desired),
                "{label}: the monitor was held, so the store lands and reports success"
            );
            // Never taken: the store reports 1 and writes nothing.
            assert_eq!(
                run(&[store, 0xd65f_03c0], wide, 0x1122),
                (1, 0x1122),
                "{label}: no monitor, so the store reports failure and writes nothing"
            );
            // Cleared by an intervening store: the monitor is gone.
            assert_eq!(
                run(&[load, 0xf900_0043, store, 0xd65f_03c0], wide, 0x1122),
                (1, 0xbeef),
                "{label}: an intervening store clears the monitor, so the store fails"
            );
        }
    }

    #[test]
    fn the_acquire_compare_and_swap_runs_like_the_plain_one() {
        // The image's word at 0x26c5dc: `casa w0, w1, [x2]`, the acquire form
        // inside `__aarch64_cas4_acq`. The ordering is a hint at one thread, so
        // the compare and swap is the same work, and the decoder used to refuse
        // every `L`-set form.
        let mut memory = GuestMemory::new().expect("memory");
        memory.map_region(0x8000, vec![0u8; 16]).expect("scratch");
        memory
            .write_width(0x8000, 4, 0x1122_3344)
            .expect("the word");
        let runtime = TranslationRuntime::new(map_of(0x7e00, &[0x88e0_7c41, 0xd65f_03c0]));
        let make_context = context;
        let mut context = make_context(&mut memory);
        context.registers[0] = 0x1122_3344;
        context.registers[1] = 0xdead_beef;
        context.registers[2] = 0x8000;
        runtime
            .call(0x7e00, &mut context)
            .expect("the chain returns a result");
        assert_eq!(context.fault, 0, "it ran: {:?}", runtime.refusal());
        assert_eq!(
            memory.read_width(0x8000, 4).expect("the word"),
            0xdead_beef,
            "a match stored the new value"
        );
        assert_eq!(
            context.registers[0], 0x1122_3344,
            "and the compare register kept the value it compared"
        );
    }

    #[test]
    fn a_compare_and_swap_reports_the_observed_word_in_the_compare_register() {
        // Both paths at both widths. A match stores `Rt` and leaves `Rs`; a
        // mismatch leaves memory byte-identical and puts the observed word in
        // `Rs`, which is how a retry loop learns what it lost to.
        let run = |word: u32, wide: bool, compared: u64, desired: u64, in_memory: u64| {
            let mut memory = GuestMemory::new().expect("memory");
            memory.map_region(0x8000, vec![0u8; 16]).expect("scratch");
            let width = if wide { 8 } else { 4 };
            memory
                .write_width(0x8000, width, in_memory)
                .expect("the word");
            let runtime = TranslationRuntime::new(map_of(0x7f00, &[word, 0xd65f_03c0]));
            let make_context = context;
            let mut context = make_context(&mut memory);
            context.registers[0] = compared;
            context.registers[1] = desired;
            context.registers[2] = 0x8000;
            runtime
                .call(0x7f00, &mut context)
                .expect("the chain returns a result");
            assert_eq!(context.fault, 0, "it ran: {:?}", runtime.refusal());
            (
                context.registers[0],
                context.registers[1],
                memory.read_width(0x8000, width).expect("the word"),
            )
        };

        // 64-bit, match: the store lands and neither register changes.
        let (rs, rt, memory) = run(0xc8a0_7c41, true, 0x1122, 0xdead, 0x1122);
        assert_eq!(
            (rs, rt, memory),
            (0x1122, 0xdead, 0xdead),
            "cas x0, x1, [x2], match"
        );
        // 64-bit, mismatch: memory unchanged, the observed word in Rs.
        let (rs, rt, memory) = run(0xc8a0_7c41, true, 0x1122, 0xdead, 0x3344);
        assert_eq!(
            (rs, rt, memory),
            (0x3344, 0xdead, 0x3344),
            "cas x0, x1, [x2], mismatch"
        );
        // 64-bit, differing in one byte only: a comparison done at 32 bits would
        // call this a match and store.
        let (rs, _, memory) = run(
            0xc8a0_7c41,
            true,
            0x1122_3344_5566_7788,
            0xdead,
            0x1122_3344_5566_7789,
        );
        assert_eq!(
            (rs, memory),
            (0x1122_3344_5566_7789, 0x1122_3344_5566_7789),
            "one byte apart is a mismatch"
        );
        // 32-bit, match: the upper half of the compare register is not part of
        // the comparison, which a 64-bit compare would get wrong.
        let (rs, rt, memory) = run(
            0x88a0_7c41,
            false,
            0xffff_ffff_1122_3344,
            0xdead_beef,
            0x1122_3344,
        );
        assert_eq!(
            (rs, rt, memory),
            (0xffff_ffff_1122_3344, 0xdead_beef, 0xdead_beef),
            "cas w0, w1, [x2], match at 32 bits"
        );
        // 32-bit, mismatch.
        let (rs, _, memory) = run(0x88a0_7c41, false, 0x1122_3344, 0xdead_beef, 0x1122_3345);
        assert_eq!(
            (rs, memory),
            (0x1122_3345, 0x1122_3345),
            "cas w0, w1, [x2], mismatch at 32 bits"
        );
    }

    #[test]
    fn orn_inverts_its_second_source_after_the_shift() {
        // The image's word at 0x224a84 is `mvn x11, x9` - ORN with the zero
        // register - and the shifted form is the one that catches an inversion
        // applied before the shift rather than after it.
        let runtime = TranslationRuntime::new(map_of(
            0x7d00,
            &[
                0xd280_01e9u32, // mov x9, #0xf
                0xaa29_03eb,    // mvn x11, x9
                0xaa29_13ec,    // mvn x12, x9, lsl #4
                0xd65f_03c0,    // ret
            ],
        ));
        let mut memory = GuestMemory::new().expect("memory");
        let make_context = context;
        let mut context = make_context(&mut memory);
        runtime
            .call(0x7d00, &mut context)
            .expect("the chain returns a result");
        assert_eq!(context.fault, 0, "it ran: {:?}", runtime.refusal());
        assert_eq!(
            context.registers[11], !0x0fu64,
            "the second source inverted: mvn x11, x9"
        );
        assert_eq!(
            context.registers[12], !0xf0u64,
            "shifted first, then inverted: mvn x12, x9, lsl #4"
        );
    }

    #[test]
    fn movi_builds_the_pattern_the_encoding_names() {
        // The image's word at the vector wall: `movi v0.2d, #0`, the zeroing
        // move every Rust binary opens a vector with. The other two are the two
        // halves of the cmode table that are easiest to get wrong: the
        // bit-to-byte expansion, and the byte that repeats through the register.
        let runtime = TranslationRuntime::new(map_of(
            0x7c00,
            &[
                0x6f00_e400u32, // movi v0.2d, #0
                0x6f02_e741,    // movi v1.2d, #0x00ff00ff00ff00ff
                0x4f02_e742,    // movi v2.16b, #0x5a
                0xd65f_03c0,    // ret
            ],
        ));
        let mut memory = GuestMemory::new().expect("memory");
        let make_context = context;
        let mut context = make_context(&mut memory);
        runtime
            .call(0x7c00, &mut context)
            .expect("the chain returns a result");
        assert_eq!(context.fault, 0, "it ran: {:?}", runtime.refusal());
        assert_eq!(memory.vector_register(0), [0u8; 16], "the zeroing move");
        // 0x5a has bits 1, 3, 4 and 6 set, and each becomes a byte of 0xff.
        let bit_to_byte = [
            0x00, 0xff, 0x00, 0xff, 0xff, 0x00, 0xff, 0x00, 0x00, 0xff, 0x00, 0xff, 0xff, 0x00,
            0xff, 0x00,
        ];
        assert_eq!(
            memory.vector_register(1),
            bit_to_byte,
            "the bit-to-byte expansion, both halves"
        );
        assert_eq!(
            memory.vector_register(2),
            [
                0x5a5a_5a5a_5a5a_5a5au64.to_le_bytes(),
                0x5a5a_5a5a_5a5a_5a5au64.to_le_bytes()
            ]
            .concat()
            .as_slice(),
            "the byte repeated through the register"
        );
    }

    #[test]
    fn a_register_offset_load_extends_the_index_by_its_own_option() {
        // `ldrsh w20, [x0, w19, sxtw #1]` is the image's word at 0x25dfb8. The
        // index register is read as a 32-bit value and sign-extended, then
        // scaled by the access size: with the upper half of x19 set, a lowering
        // that shifted the whole register instead of its low word would compute
        // an address megabytes away.
        let word = |size: u32, opc: u32, rm: u32, option: u32, scale: u32, rn: u32, rt: u32| {
            0x3820_0800u32
                | (size << 30)
                | (opc << 22)
                | (rm << 16)
                | (option << 13)
                | (scale << 12)
                | (rn << 5)
                | rt
        };
        // The image's own encoding, for the record.
        assert_eq!(word(1, 3, 19, 6, 1, 0, 20), 0x78f3_d814);

        let mut memory = GuestMemory::new().expect("memory");
        let data: Vec<u8> = (0..32u16).map(|index| index as u8).collect();
        memory.map_region(0x8000, data).expect("data");
        let runtime = TranslationRuntime::new(map_of(
            0x7b00,
            &[
                word(1, 3, 19, 6, 1, 0, 20), // ldrsh w20, [x0, w19, sxtw #1]
                0xd65f_03c0,                 // ret
            ],
        ));
        let make_context = context;
        let mut context = make_context(&mut memory);
        context.registers[0] = 0x8000;
        // The upper half is set and must not reach the address: sxtw takes the
        // low word, which is 2, and the scale makes that four bytes.
        context.registers[19] = 0xffff_ffff_0000_0002;
        runtime
            .call(0x7b00, &mut context)
            .expect("the chain returns a result");
        assert_eq!(context.fault, 0, "it ran: {:?}", runtime.refusal());
        assert_eq!(
            context.registers[20] & 0xffff,
            0x0504,
            "the halfword at 0x8004: the low word of x19, scaled by two"
        );
    }

    #[test]
    fn ands_against_a_bitmask_sets_the_flags_and_its_alias_is_tst() {
        // The image's own word at 0x2618f0: `tst x0, #4`, the only occurrence in
        // the binary, inside `__libc_sigaction`. The mask expansion is shared with
        // AND, ORR and EOR immediates; this form differs in what it writes and in
        // what 31 means.
        let words = [
            0xd280_0020u32, // mov x0, #1
            0xf27e_001f,    // tst x0, #4, which the mask does not share
            0xd65f_03c0,    // ret
        ];
        let runtime = TranslationRuntime::new(map_of(0x7a00, &words));
        let mut memory = GuestMemory::new().expect("memory");
        let make_context = context;
        let mut context = make_context(&mut memory);
        runtime
            .call(0x7a00, &mut context)
            .expect("the chain returns a result");
        assert_eq!(context.fault, 0, "it ran: {:?}", runtime.refusal());
        assert_eq!(
            context.flags & 0x4,
            0x4,
            "the zero flag is set: the AND of 1 and 4 is zero"
        );
        assert_eq!(context.flags & 0x8, 0, "and the sign flag is clear");

        // The same word with a mask that does share the bit, and a mask with a
        // hole and a rotation: 0xf27e001f is #4, and #0xffff_ffff_0000_0001 is
        // the wrapping run, which is where a bitmask expansion usually goes
        // wrong.
        for (mask, value, zero) in [
            (0xf240_001fu32, 1u64, false), // tst x0, #1 with x0 = 1: shared
            (0xf27e_001f, 4, false),       // tst x0, #4 with x0 = 4: shared
            (0xf27e_001f, 1, true),        // tst x0, #4 with x0 = 1: no shared bit
        ] {
            let runtime = TranslationRuntime::new(map_of(
                0x7a20,
                &[
                    0xd280_0020u32 | ((value as u32) << 5), // mov x0, #value
                    mask,
                    0xd65f_03c0,
                ],
            ));
            let mut memory = GuestMemory::new().expect("memory");
            let mut context = make_context(&mut memory);
            runtime
                .call(0x7a20, &mut context)
                .expect("the chain returns a result");
            assert_eq!(context.fault, 0, "it ran: {:?}", runtime.refusal());
            assert_eq!(
                context.flags & 0x4 == 0x4,
                zero,
                "the zero flag for mask {mask:#x} against {value}"
            );
        }
    }

    #[test]
    fn a_test_bit_branch_to_a_body_the_unit_did_not_carry_dispatches_when_taken() {
        // Seventeen `tbnz` sites, each naming its own body, with the closure
        // bound at sixteen: the last two targets are not carried, and the
        // seventeenth is the one taken. Without the dispatch the fixup has no
        // label and the whole unit fails, which is what the image hit.
        let bodies = 17usize;
        let mut map = CodeMap::new();
        let entry = 0x35000u64;
        let mut words: Vec<u32> = Vec::new();
        for index in 0..bodies {
            let target = 0x35200 + (index as u64) * 8;
            let displacement = (target - (entry + (index as u64) * 4)) / 4;
            words.push(0x3700_0000 | ((index as u32) << 19) | ((displacement as u32) << 5));
        }
        words.push(0xd280_0c60); // mov x0, #99, the fall-through
        words.push(0xd65f_03c0); // ret
        map.insert(
            entry,
            words.iter().flat_map(|word| word.to_le_bytes()).collect(),
        )
        .expect("the entry");
        for index in 0..bodies {
            map.insert(
                0x35200 + (index as u64) * 8,
                [
                    0xd280_0000u32 | (((index as u32) + 1) << 5), // mov x0, #index+1
                    0xd65f_03c0,                                  // ret
                ]
                .iter()
                .flat_map(|word| word.to_le_bytes())
                .collect(),
            )
            .expect("a target");
        }

        // Taken: bit 16 is set, so only the seventeenth branch is taken.
        let runtime = TranslationRuntime::new(map.clone());
        let mut memory = GuestMemory::new().expect("memory");
        let make_context = context;
        let mut context = make_context(&mut memory);
        context.registers[0] = 1 << 16;
        runtime
            .call(entry, &mut context)
            .expect("the chain returns a result");
        assert_eq!(
            context.fault,
            0,
            "the taken branch dispatched: {:?}",
            runtime.refusal()
        );
        assert_eq!(context.registers[0], 17, "and the seventeenth body ran");

        // Not taken: the same branch with the bit clear falls through.
        let runtime = TranslationRuntime::new(map);
        let mut memory = GuestMemory::new().expect("memory");
        let mut context = make_context(&mut memory);
        context.registers[0] = 0;
        runtime
            .call(entry, &mut context)
            .expect("the chain returns a result");
        assert_eq!(
            context.fault,
            0,
            "the untaken branch fell through: {:?}",
            runtime.refusal()
        );
        assert_eq!(context.registers[0], 99, "and the fall-through stood");
    }

    #[test]
    fn straight_line_code_continues_at_the_next_body_when_the_map_has_one() {
        // A body may end without a branch, and a map may cut it wherever it
        // needs to. When the next address is a body, the chain continues there
        // instead of faulting; when it is not, `falling_off_the_end_of_a_body_
        // reports_the_site_it_ran_off` pins the fault it still is.
        let mut map = CodeMap::new();
        map.insert(
            0x7800,
            [0xd280_0020u32] // mov x0, #1, and no branch
                .iter()
                .flat_map(|word| word.to_le_bytes())
                .collect(),
        )
        .expect("the first body");
        map.insert(
            0x7804,
            [
                0xd280_0040u32, // mov x0, #2
                0xd65f_03c0,    // ret
            ]
            .iter()
            .flat_map(|word| word.to_le_bytes())
            .collect(),
        )
        .expect("the second body");
        let runtime = TranslationRuntime::new(map);
        let mut memory = GuestMemory::new().expect("memory");
        let make_context = context;
        let mut context = make_context(&mut memory);
        runtime
            .call(0x7800, &mut context)
            .expect("the chain returns a result");
        assert_eq!(
            context.fault,
            0,
            "the chain continued into the next body: {:?}",
            runtime.refusal()
        );
        assert_eq!(
            context.registers[0], 2,
            "and the second body's write is the one that stood"
        );
    }

    #[test]
    fn a_post_index_pair_access_against_a_register_base_uses_the_base_itself() {
        // The post-index writeback used to be emitted before the accesses, so a
        // post-index access read from base plus offset instead of base. A base of
        // SP hid that, because the writeback was declined there; a general-purpose
        // base is what shows it.
        let markers: Vec<u8> = (0..64u16).map(|index| (0x40 + index) as u8).collect();
        let word = |bytes: &[u8], at: usize| {
            u64::from_le_bytes(bytes[at..at + 8].try_into().expect("eight bytes"))
        };

        // Load: `ldp q0, q1, [x1], #32` then store the pair where x2 points, so
        // the bytes say which address the load used.
        let mut memory = GuestMemory::new().expect("memory");
        memory.map_region(0x8000, markers.clone()).expect("source");
        memory.map_zeroed(0x8100, 64).expect("destination");
        let runtime = TranslationRuntime::new(map_of(
            0x7600,
            &[
                0xacc1_0420u32, // ldp q0, q1, [x1], #32
                0xad00_0440,    // stp q0, q1, [x2], so the bytes say what was read
                0xd65f_03c0,    // ret
            ],
        ));
        let make_context = context;
        let mut context = make_context(&mut memory);
        context.registers[1] = 0x8000;
        context.registers[2] = 0x8100;
        runtime
            .call(0x7600, &mut context)
            .expect("the chain returns a result");
        assert_eq!(context.fault, 0, "it ran: {:?}", runtime.refusal());
        assert_eq!(context.registers[1], 0x8020, "the load moved its base once");
        for at in 0..4usize {
            assert_eq!(
                memory
                    .read_width(0x8100 + at as u64 * 8, 8)
                    .expect("stored"),
                word(&markers, at * 8),
                "the load read the element at the base, word {at}"
            );
        }

        // Store: `ldp q0, q1, [x0]` then `stp q0, q1, [x1], #32`, so the bytes at
        // the destination say the store used the base and the base moved after.
        let mut memory = GuestMemory::new().expect("memory");
        memory.map_region(0x8000, markers.clone()).expect("source");
        memory.map_zeroed(0x8100, 64).expect("destination");
        let runtime = TranslationRuntime::new(map_of(
            0x7620,
            &[
                0xad40_0400u32, // ldp q0, q1, [x0]
                0xac81_0420,    // stp q0, q1, [x1], #32
                0xd65f_03c0,    // ret
            ],
        ));
        let mut context = make_context(&mut memory);
        context.registers[0] = 0x8000;
        context.registers[1] = 0x8100;
        runtime
            .call(0x7620, &mut context)
            .expect("the chain returns a result");
        assert_eq!(context.fault, 0, "it ran: {:?}", runtime.refusal());
        assert_eq!(
            context.registers[1], 0x8120,
            "the store moved its base once"
        );
        for at in 0..4usize {
            assert_eq!(
                memory
                    .read_width(0x8100 + at as u64 * 8, 8)
                    .expect("stored"),
                word(&markers, at * 8),
                "the store wrote the element at its own address, word {at}"
            );
        }
    }

    #[test]
    fn a_vector_pair_whose_base_is_the_stack_pointer_moves_it() {
        // `ldp q0, q1, [sp], #32` and `stp q0, q0, [sp, #-32]!` are ordinary
        // instructions, and both move SP. The lowering used to decline the
        // writeback when the base was SP, which runs plausible code with a wrong
        // register; the writeback now goes through the stack-pointer path.
        let runtime = TranslationRuntime::new(map_of(
            0x7500,
            &[
                0xacc1_07e0u32, // ldp q0, q1, [sp], #32
                0xd65f_03c0,    // ret
            ],
        ));
        let mut memory = GuestMemory::new().expect("memory");
        let make_context = context;
        let mut context = make_context(&mut memory);
        context.sp -= 256;
        let entry = context.sp;
        runtime
            .call(0x7500, &mut context)
            .expect("the chain returns a result");
        assert_eq!(context.fault, 0, "it ran: {:?}", runtime.refusal());
        assert_eq!(context.sp, entry + 32, "the post-index load moved SP up");

        let runtime = TranslationRuntime::new(map_of(
            0x7510,
            &[
                0xadbf_03e0u32, // stp q0, q0, [sp, #-32]!
                0xd65f_03c0,    // ret
            ],
        ));
        let mut memory = GuestMemory::new().expect("memory");
        let mut context = make_context(&mut memory);
        context.sp -= 256;
        let entry = context.sp;
        runtime
            .call(0x7510, &mut context)
            .expect("the chain returns a result");
        assert_eq!(context.fault, 0, "it ran: {:?}", runtime.refusal());
        assert_eq!(context.sp, entry - 32, "the pre-index store moved SP down");
    }

    #[test]
    fn the_exception_names_the_instruction_that_trapped_not_just_its_immediate() {
        // Two `svc #0` sites in one body, and the second one runs. The immediate
        // is the same at both, which is exactly why a host could not tell them
        // apart before: the image has many `svc #0` sites and the immediate was
        // the only thing it could match on.
        let words = [
            0x1400_0002u32, // 0x7400: b 0x7408, over the first site
            0xd400_0001,    // 0x7404: svc #0, which this body does not reach
            0xd400_0001,    // 0x7408: svc #0, the one that traps
            0xd65f_03c0,    // 0x740c: ret
        ];
        let runtime = TranslationRuntime::new(map_of(0x7400, &words));
        let mut memory = GuestMemory::new().expect("memory");
        let make_context = context;
        let mut context = make_context(&mut memory);
        runtime
            .call(0x7400, &mut context)
            .expect_err("this run faults");
        assert_eq!(context.fault, EXCEPTION_FAULT, "the call was surfaced");
        assert_eq!(context.exception, 0, "and so was its immediate");
        assert_eq!(
            context.exception_pc, 0x7408,
            "the pc is the second site, not the first, and not the one that did not run"
        );
    }

    #[test]
    fn the_register_ring_records_each_write_to_the_watched_register_in_order() {
        // Two writes to x19, then a return. The ring answers the question a
        // frame dump cannot: which instruction left this value in the register.
        let words = [
            0xd280_0033u32, // 0x7300: mov x19, #1
            0xd280_0053,    // 0x7304: mov x19, #2
            0xd65f_03c0,    // 0x7308: ret
        ];
        let mut memory = GuestMemory::new().expect("memory");
        let make_context = context;
        let mut context = make_context(&mut memory);
        let mut runtime = TranslationRuntime::new(map_of(0x7300, &words));
        runtime.watch_register(Some(19));
        runtime
            .call(0x7300, &mut context)
            .expect("the chain returns a result");
        assert_eq!(context.fault, 0, "it ran: {:?}", runtime.refusal());
        assert_eq!(context.registers[19], 2, "the last write stands");
        assert_eq!(
            memory.register_history(),
            vec![(0x7300, 1), (0x7304, 2)],
            "both writes, oldest first, with the instruction that made each"
        );

        // A watch on one register says nothing about any other.
        let mut memory = GuestMemory::new().expect("memory");
        let mut context = make_context(&mut memory);
        let mut runtime = TranslationRuntime::new(map_of(
            0x7310,
            &[0xd280_0054u32, 0xd65f_03c0], // mov x20, #2 ; ret
        ));
        runtime.watch_register(Some(19));
        runtime
            .call(0x7310, &mut context)
            .expect("the chain returns a result");
        assert_eq!(context.fault, 0, "it ran: {:?}", runtime.refusal());
        assert_eq!(context.registers[20], 2, "x20 took the value");
        assert!(
            memory.register_history().is_empty(),
            "and the watch on x19 stayed empty: {:x?}",
            memory.register_history()
        );

        // No watch, no record: the default emits nothing at all.
        let mut memory = GuestMemory::new().expect("memory");
        let mut context = make_context(&mut memory);
        let runtime = TranslationRuntime::new(map_of(0x7320, &words));
        runtime
            .call(0x7320, &mut context)
            .expect("the chain returns a result");
        assert_eq!(context.fault, 0, "it ran: {:?}", runtime.refusal());
        assert_eq!(context.registers[19], 2, "the write happened");
        assert!(
            memory.register_history().is_empty(),
            "and nothing was recorded: {:x?}",
            memory.register_history()
        );
    }

    #[test]
    fn two_pair_stores_in_a_callee_land_at_their_own_addresses() {
        let mut map = CodeMap::new();
        map.insert(
            0x9700,
            [
                0xd101_03ffu32, // sub sp, sp, #64
                0x9400_000f,    // bl 0x9740
                0x9101_03ff,    // add sp, sp, #64
                0xaa13_03e0,    // mov x0, x19
                0xaa14_03e1,    // mov x1, x20
                0xaa15_03e2,    // mov x2, x21
                0xaa16_03e3,    // mov x3, x22
                0x9280_001e,    // movn x30, #0 (the host frame)
                0xd65f_03c0,    // ret
            ]
            .iter()
            .flat_map(|word| word.to_le_bytes())
            .collect(),
        )
        .expect("the caller");
        map.insert(
            0x9740,
            [
                0xa901_53f3u32, // stp x19, x20, [sp, #16]
                0xa902_53f3,    // stp x19, x20, [sp, #32]
                0xd295_5553,    // mov x19, #0xaaaa
                0xd297_7774,    // mov x20, #0xbbbb
                0xa941_53f3,    // ldp x19, x20, [sp, #16]
                0xa942_5bf5,    // ldp x21, x22, [sp, #32]
                0xd65f_03c0,    // ret
            ]
            .iter()
            .flat_map(|word| word.to_le_bytes())
            .collect(),
        )
        .expect("the callee");

        let runtime = TranslationRuntime::new(map);
        let mut memory = GuestMemory::new().expect("memory");
        let make_context = context;
        let mut context = make_context(&mut memory);
        context.sp -= 512;
        let frame = context.sp - 64;
        let entry = context.sp;
        context.registers[19] = 0x1111_1111_1111_1111;
        context.registers[20] = 0x2222_2222_2222_2222;
        runtime
            .call(0x9700, &mut context)
            .expect("the chain returns a result");
        assert_eq!(context.fault, 0, "it ran: {:?}", runtime.refusal());
        let dump: Vec<String> = (0..9)
            .map(|i| {
                format!(
                    "+{}={:#x}",
                    i * 8,
                    memory.read_width(frame + i * 8, 8).unwrap_or(0)
                )
            })
            .collect();
        assert_eq!(
            memory.read_width(frame + 16, 8).expect("the first slot"),
            0x1111_1111_1111_1111,
            "the first store's first register, at its own address; frame {:#x}: {}",
            frame,
            dump.join(" ")
        );
        assert_eq!(
            memory.read_width(frame + 24, 8).expect("the first slot"),
            0x2222_2222_2222_2222,
            "the first store's second register"
        );
        assert_eq!(
            memory.read_width(frame + 32, 8).expect("the second slot"),
            0x1111_1111_1111_1111,
            "the second store's first register"
        );
        assert_eq!(
            memory.read_width(frame + 40, 8).expect("the second slot"),
            0x2222_2222_2222_2222,
            "and the second store's second register"
        );
        assert_eq!(context.registers[0], 0x1111_1111_1111_1111, "x19 restored");
        assert_eq!(context.registers[1], 0x2222_2222_2222_2222, "x20 restored");
        assert_eq!(context.registers[2], 0x1111_1111_1111_1111, "x21 from #32");
        assert_eq!(context.registers[3], 0x2222_2222_2222_2222, "x22 from #32");

        // A carried body that ran with the unit's entry SP instead of the
        // caller's would put every frame-relative access it makes at the wrong
        // address, so the ring is asked directly which SP it used. Every access
        // in the callee is frame-relative and none of them moves SP.
        let history = memory.stack_pointer_history();
        let callee: Vec<(u64, u64)> = history
            .iter()
            .copied()
            .filter(|(pc, _)| (0x9740..0x9770).contains(pc))
            .collect();
        assert!(
            !callee.is_empty(),
            "the callee's own accesses are in the ring: {:x?}",
            history
        );
        for (pc, sp) in &callee {
            assert_eq!(
                *sp, frame,
                "the access at {pc:#x} used the caller's frame, not the unit entry: {:x?}",
                history
            );
        }
        assert_eq!(context.sp, entry, "and the caller gets its own SP back");
    }

    #[test]
    fn a_callee_that_saves_and_restores_a_pair_returns_the_callers_values() {
        // The shape left in the live run: a callee saves x19 and x20, uses
        // them, restores them from the same slot, and returns. If a restore
        // reads the wrong slot, the caller sees a neighbouring register's value.
        let cases: [(u64, u32, u32, u32); 3] = [
            // (sp offset, save word, extra save word, restore word)
            (16, 0xa901_53f3, 0xa902_53f3, 0xa941_53f3), // one pair at #16
            (32, 0xa902_53f3, 0xa901_53f3, 0xa942_53f3), // one pair at #32
            (16, 0xa901_53f3, 0xa903_57f5, 0xa941_53f3), // and a pair above it too
        ];
        for (offset, save, extra_save, restore) in cases {
            let mut map = CodeMap::new();
            map.insert(
                0x9400,
                [
                    0xd101_03ffu32, // sub sp, sp, #64
                    0x9400_0007,    // bl 0x9420
                    0x9101_03ff,    // add sp, sp, #64
                    0xaa13_03e0,    // mov x0, x19
                    0xaa14_03e1,    // mov x1, x20
                    0x9280_001e,    // movn x30, #0 (the host frame)
                    0xd65f_03c0,    // ret
                ]
                .iter()
                .flat_map(|word| word.to_le_bytes())
                .collect(),
            )
            .expect("the caller");
            map.insert(
                0x9420,
                [
                    save,        // stp x19, x20, [sp, #offset]
                    extra_save,  // a second pair at another offset
                    0xd295_5553, // mov x19, #0xaaaa
                    0xd297_7774, // mov x20, #0xbbbb
                    restore,     // ldp x19, x20, [sp, #offset]
                    // No `movn x30, #0 (the host frame)` here: the callee returns through the
                    // link register the call set, which is the point of the
                    // test.
                    0xd65f_03c0, // ret
                ]
                .iter()
                .flat_map(|word| word.to_le_bytes())
                .collect(),
            )
            .expect("the callee");

            let runtime = TranslationRuntime::new(map);
            let mut memory = GuestMemory::new().expect("memory");
            let make_context = context;
            let mut context = make_context(&mut memory);
            context.sp -= 256;
            context.registers[19] = 0x1111_1111_1111_1111;
            context.registers[20] = 0x2222_2222_2222_2222;
            runtime
                .call(0x9400, &mut context)
                .expect("the chain returns a result");
            assert_eq!(
                context.fault,
                0,
                "offset {offset} ran: {:?} at {:#x}",
                runtime.refusal(),
                context.fault_address
            );
            assert_eq!(
                context.registers[0], 0x1111_1111_1111_1111,
                "offset {offset}: the caller read x19 back"
            );
            assert_eq!(
                context.registers[1], 0x2222_2222_2222_2222,
                "offset {offset}: and x20"
            );
        }
    }

    #[test]
    fn a_move_immediate_lands_in_its_own_destination_and_not_one_slot_low() {
        // The poll wrapper's four words, with the register dump beside them:
        // `mov x5, #8` left 8 in x4. One slot low is eight bytes, so the test
        // puts a distinct value in every register, runs the four moves, and
        // checks each destination and its neighbour.
        let words = [
            0xd280_0006, // 0x9300: mov x6, #0
            0xd280_0105, // 0x9304: mov x5, #8
            0xd280_0004, // 0x9308: mov x4, #0
            0xd280_0920, // 0x930c: mov x0, #73
            0xd65f_03c0, // 0x9310: ret
        ];
        let runtime = TranslationRuntime::new(map_of(0x9300, &words));
        let mut memory = GuestMemory::new().expect("memory");
        let make_context = context;
        let mut context = make_context(&mut memory);
        let mut before = [0u64; 31];
        for (index, value) in before.iter_mut().enumerate() {
            *value = 0x5000_0000_0000_0000 + index as u64;
            context.registers[index] = *value;
        }
        runtime
            .call(0x9300, &mut context)
            .expect("the chain returns a result");
        assert_eq!(context.fault, 0, "it ran: {:?}", runtime.refusal());
        assert_eq!(context.registers[6], 0, "mov x6, #0 wrote x6");
        assert_eq!(context.registers[5], 8, "mov x5, #8 wrote x5");
        assert_eq!(context.registers[4], 0, "mov x4, #0 wrote x4");
        assert_eq!(context.registers[0], 73, "mov x0, #73 wrote x0");
        for (index, was) in before.iter().enumerate().take(30) {
            if matches!(index, 0 | 4 | 5 | 6) {
                continue;
            }
            assert_eq!(
                context.registers[index], *was,
                "x{index} was not a destination and must be untouched"
            );
        }

        // And inside a callee a unit carries, which is where the image runs it.
        let mut map = CodeMap::new();
        map.insert(
            0x9340,
            [0x9400_0004u32, 0xd65f_03c0] // bl 0x9350; ret
                .iter()
                .flat_map(|word| word.to_le_bytes())
                .collect(),
        )
        .expect("the caller");
        map.insert(
            0x9350,
            [
                0xd280_0006u32,
                0xd280_0105,
                0xd280_0004,
                0xd280_0920,
                0x9280_001e,
                0xd65f_03c0,
            ]
            .iter()
            .flat_map(|word| word.to_le_bytes())
            .collect(),
        )
        .expect("the callee with the poll wrapper's moves");
        let runtime = TranslationRuntime::new(map);
        let mut context = make_context(&mut memory);
        for (index, value) in before.iter().enumerate() {
            context.registers[index] = *value;
        }
        runtime
            .call(0x9340, &mut context)
            .expect("the chain returns a result");
        assert_eq!(context.fault, 0, "it ran: {:?}", runtime.refusal());
        assert_eq!(context.registers[6], 0, "through the unit: x6");
        assert_eq!(context.registers[5], 8, "through the unit: x5");
        assert_eq!(context.registers[4], 0, "through the unit: x4");
        assert_eq!(context.registers[0], 73, "through the unit: x0");

        // The same shape at several destinations, so an offset that depended on
        // the register number would show as a pattern rather than as one case.
        for destination in [1u8, 7, 13, 20, 25, 29] {
            let word = 0xd280_0000 | (8u32 << 5) | u32::from(destination);
            let runtime = TranslationRuntime::new(map_of(0x9320, &[word, 0xd65f_03c0]));
            let mut context = make_context(&mut memory);
            for (index, value) in before.iter().enumerate() {
                context.registers[index] = *value;
            }
            runtime
                .call(0x9320, &mut context)
                .expect("the chain returns a result");
            assert_eq!(
                context.fault,
                0,
                "x{destination} ran: {:?}",
                runtime.refusal()
            );
            assert_eq!(
                context.registers[destination as usize], 8,
                "mov x{destination}, #8 wrote x{destination}"
            );
            for (index, was) in before.iter().enumerate().take(30) {
                if index == destination as usize {
                    continue;
                }
                assert_eq!(
                    context.registers[index], *was,
                    "and wrote no other register: x{index}"
                );
            }
        }
    }

    #[test]
    fn the_four_instructions_before_the_ppoll_each_land_where_the_guest_put_them() {
        // The measured contradiction: the syscall log shows the fds pointer is
        // exactly sp + 72, and the register dump at the same call shows x5 =
        // 0. Two of these four instructions cannot both be right, so the four
        // run as one body and both registers are read back.
        let words = [
            0x9101_23e5, // 0x9200: add x5, sp, #72
            0xa904_ffff, // 0x9204: stp xzr, xzr, [sp, #72]
            0xaa05_03e0, // 0x9208: mov x0, x5
            0xd65f_03c0, // 0x920c: ret
        ];
        let runtime = TranslationRuntime::new(map_of(0x9200, &words));
        let mut memory = GuestMemory::new().expect("memory");
        let make_context = context;
        let mut context = make_context(&mut memory);
        // The guest's frame is in the middle of its stack, so the write at
        // sp + 72 has somewhere to land: at the very top it would be off the
        // end of the mapping.
        context.sp -= 256;
        let sp = context.sp;
        let mut before = [0u64; 31];
        for (index, value) in before.iter_mut().enumerate() {
            *value = 0x4000_0000_0000_0000 + index as u64;
            context.registers[index] = *value;
        }
        runtime
            .call(0x9200, &mut context)
            .expect("the chain returns a result");
        assert_eq!(context.fault, 0, "it ran: {:?}", runtime.refusal());
        assert_eq!(context.registers[5], sp + 72, "add x5, sp, #72 wrote x5");
        assert_eq!(context.registers[0], sp + 72, "mov x0, x5 copied it");
        assert_eq!(context.sp, sp, "and SP did not move");
        for (index, was) in before.iter().enumerate().take(30) {
            if index == 0 || index == 5 {
                continue;
            }
            assert_eq!(
                context.registers[index], *was,
                "x{index} was not a destination and must be untouched"
            );
        }

        // `mov xzr, #73` - the immediate the image loads at 0x25e310 - writes
        // the zero register, so the result is discarded and the frame's stack
        // pointer slot must not move. It used to be refused at decode; a field
        // of 31 in Rd of MOVZ is XZR, which capstone reads as `mov xzr, #0x49`,
        // so the word is legal and the lowering has to be the thing that keeps
        // it away from the slot.
        assert!(
            matches!(
                crate::arm64::decode(0xd280_093f, 0),
                Ok(crate::arm64::Arm64Instruction::MovImmediate { rd: 31, .. })
            ),
            "a write to the zero register decodes and is discarded"
        );
        let discarded = TranslationRuntime::new(map_of(0x1000, &[0xd280_093f, 0xd65f_03c0]));
        let mut memory = GuestMemory::new().expect("memory");
        let mut context = make_context(&mut memory);
        let sp = context.sp;
        let before = context.registers;
        discarded
            .call(0x1000, &mut context)
            .expect("the chain returns a result");
        assert_eq!(context.fault, 0, "it ran: {:?}", discarded.refusal());
        assert_eq!(context.sp, sp, "the zero register's slot is not the stack");
        assert_eq!(
            context.registers, before,
            "a write to the zero register changes no register"
        );

        // The same four with the supervisor call after them, so the block that
        // faults is this one and the register file crosses the exception.
        let words = [
            0x9101_23e5, // 0x9210: add x5, sp, #72
            0xa904_ffff, // 0x9214: stp xzr, xzr, [sp, #72]
            0xaa05_03e0, // 0x9218: mov x0, x5
            0xd400_0001, // 0x921c: svc #0
            0xd65f_03c0, // 0x9220: ret
        ];
        let runtime = TranslationRuntime::new(map_of(0x9210, &words));
        let mut context = make_context(&mut memory);
        context.sp -= 256;
        let sp = context.sp;
        for (index, value) in before.iter().enumerate() {
            context.registers[index] = *value;
        }
        runtime
            .call(0x9210, &mut context)
            .expect_err("this run faults");
        assert_ne!(context.fault, 0, "the supervisor call ends the block");
        assert_eq!(
            context.registers[5],
            sp + 72,
            "x5 still holds sp + 72 at the exception"
        );
        assert_eq!(
            context.registers[0],
            sp + 72,
            "and so does x0, which the guest copied from it"
        );
    }

    #[test]
    fn an_add_of_the_stack_pointer_writes_its_own_destination_and_nothing_else() {
        // The dump says x5 is zero where the code did `add x5, sp, #72` and x19
        // holds a stack address where the code expects an index. That is what a
        // destination taken from the wrong field looks like: the register the
        // guest set stays zero, and one it did not set takes the address. So:
        // every general register carries a distinct value, two adds of SP write
        // two different destinations, and the whole file is checked afterwards.
        let words = [
            0x9101_23e5, // 0x9100: add x5, sp, #72
            0x9100_23f3, // 0x9104: add x19, sp, #8
            0xd65f_03c0, // 0x9108: ret
        ];
        let runtime = TranslationRuntime::new(map_of(0x9100, &words));
        let mut memory = GuestMemory::new().expect("memory");
        let make_context = context;
        let mut context = make_context(&mut memory);
        let sp = context.sp;
        let mut before = [0u64; 31];
        for (index, value) in before.iter_mut().enumerate() {
            *value = 0x3000_0000_0000_0000 + index as u64;
            context.registers[index] = *value;
        }

        runtime
            .call(0x9100, &mut context)
            .expect("the chain returns a result");
        assert_eq!(context.fault, 0, "it ran: {:?}", runtime.refusal());
        assert_eq!(context.registers[5], sp + 72, "add x5, sp, #72 wrote x5");
        assert_eq!(context.registers[19], sp + 8, "add x19, sp, #8 wrote x19");
        assert_eq!(context.sp, sp, "and neither moved SP");
        for (index, was) in before.iter().enumerate().take(30) {
            if index == 5 || index == 19 {
                continue;
            }
            assert_eq!(
                context.registers[index], *was,
                "x{index} was not the destination and must be untouched"
            );
        }

        // And the same two instructions inside a callee the unit carries, which
        // is the shape the image runs: the add that did not land was in a body
        // reached by a call, not in the body the chain entered at.
        let mut map = CodeMap::new();
        map.insert(
            0xa100,
            [0x9400_0004u32, 0xd65f_03c0] // bl 0xa110; ret
                .iter()
                .flat_map(|word| word.to_le_bytes())
                .collect(),
        )
        .expect("the caller");
        map.insert(
            0xa110,
            [0x9101_23e5u32, 0x9100_23f3, 0x9280_001e, 0xd65f_03c0] // add x5, sp, #72; add x19, sp, #8; movn x30, #0 (the host frame); ret
                .iter()
                .flat_map(|word| word.to_le_bytes())
                .collect(),
        )
        .expect("the callee");
        let runtime = TranslationRuntime::new(map);
        let mut context = make_context(&mut memory);
        let sp = context.sp;
        for (index, value) in before.iter().enumerate() {
            context.registers[index] = *value;
        }
        runtime
            .call(0xa100, &mut context)
            .expect("the chain returns a result");
        assert_eq!(context.fault, 0, "it ran: {:?}", runtime.refusal());
        assert_eq!(
            context.registers[5],
            sp + 72,
            "the callee's add x5, sp, #72 wrote x5 through the unit"
        );
        assert_eq!(context.registers[19], sp + 8, "and its add x19, sp, #8");

        // The same for `sub`, and for the form where the destination and the
        // base are the same register.
        let words = [
            0xd101_23e5, // 0x9110: sub x5, sp, #72
            0xd100_43ff, // 0x9114: sub sp, sp, #16
            0x9100_43ff, // 0x9118: add sp, sp, #16
            0xd65f_03c0, // 0x911c: ret
        ];
        let runtime = TranslationRuntime::new(map_of(0x9110, &words));
        let mut context = make_context(&mut memory);
        let sp = context.sp;
        for (index, value) in before.iter().enumerate() {
            context.registers[index] = *value;
        }
        runtime
            .call(0x9110, &mut context)
            .expect("the chain returns a result");
        assert_eq!(context.fault, 0, "it ran: {:?}", runtime.refusal());
        assert_eq!(context.registers[5], sp - 72, "sub x5, sp, #72 wrote x5");
        assert_eq!(
            context.sp, sp,
            "and the same-register form took the frame and gave it back"
        );
        for (index, was) in before.iter().enumerate().take(30) {
            if index == 5 {
                continue;
            }
            assert_eq!(
                context.registers[index], *was,
                "x{index} was not the destination and must be untouched"
            );
        }
    }

    #[test]
    fn every_register_survives_a_supervisor_call_and_the_resume_after_it() {
        // A distinct constant in each of X0..X30, so a slot offset that
        // disagrees by one shows up as a shift in the whole set rather than as
        // one wrong value among three checked ones. The block does nothing but
        // raise the exception, so anything that changes is the boundary.
        let words = [
            0xd400_0001, // 0x9000: svc #0
            0x9280_001e, // 0x9004: movn x30, #0 (the host frame)
            0xd65f_03c0, // 0x9008: ret
        ];
        let runtime = TranslationRuntime::new(map_of(0x9000, &words));
        let mut memory = GuestMemory::new().expect("memory");
        let make_context = context;
        let mut context = make_context(&mut memory);
        let expected: Vec<u64> = (0..31u64)
            .map(|index| 0x1000_0000_0000_0000 + index)
            .collect();
        for (index, value) in expected.iter().enumerate() {
            context.registers[index] = *value;
        }

        runtime
            .call(0x9000, &mut context)
            .expect_err("this run faults");
        assert_ne!(context.fault, 0, "the supervisor call ends the block");
        // X30 is the one register a call root owns: it clears it because a root
        // has no return address, which is `call`'s documented behaviour and not
        // part of this question. Everything the guest set is X0..X29 here.
        assert_eq!(
            &context.registers[..30],
            &expected[..30],
            "the block that raised the exception hands every register back"
        );

        // Dirty every host register the block uses before the resume, so a
        // block that trusted a carried-over mapping would be caught rather than
        // lucky.
        let mut other = make_context(&mut memory);
        for (index, value) in (0..31u64).enumerate() {
            other.registers[index] = 0x2000_0000_0000_0000 + value;
        }
        runtime
            .call(0x9000, &mut other)
            .expect_err("this run faults");

        runtime
            .resume(0x9004, &mut context)
            .expect("the resume continues the chain");
        assert_eq!(context.fault, 0, "the resume ran: {:?}", runtime.refusal());
        assert_eq!(
            &context.registers[..30],
            &expected[..30],
            "and the resumed block reloads every one of them from the frame"
        );

        // The same question for a unit: a caller whose callee raises the
        // exception, so the block that faults is carried inside another body's
        // translation and its epilogue is the unit's, not a single body's.
        let mut map = CodeMap::new();
        map.insert(
            0xa000,
            [0x9400_0004u32, 0x9280_001e, 0xd65f_03c0] // bl 0xa010; movn x30, #0 (the host frame); ret
                .iter()
                .flat_map(|word| word.to_le_bytes())
                .collect(),
        )
        .expect("the caller");
        map.insert(
            0xa010,
            [0xd400_0001u32, 0x9280_001e, 0xd65f_03c0] // svc #0; movn x30, #0 (the host frame); ret
                .iter()
                .flat_map(|word| word.to_le_bytes())
                .collect(),
        )
        .expect("the callee that raises the exception");
        let runtime = TranslationRuntime::new(map);
        let mut context = make_context(&mut memory);
        for (index, value) in expected.iter().enumerate() {
            context.registers[index] = *value;
        }
        runtime
            .call(0xa000, &mut context)
            .expect_err("this run faults");
        assert_ne!(
            context.fault, 0,
            "the callee's supervisor call ends the chain"
        );
        assert_eq!(
            &context.registers[..30],
            &expected[..30],
            "and a callee inside a unit hands every register back too"
        );
    }

    #[test]
    fn a_resume_after_a_supervisor_call_sees_every_register_the_call_left() {
        // The harness hands back the context it took at the call, so the values
        // are right at the boundary. What this asks is whether the resumed block
        // reloads them from the frame: a block that assumed a register mapping
        // carried over from the block that made the call would run with host
        // registers whose contents have nothing to do with the guest.
        let words = [
            0xd282_4693, // 0x8000: mov x19, #0x1234
            0xd28a_cf05, // 0x8004: mov x5, #0x5678
            0xd400_0001, // 0x8008: svc #0
            0xaa13_03e0, // 0x800c: mov x0, x19
            0xaa05_03e1, // 0x8010: mov x1, x5
            0x9280_001e, // 0x8014: movn x30, #0 (the host frame)
            0xd65f_03c0, // 0x8018: ret
        ];
        let mut map = map_of(0x8000, &words);
        // A second body that touches the same registers, so the host registers
        // hold something else entirely when the resume runs.
        map.insert(
            0x8100,
            [0xd282_4693u32, 0xd28a_cf05, 0xd65f_03c0] // mov x19, #0x1234; mov x5, #0x5678; ret
                .iter()
                .flat_map(|word| word.to_le_bytes())
                .collect(),
        )
        .expect("the body that dirties the host registers");
        let runtime = TranslationRuntime::new(map);
        let mut memory = GuestMemory::new().expect("memory");
        let make_context = context;
        let mut context = make_context(&mut memory);
        runtime
            .call(0x8000, &mut context)
            .expect_err("this run faults");
        assert_ne!(context.fault, 0, "the supervisor call ends the block");
        assert_eq!(
            context.exception, 0,
            "and names itself as a supervisor call"
        );
        assert_eq!(
            context.registers[19], 0x1234,
            "the call left x19 in the context it handed back"
        );
        assert_eq!(context.registers[5], 0x5678, "and x5");

        // Dirty every host register a block uses before the resume, so a block
        // that trusted a carried-over mapping would be caught rather than
        // lucky.
        let mut other = make_context(&mut memory);
        other.registers[5] = 0x9999_9999_9999_9999;
        other.registers[19] = 0x8888_8888_8888_8888;
        runtime
            .call(0x8100, &mut other)
            .expect("the chain returns a result");

        runtime
            .resume(0x800c, &mut context)
            .expect("the resume continues the chain");
        assert_eq!(context.fault, 0, "the resume ran: {:?}", runtime.refusal());
        assert_eq!(
            context.registers[0], 0x1234,
            "the resumed block read x19 back from the frame"
        );
        assert_eq!(context.registers[1], 0x5678, "and x5");
    }

    #[test]
    fn the_stack_pointer_ring_names_the_instruction_that_moved_it() {
        // A body that takes a frame, gives it back, and then faults on an
        // unmapped address. The ring keeps the last writes to SP with the
        // instruction that made each one, which a sample at a unit boundary
        // cannot show.
        let words = [
            0xd100_43ffu32, // 0x7000: sub sp, sp, #16
            0x9100_43ff,    // 0x7004: add sp, sp, #16
            0xf940_0001,    // 0x7008: ldr x1, [x0], on an unmapped address
            0xd65f_03c0,    // 0x700c: ret
        ];
        let runtime = TranslationRuntime::new(map_of(0x7000, &words));
        let mut memory = GuestMemory::new().expect("memory");
        let make_context = context;
        let mut context = make_context(&mut memory);
        let entry = context.sp;
        context.registers[0] = 0x9000_0000; // nothing is mapped there
        runtime
            .call(0x7000, &mut context)
            .expect_err("this run faults");
        assert_ne!(context.fault, 0, "the load faults");
        assert_eq!(
            memory.stack_pointer_history(),
            vec![(0x7000, entry - 16), (0x7004, entry)],
            "both writes, oldest first, with the instruction that made each"
        );

        // Reading SP into a register is not a write to it, and records nothing.
        let mut memory = GuestMemory::new().expect("memory");
        let runtime = TranslationRuntime::new(map_of(0x7010, &[0x9100_03e2, 0xd65f_03c0]));
        let mut context = make_context(&mut memory);
        runtime
            .call(0x7010, &mut context)
            .expect("the chain returns a result");
        assert_eq!(context.fault, 0, "it ran: {:?}", runtime.refusal());
        assert!(
            memory.stack_pointer_history().is_empty(),
            "moving SP into a register leaves the ring alone"
        );

        // The image's prologues and epilogues are writeback pairs, so those are
        // the moves that matter most: `stp x29, x30, [sp, #-16]!` takes the
        // frame and `ldp x29, x30, [sp], #16` gives it back.
        let mut memory = GuestMemory::new().expect("memory");
        let runtime =
            TranslationRuntime::new(map_of(0x7200, &[0xa9bf_7bfd, 0xa8c1_7bfd, 0xd65f_03c0]));
        let mut context = make_context(&mut memory);
        let entry = context.sp;
        runtime
            .call(0x7200, &mut context)
            .expect("the chain returns a result");
        assert_eq!(context.fault, 0, "it ran: {:?}", runtime.refusal());
        assert_eq!(
            memory.stack_pointer_history(),
            vec![(0x7200, entry - 16), (0x7204, entry)],
            "the writeback pair that takes the frame and the one that gives it back"
        );

        // The ring keeps the last thirty-two writes, not the first.
        let mut words = vec![0xd100_43ffu32; 40]; // sub sp, sp, #16, forty times
        words.push(0xd65f_03c0);
        let runtime = TranslationRuntime::new(map_of(0x7100, &words));
        let mut context = make_context(&mut memory);
        let entry = context.sp;
        runtime
            .call(0x7100, &mut context)
            .expect("the chain returns a result");
        assert_eq!(context.fault, 0, "it ran: {:?}", runtime.refusal());
        let history = memory.stack_pointer_history();
        assert_eq!(history.len(), 32, "the ring is bounded");
        assert_eq!(
            history.last().copied(),
            Some((0x7100 + 39 * 4, entry - 40 * 16)),
            "and its newest entry is the last write"
        );
    }

    #[test]
    fn the_exclusive_loop_the_image_runs_is_a_load_a_store_and_a_monitor() {
        // The image's own two words: `ldxr x0, [x2]` at 0x26d0d0 and
        // `stxr w17, x1, [x2]` at 0x26d0dc. One thread cannot contend, so what
        // the pair means here is the monitor: the load takes it on the address,
        // the store lands while it is still held there and reports zero, and
        // reports one when it is not.
        // The two words are what they say they are, not compare-and-swaps: the
        // CAS mask used to swallow the exclusive group, which is how `Rs` = 31
        // reached the frame's stack pointer slot.
        assert!(matches!(
            crate::arm64::decode(0xc85f_7c40, 0),
            Ok(crate::arm64::Arm64Instruction::LoadExclusive { width: 8, .. })
        ));
        assert!(matches!(
            crate::arm64::decode(0xc811_7c41, 0),
            Ok(crate::arm64::Arm64Instruction::StoreExclusive {
                rs: 17,
                width: 8,
                ..
            })
        ));

        let mut memory = GuestMemory::new().expect("memory");
        memory.map_region(0x8000, vec![0; 16]).expect("scratch");
        let make_context = context;

        // The loop: load, then store, and the store reports success.
        memory
            .write_width(0x8000, 8, 0x1122_3344_5566_7788)
            .expect("the word");
        let runtime =
            TranslationRuntime::new(map_of(0x7000, &[0xc85f_7c40, 0xc811_7c41, 0xd65f_03c0]));
        let mut context = make_context(&mut memory);
        context.registers[1] = 0xdead_beef_cafe_babe;
        context.registers[2] = 0x8000;
        runtime
            .call(0x7000, &mut context)
            .expect("the chain returns a result");
        assert_eq!(context.fault, 0, "the loop ran: {:?}", runtime.refusal());
        assert_eq!(
            context.registers[0], 0x1122_3344_5566_7788,
            "the load-exclusive took the word"
        );
        assert_eq!(
            context.registers[17], 0,
            "and the store-exclusive succeeded"
        );
        assert_eq!(
            memory.read_width(0x8000, 8).expect("the word"),
            0xdead_beef_cafe_babe,
            "because the store landed"
        );

        // No load-exclusive before it: the store has no monitor and fails.
        let mut memory = GuestMemory::new().expect("memory");
        memory.map_region(0x8000, vec![0; 16]).expect("scratch");
        memory
            .write_width(0x8000, 8, 0x1122_3344_5566_7788)
            .expect("the word");
        let runtime = TranslationRuntime::new(map_of(0x7010, &[0xc811_7c41, 0xd65f_03c0]));
        let mut context = make_context(&mut memory);
        context.registers[1] = 0xdead_beef_cafe_babe;
        context.registers[2] = 0x8000;
        runtime
            .call(0x7010, &mut context)
            .expect("the chain returns a result");
        assert_eq!(context.fault, 0, "it ran: {:?}", runtime.refusal());
        assert_eq!(
            context.registers[17], 1,
            "a store-exclusive with no monitor fails and says so"
        );
        assert_eq!(
            memory.read_width(0x8000, 8).expect("the word"),
            0x1122_3344_5566_7788,
            "and writes nothing"
        );

        // A plain store between the two ends the window.
        let mut memory = GuestMemory::new().expect("memory");
        memory.map_region(0x8000, vec![0; 16]).expect("scratch");
        memory
            .write_width(0x8000, 8, 0x1122_3344_5566_7788)
            .expect("the word");
        let runtime = TranslationRuntime::new(map_of(
            0x7020,
            &[0xc85f_7c40, 0xf900_0041, 0xc811_7c41, 0xd65f_03c0],
        ));
        let mut context = make_context(&mut memory);
        context.registers[1] = 0xdead_beef_cafe_babe;
        context.registers[2] = 0x8000;
        runtime
            .call(0x7020, &mut context)
            .expect("the chain returns a result");
        assert_eq!(context.fault, 0, "it ran: {:?}", runtime.refusal());
        assert_eq!(
            context.registers[17], 1,
            "a store in between ends the exclusive window"
        );

        // The reference interpreter agrees with all three, and the byte width
        // works too.
        let cases: [(u32, u32, u64, u64, u64); 2] = [
            (
                0xc85f_7c40,
                0xc811_7c41,
                8,
                0x1122_3344_5566_7788,
                0xdead_beef_cafe_babe,
            ),
            (0x085f_7c40, 0x0811_7c41, 1, 0x88, 0x77),
        ];
        for (load, store, width, in_memory, value) in cases {
            let words = [load, store, 0xd65f_03c0];
            let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
            let mut reference_memory = GuestMemory::new().expect("memory");
            reference_memory
                .map_region(0x8000, vec![0; 16])
                .expect("scratch");
            reference_memory
                .write_width(0x8000, width, in_memory)
                .expect("the word");
            let function = crate::interpreter::ReferenceInterpreter::compile_at(&bytes, 0x1000)
                .expect("the reference interpreter takes it");
            let state = function
                .execute_with_state([0, value, 0x8000, 0, 0, 0], &mut reference_memory, 10)
                .expect("the interpreter runs");

            let mut memory = GuestMemory::new().expect("memory");
            memory.map_region(0x8000, vec![0; 16]).expect("scratch");
            memory
                .write_width(0x8000, width, in_memory)
                .expect("the word");
            let runtime = TranslationRuntime::new(map_of(0x7030, &words));
            let mut context = make_context(&mut memory);
            context.registers[1] = value;
            context.registers[2] = 0x8000;
            runtime
                .call(0x7030, &mut context)
                .expect("the chain returns a result");
            assert_eq!(context.fault, 0, "the loop ran: {:?}", runtime.refusal());
            assert_eq!(
                context.registers[0], state.registers[0],
                "{load:#010x} agrees on the load"
            );
            assert_eq!(
                context.registers[17], state.registers[17],
                "{load:#010x} agrees on the status"
            );
            assert_eq!(
                memory.read_width(0x8000, width).expect("the word"),
                reference_memory
                    .read_width(0x8000, width)
                    .expect("the word"),
                "{load:#010x} agrees on the store"
            );
        }
    }

    #[test]
    fn the_acquire_and_release_words_are_the_plain_loads_and_stores() {
        // A guest here runs on one thread, so the ordering an acquire or a
        // release asks for has no second observer to order against. Each word
        // is pinned to the plain load or store of the same width: the store
        // puts the low bytes in memory and the load reads them back.
        let cases: [(u32, u32, u64, u64); 5] = [
            (0x089f_fc01, 0x08df_fc02, 1, 0xdead_beef), // stlrb / ldarb
            (0x489f_fc01, 0x48df_fc02, 2, 0xdead_beef), // stlrh / ldarh
            (0x889f_fc01, 0x88df_fc02, 4, 0xdead_beef), // stlr / ldar, 32-bit
            (0xc89f_fc01, 0xc8df_fc02, 8, 0x0123_4567_89ab_cdef), // stlr / ldar, 64-bit
            (0x889f_fc01, 0xb8bf_c002, 4, 0xdead_beef), // stlr / ldapr, the RCpc load
        ];
        for (store, load, width, value) in cases {
            let mask = if width == 8 {
                u64::MAX
            } else {
                (1 << (width * 8)) - 1
            };
            let expected = value & mask;
            let words = [store, load, 0xd65f_03c0];

            let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
            let mut reference_memory = GuestMemory::new().expect("memory");
            reference_memory
                .map_region(0x8000, vec![0; 16])
                .expect("scratch");
            let function = crate::interpreter::ReferenceInterpreter::compile_at(&bytes, 0x1000)
                .expect("the reference interpreter takes it");
            let state = function
                .execute_with_state([0x8000, value, 0, 0, 0, 0], &mut reference_memory, 10)
                .expect("the interpreter runs");
            assert_eq!(
                state.registers[2], expected,
                "{store:#010x}/{load:#010x} interpreter"
            );

            let mut memory = GuestMemory::new().expect("memory");
            memory.map_region(0x8000, vec![0; 16]).expect("scratch");
            let runtime = TranslationRuntime::new(map_of(0x1000, &words));
            let make_context = context;
            let mut context = make_context(&mut memory);
            context.registers[0] = 0x8000;
            context.registers[1] = value;
            runtime
                .call(0x1000, &mut context)
                .expect("the chain returns a result");
            assert_eq!(
                context.fault,
                0,
                "{store:#010x}/{load:#010x} ran: {:?} at {:#x}",
                runtime.refusal(),
                context.fault_address
            );
            assert_eq!(
                context.registers[2], expected,
                "{store:#010x}/{load:#010x} lowered"
            );
            assert_eq!(
                memory.read_width(0x8000, width).expect("the store landed"),
                expected,
                "{store:#010x} stored {expected:#x} at its own width"
            );
        }
    }

    #[test]
    fn the_two_acquire_and_release_words_the_image_carries_run() {
        // The words the census found in the image: `stlrb w8, [x9]` and
        // `ldar w8, [x8]`. Pinning the decoded shape is not enough for these,
        // because the shape is shared with every plain load and store; what has
        // to hold is that the guest's own words run and move the byte.
        let mut memory = GuestMemory::new().expect("memory");
        memory.map_region(0x8000, vec![0; 16]).expect("scratch");
        let make_context = context;

        let store = TranslationRuntime::new(map_of(0x3000, &[0x089f_fd28, 0xd65f_03c0]));
        let mut context = make_context(&mut memory);
        context.registers[8] = 0xdead_beef;
        context.registers[9] = 0x8000;
        store
            .call(0x3000, &mut context)
            .expect("the chain returns a result");
        assert_eq!(context.fault, 0, "stlrb ran: {:?}", store.refusal());
        assert_eq!(
            memory.read_width(0x8000, 1).expect("the store landed"),
            0xef,
            "the release store wrote the low byte"
        );

        let load = TranslationRuntime::new(map_of(0x3010, &[0x88df_fd08, 0xd65f_03c0]));
        let mut context = make_context(&mut memory);
        context.registers[8] = 0x8000;
        load.call(0x3010, &mut context)
            .expect("the chain returns a result");
        assert_eq!(context.fault, 0, "ldar ran: {:?}", load.refusal());
        assert_eq!(
            context.registers[8], 0xef,
            "and the acquire load read the word back, zero-extended"
        );

        // The RCpc load has no 64-bit form, so the word that would be it is
        // refused rather than decoded as a 64-bit acquire load.
        assert!(
            matches!(
                crate::arm64::decode(0xf8bf_c000, 0),
                Err(crate::TranslationError::UnsupportedInstruction { .. })
            ),
            "the unallocated size of the RCpc load is refused"
        );
    }

    #[test]
    fn the_signed_offset_loads_sign_extend_and_the_unsigned_one_does_not() {
        // LDRSB, LDRSH and LDRSW sign-extend from the loaded value's top bit;
        // the plain LDRB keeps zero-extending. The image's 0xb9800017 is the
        // word form, `ldrsw x23, [x0]`.
        let cases: [(u32, u64, u64); 4] = [
            (0x3980_0001, 0x80, 0xffff_ffff_ffff_ff80), // ldrsb w1, [x0]
            (0x79c0_0001, 0x8000, 0xffff_ffff_ffff_8000), // ldrsh w1, [x0]
            (0xb980_0001, 0x8000_0001, 0xffff_ffff_8000_0001), // ldrsw x1, [x0]
            (0x3940_0001, 0x80, 0x80),                  // ldrb w1, [x0]: zero-extended
        ];
        for (word, in_memory, expected) in cases {
            let words = [word, 0xd65f_03c0];
            let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
            let mut expected_memory = GuestMemory::new().expect("memory");
            expected_memory
                .map_region(0x8000, vec![0; 16])
                .expect("scratch");
            expected_memory
                .write_width(0x8000, 4, in_memory)
                .expect("the initial value");
            let function = crate::interpreter::ReferenceInterpreter::compile_at(&bytes, 0x1000)
                .expect("the reference interpreter takes it");
            let state = function
                .execute_with_state([0x8000, 0, 0, 0, 0, 0], &mut expected_memory, 10)
                .expect("the interpreter runs");
            assert_eq!(state.registers[1], expected, "{word:#010x} interpreter");

            let mut memory = GuestMemory::new().expect("memory");
            memory.map_region(0x8000, vec![0; 16]).expect("scratch");
            memory
                .write_width(0x8000, 4, in_memory)
                .expect("the initial value");
            let runtime = TranslationRuntime::new(map_of(0x1000, &words));
            let make_context = context;
            let mut context = make_context(&mut memory);
            context.registers[0] = 0x8000;
            runtime
                .call(0x1000, &mut context)
                .expect("the chain returns a result");
            assert_eq!(
                context.fault,
                0,
                "{word:#010x} ran: {:?}",
                runtime.refusal()
            );
            assert_eq!(context.registers[1], expected, "{word:#010x} lowered");
        }
    }

    #[test]
    fn the_lowered_variable_shifts_agree_with_the_interpreter() {
        // LSLV, LSRV, ASRV and RORV at both widths, with a count of zero, a
        // count that wraps the width, and a negative source for the arithmetic
        // form, which is where a logical shift right would differ. The registers
        // are 1, 2 and 3 so the harness can set them: rd 1, rn 2, rm 3.
        let word = |wide: bool, opcode: u32| -> u32 {
            let mut word = 0x1ac0_0000u32 | (3 << 16) | (opcode << 10) | (2 << 5) | 1;
            if wide {
                word |= 0x8000_0000;
            }
            word
        };
        let cases: [(u32, u64, u64); 8] = [
            (word(false, 8), 0x1234_5678, 0), // lslv w1, w2, w3, count 0
            (word(false, 8), 0x1234_5678, 4),
            (word(false, 8), 0x1234_5678, 36), // wraps to 4 at 32 bits
            (word(false, 9), 0x8000_0001, 1),  // lsrv
            (word(true, 9), 0xffff_ffff_ffff_0001, 1), // the 64-bit lsr form
            (word(false, 10), 0xffff_0001, 1), // asrv, negative source
            (word(false, 11), 0x1234_5678, 8), // rorv
            (word(true, 8), 0x1234_5678, 4),   // the 64-bit lsl form
        ];
        for (instruction, source, count) in cases {
            let words = [instruction, 0xd65f_03c0];
            let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
            let mut expected_memory = GuestMemory::new().expect("memory");
            let function = crate::interpreter::ReferenceInterpreter::compile_at(&bytes, 0x1000)
                .expect("the reference interpreter takes it");
            let state = function
                .execute_with_state([0, 0, source, count, 0, 0], &mut expected_memory, 10)
                .expect("the interpreter runs");
            let expected = state.registers[1];

            let runtime = TranslationRuntime::new(map_of(0x1000, &words));
            let mut memory = GuestMemory::new().expect("memory");
            let make_context = context;
            let mut context = make_context(&mut memory);
            context.registers[2] = source;
            context.registers[3] = count;
            runtime
                .call(0x1000, &mut context)
                .expect("the chain returns a result");
            assert_eq!(
                context.fault,
                0,
                "{instruction:#010x} ran: {:?}",
                runtime.refusal()
            );
            assert_eq!(
                context.registers[1], expected,
                "{instruction:#010x} source {source:#x} count {count}"
            );
        }
    }

    #[test]
    fn the_lowered_compare_and_swap_agrees_with_the_interpreter() {
        // The image's own word, 0xc8a07c41: `cas x0, x1, [x2]`. A match stores
        // and leaves the expected register alone; a mismatch leaves memory
        // byte-identical and writes the load back into x0.
        let words: [u32; 2] = [0xc8a0_7c41, 0xd65f_03c0]; // cas x0, x1, [x2]; ret
        let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
        let cases: [(u64, u64, u64, u64); 2] = [
            // expected matches what memory holds: the swap happens.
            (
                0x0102_0304_0506_0708,
                0xaaaa_bbbb_cccc_dddd,
                0x0102_0304_0506_0708,
                1,
            ),
            // expected does not match: memory keeps its value, x0 takes it.
            (
                0xffff_ffff_ffff_ffff,
                0xaaaa_bbbb_cccc_dddd,
                0x0102_0304_0506_0708,
                0,
            ),
        ];
        for (expected, desired, in_memory, should_swap) in cases {
            let mut memory = GuestMemory::new().expect("memory");
            memory.map_region(0x8000, vec![0; 16]).expect("scratch");
            memory
                .write_width(0x8000, 8, in_memory)
                .expect("the initial value");
            let mut state_memory = GuestMemory::new().expect("memory");
            state_memory
                .map_region(0x8000, vec![0; 16])
                .expect("scratch");
            state_memory
                .write_width(0x8000, 8, in_memory)
                .expect("the initial value");
            let function = crate::interpreter::ReferenceInterpreter::compile_at(&bytes, 0x1000)
                .expect("the reference interpreter takes it");
            let state = function
                .execute_with_state([expected, desired, 0x8000, 0, 0, 0], &mut state_memory, 10)
                .expect("the interpreter runs");
            let expected_memory_value = state_memory.read_width(0x8000, 8).expect("the word");

            let runtime = TranslationRuntime::new(map_of(0x1000, &words));
            let make_context = context;
            let mut context = make_context(&mut memory);
            context.registers[0] = expected;
            context.registers[1] = desired;
            context.registers[2] = 0x8000;
            runtime
                .call(0x1000, &mut context)
                .expect("the chain returns a result");
            assert_eq!(context.fault, 0, "the swap ran: {:?}", runtime.refusal());
            assert_eq!(
                memory.read_width(0x8000, 8).expect("the word"),
                expected_memory_value,
                "the word in memory matches the interpreter"
            );
            assert_eq!(
                context.registers[0], state.registers[0],
                "and so does the expected register"
            );
            if should_swap == 1 {
                assert_eq!(
                    expected_memory_value, desired,
                    "a match stores the desired value"
                );
            } else {
                assert_eq!(
                    expected_memory_value, in_memory,
                    "a mismatch leaves memory byte-identical"
                );
                // The architecture writes the observed value to `Rs`, the
                // compare register, which is how a retry loop learns what
                // memory held; `Rt` keeps the value it would have stored. This
                // test and the interpreter both asserted `Rt` for a while, and
                // the interpreter's comment said the manual agreed - it does
                // not.
                assert_eq!(
                    context.registers[0], in_memory,
                    "and x0, the compare register, takes the observed value"
                );
                assert_eq!(
                    context.registers[1], desired,
                    "while x1 keeps the value it would have stored"
                );
            }
        }
    }

    #[test]
    fn the_lowered_bitfield_operations_agree_with_the_interpreter() {
        // One word per case that the arithmetic gets wrong: the field spanning
        // the register (main's own `sxtw x2, w0`), immr at zero, immr non-zero
        // with a field that wraps, imms at the top bit, and the insert form that
        // and the extend forms keeping the rest of the register clear.
        let cases: [(u32, u64, u64); 4] = [
            // sxtw x2, w0: signed, immr 0, imms 31.
            (0x9340_7c02, 0x0000_0000_8000_0001, 0),
            // ubfm x1, x0, #0, #63: the whole register, no rotate.
            (0xd340_7c01, 0xdead_beef_cafe_babe, 0),
            // ubfm x1, x0, #8, #15: a field that wraps round the rotation.
            (0xd344_5401, 0x1122_3344_5566_7788, 0),
            // sbfm x1, x0, #0, #7: the low byte, sign-extended.
            (0x9340_1c01, 0x0000_0000_0000_0080, 0),
        ];
        for (word, source, destination) in cases {
            let words = [word, 0xd65f_03c0];
            let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();

            let mut expected_memory = GuestMemory::new().expect("memory");
            let function = crate::interpreter::ReferenceInterpreter::compile_at(&bytes, 0x1000)
                .expect("the reference interpreter takes it");
            let state = function
                .execute_with_state([source, destination, 0, 0, 0, 0], &mut expected_memory, 10)
                .expect("the interpreter runs");
            let expected = state.registers[1];

            let runtime = TranslationRuntime::new(map_of(0x1000, &words));
            let mut memory = GuestMemory::new().expect("memory");
            let make_context = context;
            let mut context = make_context(&mut memory);
            context.registers[0] = source;
            context.registers[1] = destination;
            runtime
                .call(0x1000, &mut context)
                .expect("the chain returns a result");
            assert_eq!(
                context.fault,
                0,
                "{word:#010x} ran: {:?}",
                runtime.refusal()
            );
            assert_eq!(
                context.registers[1], expected,
                "{word:#010x} with source {source:#x}"
            );
        }
    }

    #[test]
    fn an_unresolved_indirect_call_returns_to_the_next_instruction() {
        // `blr x0` with nothing proving where x0 points - the shape in
        // `__libc_start_init`, which runs each init function in turn. The return
        // address is the next instruction's, known at translation time, and the
        // target is validated by the dispatcher's entry rule.
        let mut map = CodeMap::new();
        map.insert(
            0x1000,
            [0xd63f_0000u32] // blr x0
                .iter()
                .flat_map(|word| word.to_le_bytes())
                .collect(),
        )
        .expect("the call");
        map.insert(
            0x1004,
            [0x9280_001eu32, 0xd65f_03c0] // movn x30, #0 (the host frame); ret
                .iter()
                .flat_map(|word| word.to_le_bytes())
                .collect(),
        )
        .expect("the return address");
        map.insert(
            0x1020,
            [0xd280_00e0u32, 0xd65f_03c0] // mov x0, #7; ret
                .iter()
                .flat_map(|word| word.to_le_bytes())
                .collect(),
        )
        .expect("the init function");
        let runtime = TranslationRuntime::new(map);
        let mut memory = GuestMemory::new().expect("memory");
        let make_context = context;
        let mut context = make_context(&mut memory);
        context.registers[0] = 0x1020;
        runtime
            .call(0x1000, &mut context)
            .expect("the chain returns a result");
        assert_eq!(context.fault, 0, "the call ran: {:?}", runtime.refusal());
        assert_eq!(
            context.registers[0], 7,
            "the init function ran and its result came back"
        );
        assert_eq!(
            context.registers[30], 0,
            "and the return went to the instruction after the call, which cleared X30"
        );
    }

    #[test]
    fn the_thread_local_resolver_answers_with_its_own_descriptor() {
        // Two descriptors with two different arguments, both called through the same
        // resolver. The answer must be the argument of the descriptor the caller
        // handed over - so a stub that returned a constant passes the first call and
        // fails the second, which is what makes this a test of the computation rather
        // than of the call.
        let mut map = CodeMap::new();
        map.insert(
            crate::guest::elf::TLSDESC_RESOLVER,
            crate::guest::elf::tlsdesc_resolver_body(),
        )
        .expect("the resolver's own body");
        let runtime = TranslationRuntime::new(map);
        let mut memory = GuestMemory::new().expect("memory");
        let mut page = vec![0u8; 32];
        page[0..8].copy_from_slice(&crate::guest::elf::TLSDESC_RESOLVER.to_le_bytes());
        page[8..16].copy_from_slice(&0x28u64.to_le_bytes());
        page[16..24].copy_from_slice(&crate::guest::elf::TLSDESC_RESOLVER.to_le_bytes());
        page[24..32].copy_from_slice(&0x30u64.to_le_bytes());
        memory.map_region(0x5000, page).expect("the descriptors");
        for (descriptor, expected) in [(0x5000u64, 0x28u64), (0x5010, 0x30)] {
            let mut guest = context(&mut memory);
            guest.registers[0] = descriptor;
            let returned = runtime
                .call(crate::guest::elf::TLSDESC_RESOLVER, &mut guest)
                .expect("the resolver runs");
            assert_eq!(
                returned, expected,
                "the resolver returns the argument of the descriptor at {descriptor:#x}"
            );
        }
    }

    #[test]
    fn the_trace_carries_the_stack_pointer_each_body_was_entered_at() {
        // The caller pushes a frame, enters the callee on it, and comes back to
        // its continuation. The callee is reached through a register, so the
        // unit cannot carry it and the dispatcher has to enter it - which is
        // what makes this a chain of entries rather than one unit.
        let mut map = CodeMap::new();
        map.insert(
            0x2000,
            [0xd100_43ffu32, 0xd63f_0020] // sub sp, sp, #16; blr x1
                .iter()
                .flat_map(|word| word.to_le_bytes())
                .collect(),
        )
        .expect("the caller");
        map.insert(
            0x2008,
            [0x9100_43ffu32, 0x9280_001e, 0xd65f_03c0] // add sp, sp, #16; movn x30, #0 (the host frame); ret
                .iter()
                .flat_map(|word| word.to_le_bytes())
                .collect(),
        )
        .expect("the continuation");
        map.insert(
            0x2020,
            [0xd65f_03c0u32] // ret
                .iter()
                .flat_map(|word| word.to_le_bytes())
                .collect(),
        )
        .expect("the callee");
        let runtime = TranslationRuntime::new(map);
        let mut memory = GuestMemory::new().expect("memory");
        let make_context = context;
        let mut context = make_context(&mut memory);
        context.registers[1] = 0x2020;

        runtime.enable_trace(8);
        runtime
            .call(0x2000, &mut context)
            .expect("the chain returns a result");
        assert_eq!(
            context.fault,
            0,
            "the chain ran: {:?} at {:#x}",
            runtime.refusal(),
            context.fault_address
        );

        let entries = runtime.trace_entries();
        assert_eq!(
            entries.iter().map(|entry| entry.body).collect::<Vec<_>>(),
            vec![0x2000, 0x2020, 0x2008],
            "the caller, the callee it entered on its frame, and the continuation"
        );
        let (caller, callee, continuation) = (entries[0], entries[1], entries[2]);
        assert_ne!(caller.sp, 0, "the caller entered on a real stack: {caller}");
        assert_ne!(callee.sp, 0, "and so did the callee: {callee}");
        assert_ne!(
            caller.sp, callee.sp,
            "the caller pushed a frame before it entered the callee"
        );
        assert_eq!(
            callee.sp,
            caller.sp - 16,
            "the callee entered on the frame the caller had just pushed: {caller} then {callee}"
        );
        assert_eq!(
            continuation.sp, callee.sp,
            "and the continuation came back to the same frame: {continuation}"
        );
        assert_eq!(
            entries[0].to_string(),
            format!("{:#018x} sp={:#018x}", caller.body, caller.sp),
            "a printed entry carries the address and the stack pointer together"
        );
    }

    #[test]
    fn the_trace_records_the_bodies_a_run_entered_and_keeps_the_last_ones() {
        // Off by default, so a normal run pays one null check per entry; on, it
        // keeps the last N so a host can dump the path to a fault. The chain here
        // enters the caller, then the callee, then returns through the caller.
        let mut map = CodeMap::new();
        map.insert(
            0x1000,
            [0x9400_0004u32] // bl +0x10 -> 0x1010
                .iter()
                .flat_map(|word| word.to_le_bytes())
                .collect(),
        )
        .expect("the call");
        map.insert(
            0x1004,
            [0x9280_001eu32, 0xd65f_03c0] // movn x30, #0 (the host frame); ret
                .iter()
                .flat_map(|word| word.to_le_bytes())
                .collect(),
        )
        .expect("the return");
        map.insert(
            0x1010,
            [0xd280_0f60u32, 0xd65f_03c0] // mov x0, #123; ret
                .iter()
                .flat_map(|word| word.to_le_bytes())
                .collect(),
        )
        .expect("the callee");
        let runtime = TranslationRuntime::new(map);
        let mut memory = GuestMemory::new().expect("memory");
        let make_context = context;

        let mut quiet = make_context(&mut memory);
        runtime
            .call(0x1000, &mut quiet)
            .expect("the chain returns a result");
        assert!(
            runtime.trace().is_empty(),
            "nothing is recorded until a host asks for it"
        );

        runtime.enable_trace(2);
        let mut context = make_context(&mut memory);
        runtime
            .call(0x1000, &mut context)
            .expect("the chain returns a result");
        assert_eq!(context.fault, 0, "the chain ran: {:?}", runtime.refusal());
        // The closure carries the callee and the return address inside one
        // unit, so the dispatcher enters once; a second call enters once more.
        assert_eq!(
            runtime.trace(),
            vec![0x1000],
            "one entry per body the dispatcher entered"
        );
        let mut again = make_context(&mut memory);
        runtime
            .call(0x1000, &mut again)
            .expect("the chain returns a result");
        let mut third = make_context(&mut memory);
        runtime
            .call(0x1000, &mut third)
            .expect("the chain returns a result");
        assert_eq!(
            runtime.trace(),
            vec![0x1000, 0x1000],
            "and the trace keeps the last two entries, oldest first"
        );
    }

    #[test]
    fn a_return_to_an_unmapped_address_reports_that_address() {
        // A `ret` to an address no region holds: the dispatcher refuses it, and
        // the address the guest returned to is the one thing the caller needs.
        // Without a runtime the same fault is raised by the unit's own stub,
        // which now records the address too.
        let words: [u32; 2] = [0xd65f_03c0, 0xd65f_03c0]; // ret; ret
        let runtime = TranslationRuntime::new(map_of(0x1000, &words));
        let mut memory = GuestMemory::new().expect("memory");
        let make_context = context;
        let mut context = make_context(&mut memory);
        context.registers[30] = 0xdead_beef;
        // `resume`, not `call`: a chain root clears X30, and the point here is
        // what happens to a return address the guest already holds.
        runtime
            .resume(0x1000, &mut context)
            .expect_err("this run faults");
        assert_eq!(
            context.fault, CALL_TARGET_FAULT,
            "the return named an address no region holds"
        );
        assert_eq!(
            context.fault_address, 0xdead_beef,
            "and the fault carries that address"
        );
        assert_eq!(context.fault_address_valid, 1, "the address is valid");
    }

    #[test]
    fn an_indirect_branch_inside_a_unit_lands_on_the_body_it_names() {
        // The image's `br x16` inside a unit: the register's value is handed to
        // the dispatcher, which enters the body it names rather than the
        // translator guessing a target.
        let mut map = CodeMap::new();
        map.insert(
            0x1000,
            [0xd61f_0200u32, 0xd65f_03c0] // br x16; ret
                .iter()
                .flat_map(|word| word.to_le_bytes())
                .collect(),
        )
        .expect("the branching body");
        map.insert(
            0x1040,
            [0xd280_00a0u32, 0xd65f_03c0] // mov x0, #5; ret
                .iter()
                .flat_map(|word| word.to_le_bytes())
                .collect(),
        )
        .expect("the target body");
        let runtime = TranslationRuntime::new(map);
        let mut memory = GuestMemory::new().expect("memory");
        let make_context = context;

        let mut context = make_context(&mut memory);
        context.registers[16] = 0x1040;
        runtime
            .call(0x1000, &mut context)
            .expect("the chain returns a result");
        assert_eq!(context.fault, 0, "the hop ran: {:?}", runtime.refusal());
        assert_eq!(context.registers[0], 5, "it landed on the body it named");

        // A register naming the middle of a body is still refused by the entry
        // rule, which is the check that makes an unresolved branch safe.
        let mut refused = make_context(&mut memory);
        refused.registers[16] = 0x1004;
        runtime
            .call(0x1000, &mut refused)
            .expect_err("this run faults");
        assert_ne!(
            refused.fault, 0,
            "a mid-body target faults rather than being entered"
        );
        assert_eq!(
            refused.registers[0], 0,
            "and the instruction there did not run"
        );
    }

    #[test]
    fn the_guest_writes_its_thread_pointer_and_reads_back_what_it_wrote() {
        // `msr tpidr_el0, x0` then `mrs x1, tpidr_el0`: the image's
        // `__set_thread_area` at 0x265270 writes the guest's own thread pointer,
        // and the read form must answer with it rather than with the value the
        // emulator put in the context at entry.
        let words: [u32; 3] = [
            0xd51b_d040, // msr tpidr_el0, x0
            0xd53b_d041, // mrs x1, tpidr_el0
            0xd65f_03c0, // ret
        ];
        let runtime = TranslationRuntime::new(map_of(0x1000, &words));
        let mut memory = GuestMemory::new().expect("memory");
        let make_context = context;
        let mut context = make_context(&mut memory);
        context.thread_pointer = 0x1111_2222_3333_4444;
        context.registers[0] = 0xaaaa_bbbb_cccc_dddd;
        runtime
            .call(0x1000, &mut context)
            .expect("the chain returns a result");
        assert_eq!(context.fault, 0, "the pair ran: {:?}", runtime.refusal());
        assert_eq!(
            context.thread_pointer, 0xaaaa_bbbb_cccc_dddd,
            "the guest's write landed in the one copy the engine reads"
        );
        assert_eq!(
            context.registers[1], 0xaaaa_bbbb_cccc_dddd,
            "and the read form answers with the guest's value"
        );
    }

    #[test]
    fn the_thread_pointer_survives_a_call_boundary() {
        // The map splits the caller at its call site, as the loader does: the
        // call at 0x1000, its continuation at 0x1004, and a callee at 0x2000
        // that reads the thread pointer and returns it.
        let mut map = CodeMap::new();
        map.insert(0x1000, 0x9400_0400u32.to_le_bytes().to_vec())
            .expect("the call");
        // The continuation clears its return address and returns, which ends
        // the chain with the callee's value still in x0.
        // movn x30, #0 - the host frame - then ret: the caller's continuation
        // ends the chain.
        let continuation: Vec<u8> = [0x9280_001eu32, 0xd65f_03c0]
            .iter()
            .flat_map(|word| word.to_le_bytes())
            .collect();
        map.insert(0x1004, continuation)
            .expect("the caller's continuation");
        let callee: Vec<u8> = READ_THREAD_POINTER
            .iter()
            .flat_map(|word| word.to_le_bytes())
            .collect();
        map.insert(0x2000, callee).expect("the callee");
        let runtime = TranslationRuntime::new(map);
        let mut memory = GuestMemory::new().expect("guest memory");
        let mut context = context(&mut memory);
        context.thread_pointer = 0x7f00_0000_3000;

        assert_eq!(
            runtime
                .call(0x1000, &mut context)
                .expect("the chain returns a result"),
            0x7f00_0000_3000,
            "the callee reads the same thread pointer the caller's context carries"
        );
        assert_eq!(context.fault, 0, "the chain finished without a fault");
    }

    #[test]
    fn the_stack_pointer_is_where_the_logical_immediate_form_writes_it() {
        // `and sp, x0, #imm; ret`, the stack-alignment instruction a real
        // `_start` runs at entry: the result lands in the guest's sp, not in a
        // register slot, and x0 is untouched.
        let word = 0x927c_ec1fu32;
        let immediate = match crate::arm64::decode(word, 0).expect("decodes") {
            crate::arm64::Arm64Instruction::AndImmediate { immediate, .. } => immediate,
            other => panic!("expected AndImmediate, got {other:?}"),
        };
        let runtime = TranslationRuntime::new(map_of(0x1000, &[word, 0xd65f_03c0]));
        let mut memory = GuestMemory::new().expect("guest memory");
        let mut context = context(&mut memory);
        context.registers[0] = 0x1234_5678_9abc_def5;
        let entry_sp = context.sp;

        runtime
            .call(0x1000, &mut context)
            .expect("the chain returns a result");
        assert_eq!(
            context.sp,
            0x1234_5678_9abc_def5u64 & immediate,
            "the masked value is the guest's stack pointer"
        );
        assert_ne!(context.sp, entry_sp, "the stack pointer actually moved");
        assert_eq!(
            context.registers[0], 0x1234_5678_9abc_def5,
            "x0 is the source, not the destination"
        );
    }

    #[test]
    fn a_caller_set_entry_stack_pointer_is_what_both_backends_start_from() {
        // `mov x0, sp; ret`. The caller places its own frame and says where the
        // stack starts; the guest has to see that value, not the default.
        let body: Vec<u8> = [0x9100_03e0u32, 0xd65f_03c0]
            .iter()
            .flat_map(|word| word.to_le_bytes())
            .collect();
        let mut interpreter_memory = GuestMemory::new().expect("memory");
        let entry = interpreter_memory.stack_pointer() - 0x200;
        interpreter_memory
            .set_stack_pointer(entry)
            .expect("aligned and inside the stack");
        let function = crate::interpreter::ReferenceInterpreter::compile(&body).expect("body");
        let interpreted = function
            .execute_with_state([0; 6], &mut interpreter_memory, 100)
            .expect("the interpreter runs");
        assert_eq!(
            interpreted.result, entry,
            "the interpreter starts from the caller's SP"
        );
        assert_eq!(
            interpreted.sp, entry,
            "and leaves it there, since the body does not move it"
        );

        let mut map = crate::CodeMap::new();
        map.insert(0, body).expect("body");
        let runtime = TranslationRuntime::new(map);
        let mut memory = GuestMemory::new().expect("memory");
        let default_entry = memory.stack_pointer();
        memory
            .set_stack_pointer(entry)
            .expect("aligned and inside the stack");
        let make_context = context;
        let mut context = make_context(&mut memory);
        runtime
            .call(0, &mut context)
            .expect("the chain returns a result");
        assert_eq!(context.fault, 0, "the block did not fault");
        assert_eq!(
            context.registers[0], entry,
            "the translated block reads the caller's SP"
        );
        assert_ne!(
            context.registers[0], default_entry,
            "and not the default it replaced"
        );

        // A caller that sets nothing still gets the default.
        let mut untouched = GuestMemory::new().expect("memory");
        let default = untouched.stack_pointer();
        let mut untouched_context = make_context(&mut untouched);
        let runtime = TranslationRuntime::new(map_of(0x1000, &[0x9100_03e0, 0xd65f_03c0]));
        runtime
            .call(0x1000, &mut untouched_context)
            .expect("the chain returns a result");
        assert_eq!(
            untouched_context.registers[0], default,
            "no setter call leaves the default SP in place"
        );
    }

    #[test]
    fn adr_points_at_the_bytes_at_its_destination_and_not_at_a_constant() {
        // 0x1000: adr x0, #8      -> 0x1008
        // 0x1004: ret
        // 0x1008: movz x1, #0xbeef; ret
        // The computed address is checked by running the block it names: if the
        // arithmetic were wrong by a word the marker would not execute.
        let words = [0x1000_0040u32, 0xd65f_03c0, 0xd297_dde1, 0xd65f_03c0];
        let runtime = TranslationRuntime::new(map_of(0x1000, &words));
        let mut memory = GuestMemory::new().expect("memory");
        let make_context = context;
        let mut context = make_context(&mut memory);
        runtime
            .call(0x1000, &mut context)
            .expect("the chain returns a result");
        assert_eq!(context.fault, 0);
        assert_eq!(context.registers[0], 0x1008, "adr x0, #8 from 0x1000");

        let mut landed = make_context(&mut memory);
        runtime
            .call(0x1008, &mut landed)
            .expect("the chain returns a result");
        assert_eq!(
            landed.registers[1], 0xbeef,
            "the marker sits at the computed address"
        );

        // The interpreter agrees on the same body.
        let bytes: Vec<u8> = words.iter().flat_map(|word| word.to_le_bytes()).collect();
        let function =
            crate::interpreter::ReferenceInterpreter::compile_at(&bytes, 0x1000).expect("body");
        let mut interpreter_memory = GuestMemory::new().expect("memory");
        let state = function
            .execute_with_state([0; 6], &mut interpreter_memory, 100)
            .expect("interpreter runs");
        assert_eq!(
            state.result, 0x1008,
            "the interpreter computes the same address as the block"
        );
    }

    #[test]
    fn adrp_points_at_the_page_that_holds_the_marker() {
        // 0x5000: adrp x0, #-4096 -> 0x4000
        // 0x5004: ret
        // 0x4000: the marker word, as data.
        let marker = vec![0x44, 0x33, 0x22, 0x11, 0x88, 0x77, 0x66, 0x55];
        let mut memory = GuestMemory::new().expect("memory");
        memory.map_region(0x4000, marker.clone()).expect("marker");
        let runtime = TranslationRuntime::new(map_of(0x5000, &[0xf0ff_ffe0, 0xd65f_03c0]));
        let mut context = context(&mut memory);
        runtime
            .call(0x5000, &mut context)
            .expect("the chain returns a result");
        assert_eq!(context.fault, 0);
        assert_eq!(context.registers[0], 0x4000, "adrp x0, #-4096 from 0x5000");
        assert_eq!(
            memory
                .read_u64(context.registers[0])
                .expect("the page is mapped"),
            0x5566_7788_1122_3344,
            "the address the guest computed holds the bytes that were mapped there"
        );

        let bytes: Vec<u8> = [0xf0ff_ffe0u32, 0xd65f_03c0]
            .iter()
            .flat_map(|word| word.to_le_bytes())
            .collect();
        let function =
            crate::interpreter::ReferenceInterpreter::compile_at(&bytes, 0x5000).expect("body");
        let mut interpreter_memory = GuestMemory::new().expect("memory");
        interpreter_memory
            .map_region(0x4000, marker)
            .expect("marker");
        let state = function
            .execute_with_state([0; 6], &mut interpreter_memory, 100)
            .expect("interpreter runs");
        assert_eq!(
            state.result, 0x4000,
            "the interpreter computes the same page as the block"
        );
    }

    #[test]
    fn the_translator_and_the_interpreter_agree_on_the_extended_register_add() {
        // One body per option, run through both backends with the same inputs:
        // the engine's translation has to agree with the reference model on the
        // widening, the shift and the arithmetic, or the model cannot validate it.
        for option in 0..=7u32 {
            // The same instruction with the option field replaced, so every
            // widening is exercised on one encoding rather than on eight
            // hand-written words.
            let word = (0x8b21_cc42u32 & !(0b111 << 13)) | (option << 13);
            let body: Vec<u8> = [word, 0xd65f_03c0]
                .iter()
                .flat_map(|w| w.to_le_bytes())
                .collect();
            let mut interpreter_memory = GuestMemory::new().expect("memory");
            let function = crate::interpreter::ReferenceInterpreter::compile(&body)
                .unwrap_or_else(|error| panic!("{option}: the interpreter refuses: {error}"));
            let interpreted = function
                .execute_with_state([5, 0xffff_fff9, 0, 0, 0, 0], &mut interpreter_memory, 100)
                .unwrap_or_else(|error| panic!("{option}: the interpreter failed: {error}"))
                .registers[2];

            let mut map = crate::CodeMap::new();
            map.insert(0, body).expect("body");
            let runtime = TranslationRuntime::new(map);
            let mut memory = GuestMemory::new().expect("memory");
            let mut context = context(&mut memory);
            context.registers[0] = 5;
            context.registers[1] = 0xffff_fff9;
            let translated = runtime
                .call(0, &mut context)
                .expect("the chain returns a result");
            assert_eq!(context.fault, 0, "{option}: the block did not fault");
            assert_eq!(
                context.registers[2], interpreted,
                "{option}: the translated x2 must be what the interpreter's x2 is"
            );
            let _ = translated;
        }
    }

    #[test]
    fn a_post_index_register_offset_load_moves_the_base_and_the_offset_one_does_not() {
        // `ldrb w1, [x0], x2` then `ldrb w2, [x0, x3]`, with x2 = 1 and x3 = 1:
        // the first reads the byte at the base and advances it, the second reads
        // the byte after it and leaves the base where it is.
        let words = [0x3862_6401u32, 0x3863_6802, 0xd65f_03c0];
        let mut memory = GuestMemory::new().expect("memory");
        memory
            .map_region(0x20_0000, vec![0x11, 0x22, 0x33])
            .expect("data");
        let runtime = TranslationRuntime::new(map_of(0x1000, &words));
        let make_context = context;
        let mut context = make_context(&mut memory);
        context.registers[0] = 0x20_0000;
        context.registers[2] = 1;
        context.registers[3] = 1;
        runtime
            .call(0x1000, &mut context)
            .expect("the chain returns a result");
        assert_eq!(context.fault, 0, "the block did not fault");
        assert_eq!(
            context.registers[1], 0x11,
            "the post-index load read the base"
        );
        assert_eq!(context.registers[0], 0x20_0001, "and moved the base by one");
        assert_eq!(
            context.registers[2], 0x33,
            "the offset load read one past the moved base"
        );

        let bytes: Vec<u8> = words.iter().flat_map(|word| word.to_le_bytes()).collect();
        let function =
            crate::interpreter::ReferenceInterpreter::compile_at(&bytes, 0x1000).expect("body");
        let mut interpreter_memory = GuestMemory::new().expect("memory");
        interpreter_memory
            .map_region(0x20_0000, vec![0x11, 0x22, 0x33])
            .expect("data");
        let state = function
            .execute_with_state([0x20_0000, 0, 1, 1, 0, 0], &mut interpreter_memory, 100)
            .expect("the interpreter runs");
        assert_eq!(state.registers[1], 0x11);
        assert_eq!(state.registers[0], 0x20_0001);
        assert_eq!(state.registers[2], 0x33);
    }

    #[test]
    fn the_lowered_byte_vector_load_and_store_agree_with_the_interpreter() {
        // `str b0, [x1, #2]` then `ldr b1, [x1, #2]`: one byte out and back, with
        // the rest of the destination register zeroed by the load. The byte form
        // is opc 00 for the store and 01 for the load at size 00; the words here
        // were 0x3d80_0820 and 0x3dc0_0821, the 128-bit forms, because the
        // decoder's table had the widths one row out.
        let words: [u32; 3] = [0x3d00_0820, 0x3d40_0821, 0xd65f_03c0];
        let bytes: Vec<u8> = words.iter().flat_map(|word| word.to_le_bytes()).collect();
        let mut value = [0u8; 16];
        for (index, byte) in value.iter_mut().enumerate() {
            *byte = 0x40u8.wrapping_add(index as u8);
        }

        let mut memory = GuestMemory::new().expect("memory");
        memory.map_region(0x8000, vec![0; 16]).expect("scratch");
        memory.set_vector_register(0, value);
        let function =
            crate::interpreter::ReferenceInterpreter::compile_at(&bytes, 0x1000).expect("body");
        function
            .execute_with_state([0, 0x8000, 0, 0, 0, 0], &mut memory, 100)
            .expect("the interpreter runs");
        let expected = memory.vector_register(1);

        let mut memory = GuestMemory::new().expect("memory");
        memory.map_region(0x8000, vec![0; 16]).expect("scratch");
        memory.set_vector_register(0, value);
        let runtime = TranslationRuntime::new(map_of(0x1000, &words));
        let make_context = context;
        let mut context = make_context(&mut memory);
        context.registers[1] = 0x8000;
        runtime
            .call(0x1000, &mut context)
            .expect("the chain returns a result");
        assert_eq!(context.fault, 0, "the block did not fault");
        assert_eq!(
            memory.vector_register(1),
            expected,
            "the byte moved and the rest of the register is zeroed"
        );
        assert_eq!(
            memory.vector_register(1)[0],
            0x40,
            "the byte the guest stored"
        );
        assert_eq!(
            memory.vector_register(1)[1..],
            [0u8; 15],
            "the scalar load zeroed the rest"
        );
    }

    #[test]
    fn the_scalar_vector_pairs_move_their_width_and_zero_the_rest() {
        // `stp d0, d1, [x1, #16]` then `ldp d2, d3, [x1, #16]`, and the same
        // at the 32-bit width with no offset. The pairs carry 4, 8 and 16-byte
        // elements; the 128-bit one was the only width the translator took, and
        // the scalar widths were refused by `is_supported` with nothing to say
        // why.
        //
        // A scalar vector load zeroes the rest of the register, which is the
        // part a wrong move breaks silently, so each case asserts the bytes it
        // moved and the zeroes after them.
        for (store, load, width, base, offset) in [
            (0x6d01_0420u32, 0x6d41_0c22u32, 8usize, 0x8000u64, 16u64),
            (0x2d00_0420, 0x2d40_0c22, 4, 0x8000, 0),
        ] {
            let words: [u32; 3] = [store, load, 0xd65f_03c0];
            let bytes: Vec<u8> = words.iter().flat_map(|word| word.to_le_bytes()).collect();
            let mut first = [0u8; 16];
            let mut second = [0u8; 16];
            for index in 0..16usize {
                first[index] = 0x30u8.wrapping_add(index as u8);
                second[index] = 0x50u8.wrapping_add(index as u8);
            }

            let mut memory = GuestMemory::new().expect("memory");
            memory.map_region(0x8000, vec![0; 128]).expect("scratch");
            memory.set_vector_register(0, first);
            memory.set_vector_register(1, second);
            let function =
                crate::interpreter::ReferenceInterpreter::compile_at(&bytes, 0x1000).expect("body");
            let state = function
                .execute_with_state([0, base, 0, 0, 0, 0], &mut memory, 100)
                .expect("the interpreter runs");
            let expected_second = memory.vector_register(2);
            let expected_third = memory.vector_register(3);
            assert_eq!(
                expected_second[..width],
                first[..width],
                "the interpreter moved the first element at {width} bytes"
            );
            assert_eq!(
                expected_second[width..],
                vec![0u8; 16 - width],
                "the scalar load zeroed the rest of the first register"
            );
            assert_eq!(expected_third[..width], second[..width]);
            assert_eq!(
                state.registers[1], base,
                "the offset form does not write back"
            );

            let mut memory = GuestMemory::new().expect("memory");
            memory.map_region(0x8000, vec![0; 128]).expect("scratch");
            memory.set_vector_register(0, first);
            memory.set_vector_register(1, second);
            let runtime = TranslationRuntime::new(map_of(0x1000, &words));
            let make_context = context;
            let mut context = make_context(&mut memory);
            context.registers[1] = base;
            runtime
                .call(0x1000, &mut context)
                .expect("the chain returns a result");
            assert_eq!(context.fault, 0, "the block did not fault");
            assert_eq!(memory.vector_register(2), expected_second);
            assert_eq!(memory.vector_register(3), expected_third);
            // And the bytes themselves, at the address the offset names.
            assert_eq!(
                memory
                    .read_width(base + offset, width as u64)
                    .expect("the element"),
                u64::from_le_bytes({
                    let mut buffer = [0u8; 8];
                    buffer[..width].copy_from_slice(&first[..width]);
                    buffer
                }),
                "the store landed at base + {offset}"
            );
        }
    }

    #[test]
    fn every_variant_in_the_list_is_supported_and_lowered() {
        // A new instruction variant has to reach three lists: `is_supported`,
        // the lowering's dispatch, and the two block-worklist matches. Reaching
        // the last three and missing the first leaves the word readable and
        // un-emittable, and the symptom is a `NotLowered` refusal that looks
        // exactly like the feature never having been written. That cost three
        // separate runs in one week - the general `DUP`, the register-offset
        // form, and the pair - and each time the census found it, not a test.
        //
        // This list is the registry: one word per variant, asserted to decode
        // and to translate. A variant added to the dispatch without an entry in
        // `is_supported` fails here, on the person who added it, rather than two
        // commits later in a census. A variant added without a line here is not
        // covered - so adding a variant means adding its word.
        let cases: &[(u32, &str)] = &[
            (0x4e01_0420, "dup v0.16b, v1.b[0]"),
            (0x4e01_0c20, "dup v0.16b, w1"),
            (0x4e20_9801, "cmeq v1.16b, v0.16b, #0"),
            (0x0f0c_8422, "shrn v2.8b, v1.8h, #4"),
            (0x4c40_7040, "ld1 {v0.16b}, [x2]"),
            (0x4cdf_7040, "ld1 {v0.16b}, [x2], #16"),
            (0x4cc3_7040, "ld1 {v0.16b}, [x2], x3"),
            (0x3cc4_0c04, "ldr q4, [x0, #0x40]!"),
            (0x3dc0_0020, "ldr q0, [x1]"),
            (0x3cdf_0081, "ldur q1, [x4, #-0x10]"),
            (0xbc23_7800, "str s0, [x0, x3, lsl #2]"),
            (0xad40_0420, "ldp q0, q1, [x1]"),
            (0x6d41_0c22, "ldp d2, d3, [x1, #16]"),
            (0x2d40_0c22, "ldp s2, s3, [x1]"),
            (0x6e21_1c22, "eor v2.16b, v0.16b, v1.16b"),
            (0x6ea2_3c20, "cmhs v0.4s, v1.4s, v2.4s"),
        ];
        for (word, name) in cases {
            crate::arm64::decode(*word, 0)
                .unwrap_or_else(|error| panic!("{name} (0x{word:08x}) does not decode: {error}"));
            let runtime = TranslationRuntime::new(map_of(0x1000, &[*word, 0xd65f_03c0]));
            if let Err(error) = runtime.translates(0x1000) {
                panic!("{name} (0x{word:08x}) decodes and is not lowered: {error}");
            }
        }
    }

    #[test]
    fn the_128_bit_pair_applies_its_offset_in_the_plain_offset_form() {
        // `stp q2, q3, [x1, #-32]` then `ldp q0, q1, [x1, #-32]`. The offset is
        // the whole point: the lowering used to apply it only in the pre-index
        // form, so the plain offset form accessed at the base itself. The base
        // here is 0x8010 and the pair belongs at 0x7ff0, so an access at the
        // base would write at 0x8010 and the load would read the same wrong
        // place - a round trip cannot see that, which is why the bytes are read
        // out of guest memory at the address the offset names.
        let words: [u32; 3] = [0xad3f_0c22, 0xad7f_0420, 0xd65f_03c0];
        let bytes: Vec<u8> = words.iter().flat_map(|word| word.to_le_bytes()).collect();
        let mut second = [0u8; 16];
        let mut third = [0u8; 16];
        for index in 0..16usize {
            second[index] = 0x70u8.wrapping_add(index as u8);
            third[index] = 0x90u8.wrapping_add(index as u8);
        }

        let mut memory = GuestMemory::new().expect("memory");
        memory.map_region(0x7f00, vec![0; 512]).expect("scratch");
        memory.set_vector_register(2, second);
        memory.set_vector_register(3, third);
        let function =
            crate::interpreter::ReferenceInterpreter::compile_at(&bytes, 0x1000).expect("body");
        let state = function
            .execute_with_state([0, 0x8010, 0, 0, 0, 0], &mut memory, 100)
            .expect("the interpreter runs");
        let expected_first = memory.vector_register(0);
        let expected_second = memory.vector_register(1);
        assert_eq!(expected_first, second, "the interpreter loaded the pair");
        assert_eq!(expected_second, third);
        assert_eq!(
            state.registers[1], 0x8010,
            "the offset form does not write back"
        );

        let mut memory = GuestMemory::new().expect("memory");
        memory.map_region(0x7f00, vec![0; 512]).expect("scratch");
        memory.set_vector_register(2, second);
        memory.set_vector_register(3, third);
        let runtime = TranslationRuntime::new(map_of(0x1000, &words));
        let make_context = context;
        let mut context = make_context(&mut memory);
        context.registers[1] = 0x8010;
        runtime
            .call(0x1000, &mut context)
            .expect("the chain returns a result");
        assert_eq!(context.fault, 0, "the block did not fault");
        assert_eq!(memory.vector_register(0), expected_first);
        assert_eq!(memory.vector_register(1), expected_second);
        assert_eq!(context.registers[1], 0x8010);
        // And the bytes themselves, at the address the offset names.
        assert_eq!(
            memory.read_width(0x7ff0, 8).expect("the first half"),
            u64::from_le_bytes(second[..8].try_into().expect("eight bytes")),
            "the pair starts at base - 32, not at the base"
        );
        assert_eq!(
            memory.read_width(0x8000, 8).expect("the second element"),
            u64::from_le_bytes(third[..8].try_into().expect("eight bytes")),
            "the second element follows it"
        );
        assert_eq!(
            memory.read_width(0x8010, 8).expect("the base itself"),
            0,
            "nothing was written at the base"
        );
    }

    #[test]
    fn an_xzr_index_is_a_zero_offset_and_not_a_register() {
        // `str s0, [x0, xzr]` then the load back. `Rm` 31 is `xzr`, which the
        // architecture defines as an offset of zero; a backend that read it as
        // a real register would take the address from a register the guest
        // never wrote, which is a plausible wrong address rather than a fault.
        //
        // `x1` is seeded with a value that would move the address if it were
        // used, so a backend that treated 31 as `x1` cannot pass this.
        let words: [u32; 3] = [0xbc3f_6800, 0xbc7f_6801, 0xd65f_03c0];
        let bytes: Vec<u8> = words.iter().flat_map(|word| word.to_le_bytes()).collect();
        let mut stored = [0u8; 16];
        for (index, byte) in stored.iter_mut().enumerate() {
            *byte = 0x60u8.wrapping_add(index as u8);
        }

        let mut memory = GuestMemory::new().expect("memory");
        memory.map_region(0x8000, vec![0; 64]).expect("scratch");
        memory.set_vector_register(0, stored);
        let function =
            crate::interpreter::ReferenceInterpreter::compile_at(&bytes, 0x1000).expect("body");
        function
            .execute_with_state([0x8010, 0x18, 0, 0, 0, 0], &mut memory, 100)
            .expect("the interpreter runs");
        let expected = memory.vector_register(1);

        let mut memory = GuestMemory::new().expect("memory");
        memory.map_region(0x8000, vec![0; 64]).expect("scratch");
        memory.set_vector_register(0, stored);
        let runtime = TranslationRuntime::new(map_of(0x1000, &words));
        let make_context = context;
        let mut context = make_context(&mut memory);
        context.registers[0] = 0x8010;
        context.registers[1] = 0x18;
        runtime
            .call(0x1000, &mut context)
            .expect("the chain returns a result");
        assert_eq!(context.fault, 0, "the block did not fault");
        assert_eq!(memory.vector_register(1), expected, "both backends agree");
        assert_eq!(
            memory.vector_register(1)[..4],
            stored[..4],
            "the word at the base, with no index added"
        );
        // The address itself, read out of guest memory: a backend that used
        // `x1` would have written at 0x8028 instead, and a round trip alone
        // cannot tell those apart because both sides would be consistently
        // wrong.
        assert_eq!(
            memory.read_width(0x8010, 4).expect("the word at the base"),
            u64::from(u32::from_le_bytes([
                stored[0], stored[1], stored[2], stored[3]
            ])),
            "the store landed at the base, not at base + x1"
        );
        assert_eq!(
            memory
                .read_width(0x8028, 4)
                .expect("the word past the index"),
            0,
            "nothing was written where a misread xzr would have put it"
        );
    }

    #[test]
    fn the_vector_register_offset_form_scales_the_index_and_not_the_base() {
        // `str s0, [x0, x3, lsl #2]` then the load back: the address is
        // base + (index << 2), and a lowering that shifted the base instead
        // would be right only when the index is zero, so the index here is not
        // zero and the base is not aligned to the shift.
        //
        // Both backends run it: the interpreter first, then the translator, and
        // the two answers are compared rather than each being compared with the
        // test's own arithmetic.
        let words: [u32; 3] = [0xbc23_7800, 0xbc63_7801, 0xd65f_03c0];
        let bytes: Vec<u8> = words.iter().flat_map(|word| word.to_le_bytes()).collect();
        let mut memory = GuestMemory::new().expect("memory");
        memory.map_region(0x8000, vec![0; 64]).expect("scratch");
        let mut stored = [0u8; 16];
        for (index, byte) in stored.iter_mut().enumerate() {
            *byte = 0x40u8.wrapping_add(index as u8);
        }
        memory.set_vector_register(0, stored);
        // x0 = 0x8004, x3 = 7: the address is 0x8004 + 28 = 0x8020.
        let function =
            crate::interpreter::ReferenceInterpreter::compile_at(&bytes, 0x1000).expect("body");
        function
            .execute_with_state([0x8004, 0, 0, 7, 0, 0], &mut memory, 100)
            .expect("the interpreter runs");
        assert_eq!(
            memory.vector_register(1)[..4],
            stored[..4],
            "the word the guest stored at base + (index << 2)"
        );
        assert_eq!(
            memory.vector_register(1)[4..],
            [0u8; 12],
            "the scalar load zeroed the rest"
        );
        // The same words through the translator, from the same starting state.
        let mut memory = GuestMemory::new().expect("memory");
        memory.map_region(0x8000, vec![0; 64]).expect("scratch");
        memory.set_vector_register(0, stored);
        let runtime = TranslationRuntime::new(map_of(0x1000, &words));
        let make_context = context;
        let mut context = make_context(&mut memory);
        context.registers[0] = 0x8004;
        context.registers[3] = 7;
        runtime
            .call(0x1000, &mut context)
            .expect("the chain returns a result");
        assert_eq!(context.fault, 0, "the block did not fault");
        assert_eq!(
            memory.vector_register(1)[..4],
            stored[..4],
            "the translator stored at base + (index << 2) too"
        );
        assert_eq!(
            memory.vector_register(1)[4..],
            [0u8; 12],
            "the scalar load zeroed the rest"
        );
        assert_eq!(
            context.registers[0], 0x8004,
            "the base is unchanged: this form has no writeback"
        );
        assert_eq!(context.registers[3], 7, "the index register is unchanged");
    }

    #[test]
    fn the_unscaled_vector_forms_move_the_value_and_leave_the_base_alone() {
        // `LDUR`/`STUR (SIMD&FP)`: a signed byte offset and **no writeback at
        // all**. The pre-index form this engine already lowers moves the base,
        // so the assertion that matters here is not the value - a lowering that
        // reused the writeback path would still move the right bytes - but the
        // base register, which must be exactly where it was after both accesses.
        //
        // The store and the load use the same base and the same offset, so a
        // base that moved would put the load somewhere else and the round trip
        // would fail as well; both assertions are here because they fail for
        // different reasons.
        for (store, load, width, base, value) in [
            // stur q0, [x1, #-0x10] then ldur q1, [x1, #-0x10]
            (0x3c9f_0020u32, 0x3cdf_0021u32, 16usize, 0x8010u64, 0xa5u8),
            // stur s0, [x1, #-4] then ldur s1, [x1, #-4]
            (0xbc1f_c020, 0xbc5f_c021, 4, 0x8008, 0x5au8),
        ] {
            let words: [u32; 3] = [store, load, 0xd65f_03c0];
            let bytes: Vec<u8> = words.iter().flat_map(|word| word.to_le_bytes()).collect();
            let mut stored = [0u8; 16];
            for (index, byte) in stored.iter_mut().enumerate() {
                *byte = value.wrapping_add(index as u8);
            }

            let mut memory = GuestMemory::new().expect("memory");
            memory.map_region(0x8000, vec![0; 64]).expect("scratch");
            memory.set_vector_register(0, stored);
            let function =
                crate::interpreter::ReferenceInterpreter::compile_at(&bytes, 0x1000).expect("body");
            let state = function
                .execute_with_state([0, base, 0, 0, 0, 0], &mut memory, 100)
                .expect("the interpreter runs");
            let expected = memory.vector_register(1);
            assert_eq!(
                state.registers[1], base,
                "the interpreter left the {width}-byte base alone"
            );

            let mut memory = GuestMemory::new().expect("memory");
            memory.map_region(0x8000, vec![0; 64]).expect("scratch");
            memory.set_vector_register(0, stored);
            let runtime = TranslationRuntime::new(map_of(0x1000, &words));
            let make_context = context;
            let mut context = make_context(&mut memory);
            context.registers[1] = base;
            runtime
                .call(0x1000, &mut context)
                .expect("the chain returns a result");
            assert_eq!(context.fault, 0, "the {width}-byte block did not fault");
            assert_eq!(
                memory.vector_register(1),
                expected,
                "the {width}-byte round trip matches the interpreter"
            );
            assert_eq!(
                memory.vector_register(1)[..width],
                stored[..width],
                "the {width}-byte lane the guest stored"
            );
            assert_eq!(
                memory.vector_register(1)[width..],
                vec![0u8; 16 - width],
                "the scalar load zeroed the rest"
            );
            assert_eq!(
                context.registers[1], base,
                "the translator left the {width}-byte base alone: this form has no writeback"
            );
        }
    }

    #[test]
    fn the_lowered_vector_loads_and_stores_agree_with_the_interpreter_at_every_width() {
        // The same one-lane round trip at the halfword, word and doubleword
        // widths. The scalar load zeroes the rest of the register at every
        // width, which is the part a wrong `movzx` would break silently.
        // `size` names the width and `opc` only says store, load or the 128-bit
        // form. The immediate is scaled by the width, so the same imm12 of 2 is a
        // different address at each size: the offsets below are 2, 4, 8, 16 and
        // 32, and each case asserts its lane at the width it moved rather than at
        // a fixed position.
        for (store, width) in [
            (0x3d00_0820u32, 1usize), // str b0, [x1, #2]
            (0x7d00_0820, 2),         // str h0, [x1, #4]
            (0xbd00_0820, 4),         // str s0, [x1, #8]
            (0xfd00_0820, 8),         // str d0, [x1, #0x10]
            (0x3d80_0820, 16),        // str q0, [x1, #0x20]
        ] {
            let words: [u32; 3] = [
                store,
                store | 0x0040_0001, // the load, into the next register, same width and offset
                0xd65f_03c0,
            ];
            let bytes: Vec<u8> = words.iter().flat_map(|word| word.to_le_bytes()).collect();
            let mut value = [0u8; 16];
            for (index, byte) in value.iter_mut().enumerate() {
                *byte = 0x30u8.wrapping_add(index as u8);
            }

            let mut memory = GuestMemory::new().expect("memory");
            memory.map_region(0x8000, vec![0; 64]).expect("scratch");
            memory.set_vector_register(0, value);
            let function =
                crate::interpreter::ReferenceInterpreter::compile_at(&bytes, 0x1000).expect("body");
            function
                .execute_with_state([0, 0x8000, 0, 0, 0, 0], &mut memory, 100)
                .expect("the interpreter runs");
            let expected = memory.vector_register(1);

            let mut memory = GuestMemory::new().expect("memory");
            memory.map_region(0x8000, vec![0; 64]).expect("scratch");
            memory.set_vector_register(0, value);
            let runtime = TranslationRuntime::new(map_of(0x1000, &words));
            let make_context = context;
            let mut context = make_context(&mut memory);
            context.registers[1] = 0x8000;
            runtime
                .call(0x1000, &mut context)
                .expect("the chain returns a result");
            assert_eq!(context.fault, 0, "the {width}-byte block did not fault");
            assert_eq!(
                memory.vector_register(1),
                expected,
                "the {width}-byte round trip matches the interpreter"
            );
            assert_eq!(
                memory.vector_register(1)[..width],
                value[..width],
                "the {width}-byte lane the guest stored"
            );
            assert_eq!(
                memory.vector_register(1)[width..],
                vec![0u8; 16 - width],
                "the scalar load zeroed the rest"
            );
        }
    }

    #[test]
    fn the_lowered_three_same_operations_agree_with_the_interpreter() {
        // DUP to seed v0, then eor, orr, and, add, sub, cmeq, sqadd and uqadd,
        // each reading v0 and v2 and writing v3, so every one of them sees a
        // non-zero, non-uniform source. The logical three are selected by the
        // size field: size 00 with U=1 is EOR, size 10 with U=0 is ORR, size 00
        // with U=0 is AND. The words here were 0x4e22_1c23 ("eor"), 0x6e22_1c23
        // ("orr") and 0x4e22_3c23 ("and"), which are AND, EOR and CMGE - the
        // third of those is not a logical operation at all.
        let words: [u32; 10] = [
            0x4e01_0c20,
            0x6e22_1c23,
            0x4ea2_1c23,
            0x4e22_1c23,
            0x4e22_8423,
            0x6e22_8423,
            0x6e22_8c23,
            0x4e22_0c23,
            0x6e22_0c23,
            0xd65f_03c0,
        ];
        let bytes: Vec<u8> = words.iter().flat_map(|word| word.to_le_bytes()).collect();
        let mut source = [0u8; 16];
        source[0] = 0xab;
        let mut other = [0u8; 16];
        for (index, byte) in other.iter_mut().enumerate() {
            *byte = 0x30u8.wrapping_add(index as u8 * 7);
        }

        let mut memory = GuestMemory::new().expect("memory");
        memory.set_vector_register(1, source);
        memory.set_vector_register(2, other);
        let function =
            crate::interpreter::ReferenceInterpreter::compile_at(&bytes, 0x1000).expect("body");
        function
            .execute_with_state([0; 6], &mut memory, 100)
            .expect("the interpreter runs");
        let expected: Vec<[u8; 16]> = (0..4).map(|index| memory.vector_register(index)).collect();

        let mut memory = GuestMemory::new().expect("memory");
        memory.set_vector_register(1, source);
        memory.set_vector_register(2, other);
        let runtime = TranslationRuntime::new(map_of(0x1000, &words));
        let make_context = context;
        let mut context = make_context(&mut memory);
        runtime
            .call(0x1000, &mut context)
            .expect("the chain returns a result");
        assert_eq!(context.fault, 0, "the block did not fault");
        for (index, want) in expected.iter().enumerate() {
            assert_eq!(
                memory.vector_register(index),
                *want,
                "v{index} must match the interpreter's"
            );
        }
    }

    #[test]
    fn the_lowered_simd_operations_agree_with_the_interpreter() {
        // `dup v0.16b, w1`, `eor v2.16b, v0.16b, v3.16b`, `add v4.8h, v0.8h,
        // v3.8h` and the 64-bit `dup v5.8b, w1`, which must leave the upper half
        // of v5 as the guest had it.
        let words: [u32; 3] = [0x4e01_0c20, 0x0e01_0c25, 0xd65f_03c0];

        let bytes: Vec<u8> = words.iter().flat_map(|word| word.to_le_bytes()).collect();
        let mut source = [0u8; 16];
        source[0] = 0xab;
        let mut other = [0u8; 16];
        for (index, byte) in other.iter_mut().enumerate() {
            *byte = index as u8;
        }

        let mut memory = GuestMemory::new().expect("memory");
        memory.set_vector_register(1, source);
        memory.set_vector_register(3, other);
        memory.set_vector_register(5, [0x77; 16]);
        let function =
            crate::interpreter::ReferenceInterpreter::compile_at(&bytes, 0x1000).expect("body");
        function
            .execute_with_state([0; 6], &mut memory, 100)
            .expect("the interpreter runs");
        let expected: Vec<[u8; 16]> = (0..6).map(|index| memory.vector_register(index)).collect();

        let mut memory = GuestMemory::new().expect("memory");
        memory.set_vector_register(1, source);
        memory.set_vector_register(3, other);
        memory.set_vector_register(5, [0x77; 16]);
        let runtime = TranslationRuntime::new(map_of(0x1000, &words));
        let make_context = context;
        let mut context = make_context(&mut memory);
        runtime
            .call(0x1000, &mut context)
            .expect("the chain returns a result");
        assert_eq!(context.fault, 0, "the block did not fault");
        for (index, want) in expected.iter().enumerate() {
            assert_eq!(
                memory.vector_register(index),
                *want,
                "v{index} must match the interpreter's"
            );
        }
        assert_eq!(
            memory.vector_register(5)[8..],
            [0x77; 8],
            "the 64-bit form left the upper half alone"
        );
    }

    #[test]
    fn the_unscaled_byte_accesses_agree_across_both_backends() {
        // `ldurb w1, [x0, #-1]` over a mapped byte, `ldursb x2, [x0, #-1]` of a
        // byte with the top bit set, and `sturb w3, [x0], #1` which moves the
        // base. The three are what a byte-at-a-time string scan is made of.
        let words = [0x385f_f001u32, 0x389f_f002, 0x3800_1403, 0xd65f_03c0];
        let mut memory = GuestMemory::new().expect("memory");
        memory
            .map_region(0x20_0000, vec![0xff, 0x00, 0x00])
            .expect("data");
        let runtime = TranslationRuntime::new(map_of(0x1000, &words));
        let make_context = context;
        let mut context = make_context(&mut memory);
        context.registers[0] = 0x20_0001;
        context.registers[3] = 0xab;
        runtime
            .call(0x1000, &mut context)
            .expect("the chain returns a result");
        assert_eq!(context.fault, 0, "the block did not fault");
        assert_eq!(
            context.registers[1], 0xff,
            "the unsigned byte load zero-extends"
        );
        assert_eq!(
            context.registers[2],
            u64::MAX,
            "the signed byte load sign-extends 0xff to all ones"
        );
        assert_eq!(
            context.registers[0], 0x20_0002,
            "post-index moved the base by one"
        );
        assert_eq!(
            memory.read_width(0x20_0001, 1).expect("the store landed"),
            0xab,
            "a post-index store writes at the base and then moves it"
        );

        let bytes: Vec<u8> = words.iter().flat_map(|word| word.to_le_bytes()).collect();
        let function =
            crate::interpreter::ReferenceInterpreter::compile_at(&bytes, 0x1000).expect("body");
        let mut interpreter_memory = GuestMemory::new().expect("memory");
        interpreter_memory
            .map_region(0x20_0000, vec![0xff, 0x00, 0x00])
            .expect("data");
        let state = function
            .execute_with_state([0x20_0001, 0, 0, 0xab, 0, 0], &mut interpreter_memory, 100)
            .expect("the interpreter runs");
        assert_eq!(state.registers[1], 0xff);
        assert_eq!(state.registers[2], u64::MAX);
        assert_eq!(state.registers[0], 0x20_0002);
        assert_eq!(
            interpreter_memory
                .read_width(0x20_0001, 1)
                .expect("the store landed"),
            0xab,
            "a post-index store writes at the base and then moves it"
        );
    }

    #[test]
    fn a_conditional_branch_to_the_middle_of_a_carried_body_runs() {
        // The reporter's bytes: a `cbnz`/`cbnz` pair in the body at 0x210250
        // jumping to 0x2102ac, which is 0x24 bytes into the body at 0x210288 and
        // is not that body's first instruction. Both bodies are carried by the
        // unit, so the target must be a block of its own rather than a trip
        // through the dispatcher, which refuses a mid-body entry.
        let mut map = CodeMap::new();
        map.insert(
            0x21_0250,
            [
                0xb500_02e0u32, // cbnz x0, +0x5c -> 0x2102ac
                0x7940_0e63,    // ldrh w3, [x19, #6]
                0x3500_02a3,    // cbnz x3, +0x54 -> 0x2102ac
                0x5280_0123,    // mov w3, #9
                0xd65f_03c0,    // ret
            ]
            .iter()
            .flat_map(|word| word.to_le_bytes())
            .collect(),
        )
        .expect("the branching body");
        let mut target_body = vec![0xd280_0000u32; 9];
        target_body.push(0xd280_0060); // mov x0, #3   <- 0x2102ac
        target_body.push(0xd65f_03c0); // ret
        map.insert(
            0x21_0288,
            target_body
                .iter()
                .flat_map(|word| word.to_le_bytes())
                .collect(),
        )
        .expect("the target body");
        let runtime = TranslationRuntime::new(map);
        let mut memory = GuestMemory::new().expect("memory");
        let make_context = context;
        let mut context = make_context(&mut memory);
        // 0xb50002e0 is `cbnz x0`, so a non-zero x0 takes it.
        context.registers[0] = 1;
        runtime
            .call(0x21_0250, &mut context)
            .expect("the chain returns a result");
        assert_eq!(context.fault, 0, "the branch to a mid-body target ran");
        assert_eq!(
            context.registers[0], 3,
            "and landed on the instruction at 0x2102ac, not the body's start"
        );
    }

    #[test]
    fn a_branch_to_a_mid_body_address_no_fallthrough_reaches_runs() {
        // The reported shape exactly: the branch at 0x210250 reaches 0x2102ac,
        // and inside its own body nothing reaches that instruction - the
        // unconditional branch at 0x2102a8 jumps past it to the `ret`. A
        // reachability walk seeded only at the body's first instruction never
        // marks it, so it never became a leader and no label was emitted, even
        // though the unit carried the body and the branch named it.
        let mut map = CodeMap::new();
        map.insert(
            0x21_0250,
            [0xb500_02e0u32, 0xd65f_03c0] // cbnz x0, +0x5c -> 0x2102ac
                .iter()
                .flat_map(|word| word.to_le_bytes())
                .collect(),
        )
        .expect("the branching body");
        let mut target_body = vec![0xd280_0000u32; 8]; // mov x0, #0, eight times
        target_body.push(0x1400_0002); // b +0x8 -> 0x2102b0, past the target
        target_body.push(0xd280_0060); // mov x0, #3   <- 0x2102ac, branch-only
        target_body.push(0xd65f_03c0); // ret
        map.insert(
            0x21_0288,
            target_body
                .iter()
                .flat_map(|word| word.to_le_bytes())
                .collect(),
        )
        .expect("the target body");
        let runtime = TranslationRuntime::new(map);
        let mut memory = GuestMemory::new().expect("memory");
        let make_context = context;
        let mut context = make_context(&mut memory);
        context.registers[0] = 1;
        runtime
            .call(0x21_0250, &mut context)
            .expect("the chain returns a result");
        assert_eq!(context.fault, 0, "the branch ran: {:?}", runtime.refusal());
        assert_eq!(
            context.registers[0], 3,
            "and landed on 0x2102ac, which only the branch reaches"
        );
    }

    #[test]
    fn the_sixteen_byte_bridge_moves_one_element_and_reports_the_byte_that_faulted() {
        // One element, one call. A pair of eight-byte accesses dressed as one
        // would write the first half and fault on the second, leaving the guest
        // a torn element; this writes sixteen bytes or none of them and names
        // the byte the fault landed on.
        let mut guest = GuestMemory::new().expect("memory");
        guest.map_region(0x8000, vec![0; 16]).expect("scratch");
        let make_context = context;
        let mut ctx = make_context(&mut guest);
        let context_pointer: *mut GuestContext = &mut ctx;
        let memory_pointer: *mut GuestMemory = ctx.memory;

        let mut written = [0u8; 16];
        for (index, byte) in written.iter_mut().enumerate() {
            *byte = 0xa0u8.wrapping_add(index as u8);
        }
        crate::translator::write_memory_helper16b(
            context_pointer,
            memory_pointer,
            0x8000,
            written.as_ptr(),
        );
        assert_eq!(ctx.fault, 0, "sixteen bytes went out");

        let mut read_back = [0u8; 16];
        crate::translator::read_memory_helper16b(
            context_pointer,
            memory_pointer,
            0x8000,
            read_back.as_mut_ptr(),
        );
        assert_eq!(ctx.fault, 0, "sixteen bytes came back");
        assert_eq!(read_back, written, "the element round-tripped whole");

        // The same read at an address whose eleventh byte is outside the region:
        // the fault names that byte, not the element's first one.
        ctx.fault = 0;
        ctx.fault_address = 0;
        crate::translator::read_memory_helper16b(
            context_pointer,
            memory_pointer,
            0x8006,
            read_back.as_mut_ptr(),
        );
        assert_ne!(ctx.fault, 0, "the read ran off the region");
        assert_eq!(
            ctx.fault_address, 0x8010,
            "the fault names the first byte past the region, not the element's start"
        );
    }

    #[test]
    fn the_lowered_shifted_subtraction_reads_rn_31_as_the_zero_register() {
        // The image's word at 0x25e6b0: 0xcb01_03e1, which is `neg x1, x1` -
        // `sub x1, xzr, x1` in the shifted-register variant, where a field of 31
        // is the zero register in every position. Reading 31 as the stack
        // pointer here made it `sp - x1`, and the stack pointer is deliberately
        // not zero in this context, so the two readings cannot agree.
        let words: [u32; 2] = [0xcb01_03e1, 0xd65f_03c0]; // neg x1, x1; ret
        let runtime = TranslationRuntime::new(map_of(0x1000, &words));
        let mut memory = GuestMemory::new().expect("memory");
        let make_context = context;
        let mut context = make_context(&mut memory);
        let sp = context.sp;
        assert_ne!(sp, 0, "the fixture must not be able to pass on a zero SP");
        context.registers[1] = 0x10;
        runtime
            .call(0x1000, &mut context)
            .expect("the chain returns a result");
        assert_eq!(
            context.fault,
            0,
            "the subtraction ran: {:?}",
            runtime.refusal()
        );
        assert_eq!(
            context.registers[1],
            0u64.wrapping_sub(0x10),
            "the result is zero minus x1, not the stack pointer minus x1"
        );
        assert_eq!(
            context.sp, sp,
            "the subtraction leaves the stack pointer alone"
        );
    }

    #[test]
    fn the_indexed_vector_pair_writes_the_base_back_and_moves_the_elements() {
        // The image's own word, 0xad820060, is `stp q0, q0, [x3, #64]!`: a
        // pre-index store, so the base moves before the access and the elements
        // land at base + 64. The image shows the offset form two instructions
        // earlier, so both forms are exercised here against the same register.
        //
        // The first word is `stp q0, q0, [x3, #32]`, not `[x3]`: its imm7 is 2,
        // which scales to 32 at the 128-bit width. This test used to assert that
        // the offset form wrote at the base, and that assertion held only
        // because the lowering dropped the offset in this form - the bug fixed
        // in the commit that added the body at `0xa3300`. The word was right and
        // the expectation had been written from the lowering instead of from the
        // encoding.
        let words: [u32; 3] = [
            0xad01_0060, // stp q0, q0, [x3, #32]  (offset form)
            0xad82_0060, // stp q0, q0, [x3, #64]! (pre-index)
            0xd65f_03c0, // ret
        ];
        let mut pattern = [0u8; 16];
        for (index, byte) in pattern.iter_mut().enumerate() {
            *byte = 0x20u8.wrapping_add(index as u8);
        }
        let mut memory = GuestMemory::new().expect("memory");
        memory.map_region(0x8000, vec![0; 128]).expect("scratch");
        memory.set_vector_register(0, pattern);
        let runtime = TranslationRuntime::new(map_of(0x1000, &words));
        let make_context = context;
        let mut context = make_context(&mut memory);
        context.registers[3] = 0x8000;
        runtime
            .call(0x1000, &mut context)
            .expect("the chain returns a result");
        assert_eq!(context.fault, 0, "the pair ran: {:?}", runtime.refusal());
        assert_eq!(
            context.registers[3], 0x8040,
            "the base moved by the offset, which is what pre-index means"
        );
        assert_eq!(
            memory.read_width(0x8020, 8).expect("the first element"),
            u64::from_le_bytes(pattern[..8].try_into().expect("eight bytes")),
            "the offset form wrote at base + 32"
        );
        assert_eq!(
            memory.read_width(0x8000, 8).expect("the base itself"),
            0,
            "and nothing at the base, which is where it used to go"
        );
        assert_eq!(
            memory.read_width(0x8040, 8).expect("the pre-index element"),
            u64::from_le_bytes(pattern[..8].try_into().expect("eight bytes")),
            "and the pre-index form wrote at base + 64"
        );
    }

    #[test]
    fn the_lowered_data_cache_zero_clears_one_line_and_no_more() {
        // `dc zva, x0` at 0x8000: the whole line goes and the byte after it
        // stays. The line is the size the guest is told by CTR_EL0 and
        // DCZID_EL0, which is the same constant the lowering uses.
        let words: [u32; 2] = [0xd50b_7423, 0xd65f_03c0]; // dc zva, x3; ret
        let mut memory = GuestMemory::new().expect("memory");
        memory
            .map_region(0x8000, vec![0xff; crate::arm64::CACHE_LINE_BYTES + 1])
            .expect("scratch");
        let runtime = TranslationRuntime::new(map_of(0x1000, &words));
        let make_context = context;
        let mut context = make_context(&mut memory);
        context.registers[3] = 0x8000;
        runtime
            .call(0x1000, &mut context)
            .expect("the chain returns a result");
        assert_eq!(context.fault, 0, "the zeroing ran: {:?}", runtime.refusal());
        assert_eq!(
            memory.read_width(0x8000, 8).expect("the line"),
            0,
            "the first eight bytes of the line are zero"
        );
        assert_eq!(
            memory
                .read_width(0x8000 + crate::arm64::CACHE_LINE_BYTES as u64 - 8, 8)
                .expect("the end of the line"),
            0,
            "and so is the last eight"
        );
        assert_eq!(
            memory
                .read_width(0x8000 + crate::arm64::CACHE_LINE_BYTES as u64, 1)
                .expect("past the line"),
            0xff,
            "the byte past the line is untouched"
        );
    }

    #[test]
    fn a_conditional_compare_writes_the_flags_either_way() {
        // The condition selects which flags land: the comparison's when it
        // holds, the instruction's own four bits when it does not.
        //
        // This test used to read `0x7a410804` as `ccmn w0, w1, #4, eq`, the
        // register form adding two registers, and expected the flags of a sum.
        // It is the immediate form - bits 11..10 are `10` - and bit 30 set makes
        // it `ccmp w0, #1, #4, eq`, which subtracts. The expectations below are
        // the architectural ones, and the change is a fix to the decode and the
        // lowering rather than a relaxation of the test.
        let cases: [(u32, [u64; 2], u64, u64); 3] = [
            // ccmp w0, #1, #4, eq with Z set: 0xffffffff - 1 = 0xfffffffe, which
            // borrows nothing, so C stays set and N is set.
            (0x7a41_0804, [0xffff_ffff, 1], 0b0100, 0b1010),
            // The same word with Z clear: eq does not hold, so the flags take the
            // instruction's own 4.
            (0x7a41_0804, [0xffff_ffff, 1], 0b0000, 0b0100),
            // ccmn w0, w1, #2, eq - the register form - with Z set and both
            // operands zero: 0 + 0 is zero, so Z stays set and nothing carries.
            (0x3a41_0002, [0, 0], 0b0100, 0b0100),
        ];
        for (word, operands, flags_in, expected) in cases {
            let words = [word, 0xd65f_03c0];
            let runtime = TranslationRuntime::new(map_of(0x1000, &words));
            let mut memory = GuestMemory::new().expect("memory");
            let make_context = context;
            let mut context = make_context(&mut memory);
            context.registers[0] = operands[0];
            context.registers[1] = operands[1];
            context.flags = flags_in;
            runtime
                .call(0x1000, &mut context)
                .expect("the chain returns a result");
            assert_eq!(
                context.fault,
                0,
                "{word:#010x} ran: {:?}",
                runtime.refusal()
            );
            assert_eq!(
                context.flags, expected,
                "{word:#010x} with flags in {flags_in:#06b}"
            );
        }
    }

    #[test]
    fn the_lowered_vector_pair_moves_sixteen_bytes_per_register_from_a_misaligned_address() {
        // `stp q0, q1, [x1]` then `ldp q2, q3, [x1]`, with x1 one byte past the
        // region's start: the element is deliberately misaligned, so an aligned
        // SSE form added to the lowering later fails here instead of crashing a
        // host. The reference interpreter refuses the pair, so the expected
        // bytes are the ones the guest stored.
        let words: [u32; 3] = [
            0xad00_0420, // stp q0, q1, [x1]
            0xad40_0c22, // ldp q2, q3, [x1]
            0xd65f_03c0, // ret
        ];
        let mut first = [0u8; 16];
        let mut second = [0u8; 16];
        for index in 0..16 {
            first[index] = 0x10u8.wrapping_add(index as u8);
            second[index] = 0x80u8.wrapping_sub(index as u8);
        }

        let mut memory = GuestMemory::new().expect("memory");
        memory.map_region(0x8000, vec![0; 64]).expect("scratch");
        memory.set_vector_register(0, first);
        memory.set_vector_register(1, second);
        let runtime = TranslationRuntime::new(map_of(0x1000, &words));
        let make_context = context;
        let mut context = make_context(&mut memory);
        context.registers[1] = 0x8001;
        runtime
            .call(0x1000, &mut context)
            .expect("the chain returns a result");
        assert_eq!(context.fault, 0, "the pair ran: {:?}", runtime.refusal());
        assert_eq!(
            memory.vector_register(2),
            first,
            "the first element came back whole from a misaligned address"
        );
        assert_eq!(
            memory.vector_register(3),
            second,
            "and the second element too"
        );
    }

    #[test]
    fn a_branch_across_a_split_to_an_instruction_no_fallthrough_reaches_runs() {
        // The smallest statement of the bug, from the reporter: `cbz w0, over`
        // is the only edge that reaches `over`, the unconditional `b skip` in
        // front of it means nothing in that body falls through to `over`, and
        // the bodies are split at the supervisor calls - so `over` is in the
        // middle of a body, not at its start. A reachability walk seeded only at
        // each body's first instruction marks it unreachable, so it never
        // becomes a leader, no label is emitted, and the run refuses the branch.
        let mut map = CodeMap::new();
        map.insert(
            0x1000,
            [
                0x5280_0000u32, // mov w0, #0
                0x3400_00a0,    // cbz w0, +0x14 -> 0x1018 (over)
                0xd280_0ba8,    // mov x8, #93
                0xd280_0000,    // mov x0, #0
                0xd400_0001,    // svc #0
            ]
            .iter()
            .flat_map(|word| word.to_le_bytes())
            .collect(),
        )
        .expect("the branching body");
        map.insert(
            0x1014,
            [
                0x1400_0004u32, // b +0x10 -> 0x1024 (skip)
                0xd280_00a0,    // over: mov x0, #5, reached only by the branch
                0xd280_0ba8,    // mov x8, #93
                0xd400_0001,    // svc #0
            ]
            .iter()
            .flat_map(|word| word.to_le_bytes())
            .collect(),
        )
        .expect("the body holding over in its middle");
        map.insert(
            0x1024,
            [
                0xd280_0120u32, // skip: mov x0, #9
                0xd280_0ba8,    // mov x8, #93
                0xd400_0001,    // svc #0
            ]
            .iter()
            .flat_map(|word| word.to_le_bytes())
            .collect(),
        )
        .expect("the body holding skip");
        let runtime = TranslationRuntime::new(map);
        let mut memory = GuestMemory::new().expect("memory");
        let make_context = context;
        let mut context = make_context(&mut memory);
        runtime
            .call(0x1000, &mut context)
            .expect_err("this run faults");
        assert_eq!(
            context.fault,
            EXCEPTION_FAULT,
            "the branch ran and stopped at a supervisor call: {:?}",
            runtime.refusal()
        );
        assert_eq!(context.registers[0], 5, "it landed on over, not on skip");
        assert_eq!(context.registers[8], 93, "and stopped at over's svc");
    }

    #[test]
    fn a_conditional_branch_into_the_middle_of_another_body_runs() {
        // The second reported word: `b.ne` at 0x210214 naming 0x2102a4, which is
        // 0x1c bytes into the body at 0x210288.
        let mut map = CodeMap::new();
        map.insert(
            0x21_0210,
            [
                0xf100_041fu32, // cmp x0, #1
                0x5400_0481,    // b.ne +0x90 -> 0x2102a4
                0xd280_0021,    // mov x1, #1
                0xd65f_03c0,    // ret
            ]
            .iter()
            .flat_map(|word| word.to_le_bytes())
            .collect(),
        )
        .expect("the branching body");
        let mut target_body = vec![0xd280_0000u32; 7];
        target_body.push(0xd280_00e1); // mov x1, #7   <- 0x2102a4
        target_body.push(0xd65f_03c0); // ret
        map.insert(
            0x21_0288,
            target_body
                .iter()
                .flat_map(|word| word.to_le_bytes())
                .collect(),
        )
        .expect("the target body");
        let runtime = TranslationRuntime::new(map);
        let mut memory = GuestMemory::new().expect("memory");
        let make_context = context;
        let mut context = make_context(&mut memory);
        // 0x54000481 is `b.ne`, and `cmp x0, #1` with x0 = 0 clears Z, so the
        // branch is taken.
        context.registers[0] = 0;
        runtime
            .call(0x21_0210, &mut context)
            .expect("the chain returns a result");
        assert_eq!(context.fault, 0, "the branch into the mid-body target ran");
        assert_eq!(
            context.registers[1], 7,
            "and landed on the instruction at 0x2102a4"
        );
    }

    #[test]
    fn a_resume_may_enter_in_the_middle_of_a_body_and_a_guest_return_may_not() {
        // One body, entered in the middle. The address comes from the host's own
        // attribution of the supervisor call it answered, so it is not the case
        // the entry rule protects against - that rule is about an address the
        // guest computed.
        let words = [0xd280_0020u32, 0xd280_0040, 0xd65f_03c0];
        let runtime = TranslationRuntime::new(map_of(0x1000, &words));
        let mut memory = GuestMemory::new().expect("memory");
        let make_context = context;
        let mut context = make_context(&mut memory);
        // The host is continuing a chain whose root frame it owns, so X30 holds
        // the host frame and the body's `ret` ends the chain.
        context.registers[30] = HOST_FRAME;
        runtime
            .resume(0x1004, &mut context)
            .expect("the resume continues the chain");
        assert_eq!(context.fault, 0, "the mid-body resume ran");
        assert_eq!(
            context.registers[0], 2,
            "it started at the instruction after the call"
        );
        assert_eq!(
            context.registers[1], 0,
            "and not at the body's first instruction"
        );

        // The same address, this time named by the guest's own return: the entry
        // rule still refuses it, because a return the guest computed can be
        // anything and translating from the middle of a body would run a
        // plausible wrong program.
        let mut returned = make_context(&mut memory);
        returned.registers[30] = 0x1004;
        let error = runtime
            .resume(0x1008, &mut returned)
            .expect_err("a guest-computed mid-body return is refused");
        // The refusal is the same refusal it always was; what changed on
        // 29 December 2026 is that it no longer describes itself as a memory
        // fault. Nothing read 0x1004 - the guest returned to it - so
        // `GuestMemory` was the wrong reason, and this assertion had pinned the
        // wrong reason along with the right refusal.
        assert!(
            matches!(
                error,
                EngineError::CallTarget {
                    target: 0x1004,
                    refusal: Some(TranslationError::NoBodyAtAddress { target: 0x1004 }),
                }
            ),
            "the refusal names the address the guest returned to, which is x30: {error}"
        );
    }

    #[test]
    fn a_faulting_call_does_not_put_the_hosts_return_address_back() {
        // `call` clears X30 for the chain root and puts the host's value back
        // only when the chain returned through that root. A chain that stopped
        // on a fault has not finished: its X30 is the address the guest will
        // need when the host resumes it. A host that faults and then reuses the
        // context therefore sees the guest's X30, not its own - this pins that,
        // because putting the host's value back is what lost the return address.
        let mut map = CodeMap::new();
        map.insert(
            0x1000,
            [0xd280_0000u32, 0xf940_0001, 0xd65f_03c0] // mov x0, #0; ldr x1, [x0]; ret
                .iter()
                .flat_map(|word| word.to_le_bytes())
                .collect(),
        )
        .expect("the faulting body");
        let runtime = TranslationRuntime::new(map);
        let mut memory = GuestMemory::new().expect("memory");
        let make_context = context;
        let mut context = make_context(&mut memory);
        context.registers[30] = 0xdead_beef;
        runtime
            .call(0x1000, &mut context)
            .expect_err("this run faults");
        assert_ne!(context.fault, 0, "the load at address zero faulted");
        assert_eq!(
            context.registers[30], HOST_FRAME,
            "the guest's X30 stays as the chain left it, not the host's 0xdead_beef"
        );
    }

    #[test]
    fn a_resume_keeps_the_return_address_that_a_chain_root_clears() {
        // The reporter's shape: `_start` calls `one`, which makes a supervisor
        // call and returns; the host answers and resumes at the `ret`. If the
        // resume cleared X30, that `ret` would name zero, the chain would end as
        // if the process finished, and `two` would never run.
        //
        // 0x1000: bl 0x2000 (one); bl 0x2020 (two); ret
        // 0x2000: svc #0; ret
        // 0x2020: svc #0; ret
        let mut map = CodeMap::new();
        // The map is split at call sites, as a loader splits it: a return into
        // the middle of a body would be refused as an address no body starts at.
        map.insert(
            0x1000,
            [0x9400_0400u32]
                .iter()
                .flat_map(|word| word.to_le_bytes())
                .collect(),
        )
        .expect("start");
        map.insert(
            0x1004,
            [0x9400_0407u32]
                .iter()
                .flat_map(|word| word.to_le_bytes())
                .collect(),
        )
        .expect("start, second call");
        map.insert(
            0x1008,
            [0xd65f_03c0u32]
                .iter()
                .flat_map(|word| word.to_le_bytes())
                .collect(),
        )
        .expect("start, the root's return");
        map.insert(
            0x2000,
            [0xd400_0001u32, 0xd65f_03c0]
                .iter()
                .flat_map(|word| word.to_le_bytes())
                .collect(),
        )
        .expect("one");
        map.insert(
            0x2020,
            [0xd400_0001u32, 0xd65f_03c0]
                .iter()
                .flat_map(|word| word.to_le_bytes())
                .collect(),
        )
        .expect("two");
        let runtime = TranslationRuntime::new(map);
        let mut memory = GuestMemory::new().expect("memory");
        let make_context = context;
        let mut context = make_context(&mut memory);

        let error = runtime
            .call(0x1000, &mut context)
            .expect_err("the first call reaches an exception");
        assert!(
            matches!(error, EngineError::Exception { code, .. } if code == EXCEPTION_FAULT),
            "the guest's own exception, not an engine defect: {error}"
        );
        assert_eq!(
            context.registers[30], 0x1004,
            "and its return address is live"
        );

        // The host answers and resumes at the `ret`, as a syscall loop does.
        let error = runtime
            .resume(0x2004, &mut context)
            .expect_err("the chain continues into a second exception rather than ending");
        assert!(
            matches!(error, EngineError::Exception { code, .. } if code == EXCEPTION_FAULT),
            "the second exception is the guest's own: {error}"
        );
        assert_eq!(
            context.registers[30], 0x1008,
            "the second call's return address"
        );

        // The root's own return address is the host frame, as `call` sets it;
        // the ret in `two` then ends the chain rather than looping.
        context.registers[30] = HOST_FRAME;
        runtime
            .resume(0x2024, &mut context)
            .expect("the resume continues the chain");
        assert_eq!(
            context.fault, 0,
            "the chain returned through the root and ended"
        );

        // And a chain root still ends at X30 = HOST_FRAME, which is what the
        // clearing exists for: the original behaviour is pinned, not lost.
        let mut fresh = make_context(&mut memory);
        runtime
            .call(0x1008, &mut fresh)
            .expect("a root's ret to the host frame ends the chain with a result");
        assert_eq!(
            fresh.fault, 0,
            "a root's ret to the host frame ends the chain"
        );
    }

    #[test]
    fn a_resumed_body_runs_past_the_access_that_follows_its_supervisor_call() {
        // The reporter's 13 words at 0x210180: mmap, store through the mapping,
        // load it back, subtract, exit. Driven the way a host drives them - run,
        // answer the call, resume at the instruction after it, keeping the
        // context as it came back.
        //
        // The engine used to leave the previous fault in the context, and the
        // memory helper's `leave_on_fault` guard then treated it as its own: the
        // resumed body ran its first two instructions, left at the `str`, and the
        // guest never reached `mov x8, #93`. So the host saw the mmap call again
        // and a third call from an address whose replay finds nothing.
        let words = [
            0xd280_0000u32,
            0xd282_0001,
            0xd280_0062,
            0xd280_0443,
            0xd280_0004,
            0xd280_0005,
            0xd280_1bc8,
            0xd400_0001,
            0xaa00_03eb,
            0xd280_0123,
            0xf900_0163,
            0xf940_0164,
            0xd100_2480,
            0xd280_0ba8,
            0xd400_0001,
            0xd65f_03c0,
        ];
        let runtime = TranslationRuntime::new(map_of(0x21_0180, &words));
        let mut memory = GuestMemory::new().expect("memory");
        memory
            .map_region(0x4000, vec![0; 0x1000])
            .expect("the mapping the call answers with");
        let make_context = context;
        let mut context = make_context(&mut memory);
        context.registers[8] = 222;

        runtime
            .call(0x21_0180, &mut context)
            .expect_err("this run faults");
        assert_eq!(
            context.fault, EXCEPTION_FAULT,
            "the mmap call stops the chain"
        );
        assert_eq!(context.registers[8], 222);

        // Answer it: the page is mapped and X0 is its address. No field of the
        // context is cleared by hand, which is the point of the test.
        context.registers[0] = 0x4000;
        runtime
            .call(0x21_01a0, &mut context)
            .expect_err("this run faults");
        assert_eq!(
            context.registers[11], 0x4000,
            "the first instruction after the call ran"
        );
        assert_eq!(
            context.registers[8], 93,
            "and the body reached mov x8, #93 rather than leaving at the store"
        );
        assert_eq!(
            context.registers[4], 9,
            "the store and the load both happened"
        );
        assert_eq!(
            context.fault, EXCEPTION_FAULT,
            "the chain stopped at the second supervisor call, not the first"
        );
        assert_eq!(context.exception, 0, "svc #0 is the immediate of that call");
    }

    #[test]
    fn a_faulting_load_reports_the_address_it_faulted_at() {
        // `ldr x0, [x1]; ret` with x1 in no mapped region: the address the guest
        // touched is in the context, so a caller does not have to replay the run
        // through the interpreter to find out where it went.
        let runtime = TranslationRuntime::new(map_of(0x1000, &[0xf940_0020, 0xd65f_03c0]));
        let mut memory = GuestMemory::new().expect("guest memory");
        let mut context = context(&mut memory);
        context.registers[1] = 0xdead_0000;

        runtime
            .call(0x1000, &mut context)
            .expect_err("this run faults");
        assert_eq!(context.fault, crate::GUEST_MEMORY_FAULT, "the load faulted");
        assert_eq!(
            context.fault_address, 0xdead_0000,
            "the address is the one the guest loaded from"
        );
        assert_eq!(
            context.fault_address_valid, 1,
            "and it is marked as present"
        );
    }

    // A branch or call the block itself refuses does not carry an address yet:
    // the fault surfaces at the block's own invalid-target stub, where the target
    // is not in a frame slot, so it needs plumbing of its own. The memory fault
    // above is the case this change covers.

    #[test]
    fn an_indirect_branch_to_a_bad_address_runs_and_faults_with_that_address() {
        // A `BR` the analysis cannot resolve is not refused at translation: the
        // block ends by handing the register to the dispatcher, and the
        // dispatcher's entry rule decides where control may go. A target that is
        // not a body start therefore runs and faults, and the fault carries the
        // address - which is more useful to both sides than a refusal before the
        // guest executed anything. The address is asserted, not just the fault,
        // because "it faulted" is true of the refusal path too.
        let runtime = TranslationRuntime::new(map_of(0x1000, &[0xd61f_0020, 0xd65f_03c0]));
        let mut memory = GuestMemory::new().expect("guest memory");
        let mut context = context(&mut memory);
        context.registers[1] = 0xdead_0000;
        runtime
            .call(0x1000, &mut context)
            .expect_err("this run faults");
        assert_eq!(
            context.fault, CALL_TARGET_FAULT,
            "the dispatcher refused the target the guest named"
        );
        assert_eq!(
            context.fault_address, 0xdead_0000,
            "and the fault carries the address the register held"
        );
        assert_eq!(context.fault_address_valid, 1, "the address is valid");
    }

    #[test]
    fn a_call_through_a_null_pointer_faults_instead_of_ending_the_chain() {
        // The corpus's shape, and the one this was written for: the guest calls
        // through a function pointer the input left null - `blr x2` with `x2`
        // zero - and qemu runs the guest and faults at si_addr 0.
        //
        // The engine answered it instead. A block hands control back with
        // `next == 0` when it returned through the chain root, and a call to
        // address zero handed back the same zero, so a call to a null pointer
        // read as a finished run and whatever the caller's `X0` held came back
        // as the answer. `movz x0, #7; blr x2; movz x0, #9; ret` with `x2` zero
        // is the smallest program that tells the two apart: a chain that ends
        // at the call answers 7, which is an answer a program that faulted must
        // not have.
        let runtime = TranslationRuntime::new(map_of(
            0x1000,
            &[0xd280_00e0, 0xd63f_0040, 0xd280_0120, 0xd65f_03c0],
        ));
        let mut memory = GuestMemory::new().expect("guest memory");
        let mut context = context(&mut memory);
        let error = runtime
            .call(0x1000, &mut context)
            .expect_err("a call to an address no body starts at faults");
        assert!(
            matches!(error, EngineError::CallTarget { target: 0, .. }),
            "the refused target is the address the register held: {error}"
        );
        assert_eq!(context.fault, CALL_TARGET_FAULT);
        assert_eq!(
            context.fault_address, 0,
            "and the fault carries the address the register held"
        );
        assert_eq!(context.fault_address_valid, 1, "the address is valid");
    }

    #[test]
    fn a_branch_to_address_zero_faults_like_any_other_address_no_body_starts_at() {
        // The same hand-back through `br`: a tail call through a null pointer is
        // a branch, not a call, and it reaches the entry rule the same way. The
        // check is on the address, not on the instruction, so both have to fail
        // here or the fix is about `blr` rather than about branching.
        let runtime =
            TranslationRuntime::new(map_of(0x1000, &[0xd280_00e0, 0xd61f_0040, 0xd65f_03c0]));
        let mut memory = GuestMemory::new().expect("guest memory");
        let mut context = context(&mut memory);
        let error = runtime
            .call(0x1000, &mut context)
            .expect_err("a branch to an address no body starts at faults");
        assert!(
            matches!(error, EngineError::CallTarget { target: 0, .. }),
            "the refused target is the address the register held: {error}"
        );
        assert_eq!(context.fault, CALL_TARGET_FAULT);
        assert_eq!(context.fault_address, 0);
        assert_eq!(context.fault_address_valid, 1);
    }

    #[test]
    fn a_return_to_address_zero_faults_instead_of_ending_the_chain() {
        // The other half of the same ambiguity, one instruction over. A `ret`
        // whose `X30` is zero is a return to an address no body starts at - what
        // a null return address or a corrupted stack looks like - and it used to
        // end the chain and answer, because zero was the value the root wrote
        // into `X30`, so a return to zero and the root returning were the same
        // number. `call` writes `HOST_FRAME` instead, which no guest address can
        // be, so the root's own return is the only return that ends a chain.
        //
        // `mov x30, #0` here is the corrupted case; `movn x30, #0` would be the
        // host frame, and is what a test uses to end a chain from inside a body.
        let runtime = TranslationRuntime::new(map_of(
            0x1000,
            &[0xd280_00e0, 0xd280_001e, 0xd65f_03c0], // movz x0, #7; mov x30, #0; ret
        ));
        let mut memory = GuestMemory::new().expect("guest memory");
        let mut context = context(&mut memory);
        let error = runtime
            .call(0x1000, &mut context)
            .expect_err("a return to an address no body starts at faults");
        assert!(
            matches!(error, EngineError::CallTarget { target: 0, .. }),
            "the refused target is the address the guest returned to: {error}"
        );
        assert_eq!(context.fault, CALL_TARGET_FAULT);
        assert_eq!(context.fault_address, 0, "and the fault carries it");
        assert_eq!(context.fault_address_valid, 1);
    }

    #[test]
    fn the_guard_reports_the_site_the_body_ran_off() {
        // Falling off the end of a body is a guard, not a branch the guest took:
        // nothing has named an address, so the fault reports the site - the
        // address the body was trying to continue at, which is a
        // translation-time constant - rather than an address it made up.
        let runtime = TranslationRuntime::new(map_of(0x1000, &[0xd280_0000]));
        let mut memory = GuestMemory::new().expect("guest memory");
        let mut context = context(&mut memory);
        runtime
            .call(0x1000, &mut context)
            .expect_err("this run faults");
        assert_eq!(
            context.fault,
            crate::GUEST_MEMORY_FAULT,
            "the guard faulted"
        );
        assert_eq!(
            context.fault_address, 0x1000,
            "and it carries the body it happened in"
        );
        assert_eq!(
            context.fault_address_valid, 1,
            "which is a site, not an address the guest named"
        );
    }

    #[test]
    fn a_block_that_does_not_fault_leaves_no_address() {
        let runtime = TranslationRuntime::new(map_of(0x1000, &[0xd65f_03c0]));
        let mut memory = GuestMemory::new().expect("guest memory");
        let mut context = context(&mut memory);
        runtime
            .call(0x1000, &mut context)
            .expect("the chain returns a result");
        assert_eq!(context.fault, 0);
        assert_eq!(
            context.fault_address_valid, 0,
            "no fault means no address, which is not the same as address zero"
        );
    }

    /// `stp; bl +0xfc (-> 0x1100); ldp; ret`
    const CALLER: [u32; 4] = [0xa9bf_7bfd, 0x9400_003f, 0xa8c1_7bfd, 0xd65f_03c0];

    fn two_regions(callee: &[u32]) -> CodeMap {
        let mut map = CodeMap::new();
        let callee: Vec<u8> = callee.iter().flat_map(|word| word.to_le_bytes()).collect();
        // The caller is named twice: its entry, and the instruction its call
        // returns to. A chain re-enters a caller at that address, so the map has
        // to name it, and a region cannot overlap another, so the body is split
        // there. That split is the loader's job, and it is the same split the
        // per-block analysis makes at every call site.
        let head: Vec<u8> = CALLER[..2]
            .iter()
            .flat_map(|word| word.to_le_bytes())
            .collect();
        let tail: Vec<u8> = CALLER[2..]
            .iter()
            .flat_map(|word| word.to_le_bytes())
            .collect();
        map.insert(0x1000, head).expect("caller entry");
        map.insert(0x1008, tail).expect("caller continuation");
        map.insert(0x1100, callee).expect("callee region");
        map
    }

    #[test]
    fn a_call_into_another_body_is_resolved_when_it_executes() {
        let runtime = TranslationRuntime::new(two_regions(&CALLEE));
        let mut memory = GuestMemory::new().expect("guest memory");
        let mut context = context(&mut memory);
        assert_eq!(
            runtime
                .call(0x1000, &mut context)
                .expect("the chain returns a result"),
            123,
            "the callee's value comes back through the caller"
        );
        assert_eq!(context.fault, 0);
        assert_eq!(
            runtime.translations(),
            1,
            "the caller, its callee and its continuation are one unit: the chain is \
             entered once and never comes back through the dispatcher"
        );
        assert_eq!(
            runtime.cached_addresses(),
            vec![0x1000],
            "the unit is cached under the address it was entered at"
        );
    }

    #[test]
    fn a_caller_whose_callee_cannot_lower_still_lowers_and_refuses_at_execution() {
        // An SVE word is outside the supported subset - this engine targets
        // baseline AArch64, so it can never become supported - and the callee
        // therefore cannot be translated. The word here used to be `bfm`, whose
        // insert form is lowered now. The fixture has to name something the
        // engine will never support, or it expires the moment the decoder grows.
        // The caller must not inherit that: it lowers, and the refusal arrives
        // when the call executes, naming the address. `svc` used to stand here
        // and no longer refuses (#221 decodes it), and `sxtw` used to stand here
        // and no longer refuses either (the extend forms are lowered now).
        let unsupported: [u32; 2] = [0x04e0_e3e0, 0xd65f_03c0];
        let runtime = TranslationRuntime::new(two_regions(&unsupported));
        let mut memory = GuestMemory::new().expect("guest memory");
        let mut context = context(&mut memory);
        let error = runtime
            .call(0x1000, &mut context)
            .expect_err("this run faults");
        assert_eq!(context.fault, CALL_TARGET_FAULT, "the call faulted");
        assert!(
            matches!(error, EngineError::CallTarget { .. }),
            "a call that cannot lower is a refused call target: {error}"
        );
        assert!(
            runtime.cached_addresses().contains(&0x1000),
            "the caller was translated and cached"
        );
        assert!(
            !runtime.cached_addresses().contains(&0x1100),
            "the callee was refused and is not cached"
        );
        assert_eq!(
            runtime.cached_addresses(),
            vec![0x1000],
            "the closure refused, so the unit fell back to the entry body alone - the \
             caller still lowers, which is the property docs/CALLS.md states"
        );
        match runtime.refusal() {
            Some(TranslationError::UnsupportedInstruction { .. }) => {}
            other => panic!("expected the callee's refusal, got {other:?}"),
        }
    }

    /// A chain of `levels` tail calls, each a `b` in its own body, ending in a
    /// leaf that returns 7.
    ///
    /// Tail calls keep the chain about the closure and the bound rather than about
    /// the return rule, which `a_call_into_another_body_is_resolved_when_it_executes`
    /// covers with a caller that saves and restores `X30`.
    fn chain_map(levels: usize) -> CodeMap {
        let mut map = CodeMap::new();
        let mut address = 0x1000u64;
        for _ in 0..levels {
            let next = address + 0x20;
            let displacement = (next - address) / 4;
            let call = 0x1400_0000 | (displacement as u32 & 0x3ff_ffff);
            map.insert(address, call.to_le_bytes().to_vec())
                .expect("call body");
            address = next;
        }
        let leaf: Vec<u8> = [0xd280_00e0u32, 0xd65f_03c0]
            .iter()
            .flat_map(|word| word.to_le_bytes())
            .collect();
        map.insert(address, leaf).expect("leaf body");
        map
    }

    #[test]
    fn a_chain_past_the_unit_bound_dispatches_the_bodies_it_does_not_carry() {
        // Twenty levels is forty-one bodies: past the bound the remaining calls
        // dispatch through the loop, and the chain still finishes with the leaf's
        // value. A bound whose behaviour past it is undefined is worse than none.
        let runtime = TranslationRuntime::new(chain_map(20));
        let mut memory = GuestMemory::new().expect("guest memory");
        let mut context = context(&mut memory);
        assert_eq!(
            runtime
                .call(0x1000, &mut context)
                .expect("the chain returns a result"),
            7
        );
        assert_eq!(context.fault, 0, "the chain finished without a fault");
        assert!(
            runtime.translations() > 1,
            "a chain longer than the bound is entered again through the dispatcher"
        );
        assert!(
            runtime.translations() < 21,
            "the bound still keeps the first entry to a bounded number of bodies: {}",
            runtime.translations()
        );
    }

    #[test]
    fn a_chain_inside_the_unit_bound_is_one_translation() {
        let runtime = TranslationRuntime::new(chain_map(3));
        let mut memory = GuestMemory::new().expect("guest memory");
        let mut context = context(&mut memory);
        assert_eq!(
            runtime
                .call(0x1000, &mut context)
                .expect("the chain returns a result"),
            7
        );
        assert_eq!(context.fault, 0);
        assert_eq!(
            runtime.translations(),
            1,
            "four bodies fit the bound, so the chain is one unit"
        );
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
            runtime
                .call(0x1000, &mut taken)
                .expect("the chain returns a result"),
            123,
            "x0 == 0 takes the branch"
        );

        let mut memory = GuestMemory::new().expect("guest memory");
        let mut fallthrough = context(&mut memory);
        fallthrough.registers[0] = 1;
        assert_eq!(
            runtime
                .call(0x1000, &mut fallthrough)
                .expect("the chain returns a result"),
            7,
            "x0 != 0 stays in the body"
        );
    }

    #[test]
    fn a_target_is_translated_once_and_then_cached() {
        let runtime = TranslationRuntime::new(map_of(0x1000, &CALLEE));
        let mut memory = GuestMemory::new().expect("guest memory");
        let mut context = context(&mut memory);
        assert_eq!(
            runtime
                .call(0x1000, &mut context)
                .expect("the chain returns a result"),
            123
        );
        assert_eq!(runtime.translations(), 1, "one target translated");
        assert_eq!(runtime.cached_addresses(), vec![0x1000]);
        assert_eq!(
            runtime
                .call(0x1000, &mut context)
                .expect("the chain returns a result"),
            123
        );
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
        let error = runtime
            .call(0x9000, &mut context)
            .expect_err("this run faults");
        assert!(
            matches!(error, EngineError::CallTarget { .. }),
            "a target outside every region is a refused call target: {error}"
        );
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

    #[test]
    fn a_branch_into_the_middle_of_a_region_names_the_address_and_is_not_a_memory_fault() {
        // A computed branch can land on any address, including one inside a
        // region that no body starts at. Nothing reads memory there, so the run
        // must not report a memory fault at an address nothing touched: the
        // address itself is the fact, and it is what the caller gets.
        //
        // `movz x1, #0x1004; br x1` in a region of eight bytes at 0x1000, so the
        // branch lands four bytes into that region.
        const INTO_THE_MIDDLE: [u32; 2] = [0xd282_0081, 0xd61f_0020];
        let runtime = TranslationRuntime::new(map_of(0x1000, &INTO_THE_MIDDLE));
        let mut memory = GuestMemory::new().expect("guest memory");
        let mut context = context(&mut memory);
        let error = runtime
            .call(0x1000, &mut context)
            .expect_err("this run faults");
        assert!(
            matches!(error, EngineError::CallTarget { .. }),
            "an address inside a region that no body starts at is a refused call target: {error}"
        );
        assert_eq!(context.fault, CALL_TARGET_FAULT);
        assert_eq!(
            runtime.refusal(),
            Some(TranslationError::NoBodyAtAddress { target: 0x1004 }),
            "the refusal names the address the branch computed"
        );
        assert_eq!(
            runtime.cached_addresses(),
            vec![0x1000],
            "the middle of a region is never translated"
        );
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
        let error = runtime
            .call(0x1000, &mut context)
            .expect_err("this run faults");
        assert!(
            matches!(error, EngineError::CallTarget { .. }),
            "the slot held an address no body starts at, which is a refused call target: {error}"
        );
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
        assert_eq!(
            runtime
                .call(0x1000, &mut context)
                .expect("the chain returns a result"),
            123
        );
        assert_eq!(
            context.registers[30], 0x2000,
            "the caller's return address is restored"
        );
    }
}

//! ARM64 to x86_64 translation for a bounded, branch-validated function.
//!
//! Lowering keeps the whole guest register file and the NZCV byte in a spill
//! area inside the frame the translated function reserves for itself. Guest
//! state therefore never has to survive in a host register across an
//! instruction boundary, which is what lets translated basic blocks branch
//! and call back into the host without first working out which host registers
//! are still live.
//!
//! The entry sequence stores every argument register before the first
//! instruction runs, because that is the only moment the guest `X0..=X5` are
//! known to be where the caller put them.

use std::collections::BTreeSet;

use crate::arm64::{self, Arm64Instruction, OneSourceOperation};
use crate::code_map::CodeMap;
use crate::error::TranslationError;
use crate::memory::GuestMemory;

/// Version of the supported instruction subset and x86_64 lowering.
///
/// This is part of the persistent code-cache key. Bump it whenever the set of
/// lowered instructions or the emitted x86_64 changes - and whenever the bodies a
/// code map hands a unit change shape, because the key names the entry and not
/// the bytes: a body that now ends earlier, or a fragment that is now a body of
/// its own, emits different code for the same entry offset and the same version.
pub const TRANSLATOR_CACHE_VERSION: u32 = 120;

/// How a block is emitted, where the shape is a choice rather than a rule.
///
/// The default is the shape the engine has always produced. The alternative is
/// a measurement and, if it earns its place, a decision: it changes the bytes,
/// not what the block proves, and every field here is part of the code cache
/// key through [`TRANSLATOR_CACHE_VERSION`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Options {
    /// Emit one epilogue per block and jump to it from every exit, instead of
    /// emitting an identical copy of it at each exit path.
    ///
    /// The guest state a block leaves behind is the same either way: the shared
    /// epilogue runs exactly the instructions the inline copies ran, so every
    /// register, SP and NZCV are written from the frame in the same order. What
    /// changes is that a faulting access no longer carries its own copy of that
    /// sequence, and the block's exit paths become a jump to the one at the end.
    pub shared_epilogue: bool,
    /// The guest register whose writes a host wants recorded, if any.
    ///
    /// `None`, the default, emits nothing at all: a run that watches nothing
    /// pays nothing. With a register set, every instruction that writes it ends
    /// with a call that records the instruction's address and the value it left
    /// behind, which answers the question a frame dump cannot: which instruction
    /// put this value in this register.
    ///
    /// The record covers the thirty-one integer registers and the stack pointer
    /// (31), and it has two documented holes: the vector registers are not
    /// watched, and a write to X30 made by a branch-with-link is not recorded,
    /// because the record would be emitted after the branch and never run.
    pub watched_register: Option<u8>,
}

/// Offset of the guest stack pointer inside the frame.
const SP_OFFSET: usize = GUEST_REGISTERS * 8;

/// Offset of guest `Xn` inside the frame.
///
/// A decoded register field is 31 for the zero register or for SP, and `31 * 8`
/// is exactly [`SP_OFFSET`]: passing 31 here writes the guest's stack pointer
/// through a register index. Every lowering decides what 31 means before it
/// gets here - [`sp_or_register_offset`] when it means SP, and a guard when it
/// means the zero register - and the assertion is what makes a new lowering
/// that forgets fail in the tests rather than in the guest.
const fn register_offset(index: usize) -> usize {
    // A real assertion, not a debug one: the build that ships is the release
    // build, and a guard that is compiled out of it is not a guard. This runs
    // while a body is lowered, not while the guest runs, so the cost is one
    // compare per translated instruction.
    assert!(
        index < GUEST_REGISTERS,
        "register 31 is the zero register or the stack pointer, not a frame slot"
    );
    index * 8
}

/// The frame offset of a decoded base register, where 31 means SP.
const fn sp_or_register_offset(index: usize) -> usize {
    if index == GUEST_REGISTERS {
        SP_OFFSET
    } else {
        register_offset(index)
    }
}

/// Dedicated frame byte holding guest `NZCV`.
const NZCV_OFFSET: usize = SP_OFFSET + 8;

/// Offset of the context pointer inside the frame.
const CONTEXT_SLOT: usize = NZCV_OFFSET + 8;

/// Frame slots used to pass memory access arguments to host helpers.
const HELPER_MEMORY_SLOT: usize = CONTEXT_SLOT + 8;
const HELPER_ADDRESS_SLOT: usize = HELPER_MEMORY_SLOT + 8;
const HELPER_VALUE_SLOT: usize = HELPER_ADDRESS_SLOT + 8;
const HELPER_WIDTH_SLOT: usize = HELPER_VALUE_SLOT + 8;

/// Temporary frame slots used by pair loads and stores.
const TEMP_SLOT: usize = HELPER_WIDTH_SLOT + 8;
const TEMP2_SLOT: usize = TEMP_SLOT + 8;

/// Frame slot holding the sixteen bytes a 128-bit guest access moves.
///
/// The memory bridges pass a value in a register, and a register holds eight
/// bytes. A sixteen-byte access passes a pointer to these bytes instead, which
/// is what makes one element one call rather than two that can half complete.
const SCRATCH_SLOT: usize = TEMP2_SLOT + 8;

/// Frame slot holding the guest steps this call may still execute.
const STEPS_SLOT: usize = SCRATCH_SLOT + 16;

/// Frame slot holding the guest address the chain continues at, or zero.
///
/// A block that calls another body, and a block whose `ret` names an address
/// outside itself, leave through the epilogue with this set: the chain's
/// dispatcher reads it from the returned [`crate::Outcome`] and enters that
/// address in the same host frame. Zero means the chain ended here.
const NEXT_SLOT: usize = STEPS_SLOT + 8;

/// Frame slot saying the hand-back is a return: 1 when the block ended on a
/// `ret` that named the chain root's address, 0 for every other exit.
///
/// The dispatcher ends a chain on a zero `next` only when this is set. Without
/// it a call or a branch to address zero handed back the same zero a root's
/// `ret` does, and the engine answered a program that faults - which is what
/// eleven functions in the corpus do on every run.
const RETURN_SLOT: usize = NEXT_SLOT + 8;

/// Bytes the translated function reserves on the host stack.
///
/// The frame holds the register file, stack pointer, flags, context pointer,
/// host-helper arguments and pair-access temporaries. Its size keeps `rsp`
/// 16-byte aligned inside the block: the caller's `call` leaves it eight bytes
/// off, and the frame moves it back before anything in the block can call into
/// the host.
/// Bytes the translated function reserves on the host stack.
///
/// The size is eight bytes more than the last slot, and that eight is load
/// bearing. A block is entered by `call`, so `rsp` is eight past a 16-byte
/// boundary; subtracting a frame that is itself eight past one leaves `rsp`
/// aligned at the `call r11` that reaches the memory bridges, which is what the
/// System V ABI requires before a call. The bridge then pushes one word before
/// calling the Rust helper, which puts the helper's entry back at eight past.
///
/// The sixteen bytes past the last slot are the next-address slot, the
/// return-kind slot, and the eight that keep the parity: a frame of 336 bytes
/// would be zero modulo sixteen and would put every host call inside the block
/// on a misaligned stack.
const FRAME_SIZE: usize = RETURN_SLOT + 8;

/// The most bodies one on-demand unit may carry.
///
/// A unit is entered by the dispatcher once and its bodies jump to each other, so
/// every body in it is translation work the first entry pays for and code the unit
/// holds. The bound is what keeps that a cost rather than a cliff: past it a call
/// dispatches exactly as it did before this constant existed, so a deep call graph
/// costs more loop iterations and never a longer first entry. Sixteen bodies is a
/// returning chain about seven calls deep, which is the depth the measured shape
/// has and then some.
const MAX_ON_DEMAND_UNIT_BODIES: usize = 16;

pub use crate::state::{
    BREAKPOINT_FAULT, EXCEPTION_FAULT, GUEST_MEMORY_FAULT, GUEST_REGISTERS, GuestContext,
    HALT_FAULT, STEP_BUDGET_FAULT, UNDEFINED_FAULT,
};

/// Translate one function into an x86_64 block.
///
/// The block takes the guest `X0..=X5` in the System V argument registers and
/// a [`GuestContext`] pointer as its seventh argument, and returns the guest
/// `X0` in `rax`.
pub(crate) fn translate(code: &[u8], guest_address: u64) -> Result<Vec<u8>, TranslationError> {
    translate_with_options(code, guest_address, Options::default())
}

/// Translate one body with an explicit emission shape.
pub(crate) fn translate_with_options(
    code: &[u8],
    guest_address: u64,
    options: Options,
) -> Result<Vec<u8>, TranslationError> {
    if code.is_empty() {
        return Err(TranslationError::EmptyInput);
    }
    if !code.len().is_multiple_of(4) {
        let offset = code.len() / 4 * 4;
        return Err(TranslationError::TruncatedInstruction {
            offset,
            remaining: code.len() - offset,
        });
    }

    let mut instructions = Vec::with_capacity(code.len() / 4);
    for (index, chunk) in code.as_chunks::<4>().0.iter().enumerate() {
        let offset = index * 4;
        let word = u32::from_le_bytes(*chunk);
        let instruction = arm64::decode(word, offset)?;
        if let Some((mnemonic, register)) = indirect_call(instruction) {
            return Err(TranslationError::IndirectCall {
                mnemonic,
                register,
                offset,
            });
        }
        if !is_supported(instruction) {
            return Err(TranslationError::UnsupportedInstruction { word, offset });
        }
        instructions.push(instruction);
    }
    validate_branch_targets(&instructions)?;
    let blocks = discover_basic_blocks(&instructions)?;

    let mut encoder = Encoder::new(guest_address);
    encoder.shared_epilogue = options.shared_epilogue;
    encoder.watched_slot = options
        .watched_register
        .map(|index| register_offset(index as usize));
    let mut fixups = Vec::new();
    let mut labels = vec![usize::MAX; instructions.len()];
    encoder.enter();
    for block in &blocks {
        // Every entry into a block lands on the charge below: the leader is
        // where branches target, and the block above falls through into it.
        labels[block.start] = encoder.code.len();
        encoder.charge_steps(block.end - block.start, &mut fixups);
        for index in block.start..block.end {
            if index != block.start {
                labels[index] = encoder.code.len();
            }
            encoder.lower(instructions[index], index * 4, &mut fixups);
        }
    }

    // A fall off the end of the function is a runtime branch-target fault,
    // matching the interpreter rather than silently returning. The fault names
    // the body it happened in.
    encoder.store_fault_site(0);
    let guard = encoder.jmp_rel32();
    fixups.push(Fixup {
        rel32_offset: guard,
        target: FixupTarget::Invalid,
    });

    let ret_dispatch_offset = encoder.code.len();
    encoder.emit_return_dispatch(&labels, &mut fixups);

    let invalid_offset = encoder.code.len();
    encoder.emit_invalid_branch_fault();
    // Terminate the fault stub: without this the stub runs into the next one and
    // the fault it reports is the later stub's.
    let invalid_leave = encoder.jmp_rel32();
    fixups.push(Fixup {
        rel32_offset: invalid_leave,
        target: FixupTarget::Leave,
    });

    let step_budget_offset = encoder.code.len();
    encoder.emit_step_budget_fault();
    let step_budget_leave = encoder.jmp_rel32();
    fixups.push(Fixup {
        rel32_offset: step_budget_leave,
        target: FixupTarget::Leave,
    });

    let leave_offset = encoder.code.len();
    encoder.emit_epilogue();
    encoder.patch_epilogue_jumps(leave_offset);

    patch_fixups(
        &mut encoder.code,
        &fixups,
        &labels,
        ret_dispatch_offset,
        invalid_offset,
        step_budget_offset,
        leave_offset,
    )?;
    Ok(encoder.code)
}

/// One body of a translation unit: where it is loaded and what it contains.
#[derive(Debug, Clone, Copy)]
pub(crate) struct UnitBody<'a> {
    pub(crate) address: u64,
    pub(crate) code: &'a [u8],
}

/// Translate bodies that call each other into one x86_64 image.
///
/// The bodies share one frame and one step budget. The host enters the unit at
/// `entry` through the same entry sequence a single body uses, so the outermost
/// contract is unchanged: `X0..=X5` arrive in the System V argument registers
/// and every other guest register starts at zero. A body reached by a call is
/// entered by a jump, not by that sequence, so it runs on its caller's live
/// register file — which is what lets `X30` carry the return address across a
/// body boundary.
/// Translate the body at `entry` from a code map, pulling in the bodies it
/// calls or branches to.
///
/// This is the map-driven entry point: a direct call or branch may leave the
/// body being translated, and the map is what answers where it goes. The bodies
/// it reaches are translated with it, so a call resolves to a block rather than
/// being refused, and an address outside every mapped region is refused by name
/// instead of being followed.
///
/// A body runs from the address it is entered at to the next body's start, or to
/// the end of the region when nothing else starts inside it. That keeps every
/// instruction address in the unit unique, which is what the branch resolution
/// below depends on.
pub(crate) fn translate_from_map(map: &CodeMap, entry: u64) -> Result<Vec<u8>, TranslationError> {
    let starts = call_closure(map, entry)?;
    let mut bodies: Vec<UnitBody<'_>> = Vec::with_capacity(starts.len());
    for (index, start) in starts.iter().enumerate() {
        let (region_start, offset) = map
            .region_of(*start)
            .ok_or(TranslationError::CallTargetOutsideImage { target: *start })?;
        let region = map
            .body_at(region_start)
            .ok_or(TranslationError::CallTargetOutsideImage { target: *start })?;
        let end = starts
            .get(index + 1)
            .and_then(|next| {
                map.region_of(*next)
                    .filter(|(next_region, _)| *next_region == region_start)
                    .map(|(_, next_offset)| next_offset)
            })
            .unwrap_or(region.len());
        let end = end.min(region.len());
        if end <= offset {
            return Err(TranslationError::CallTargetOutsideImage { target: *start });
        }
        bodies.push(UnitBody {
            address: *start,
            code: &region[offset..end],
        });
    }
    translate_unit_inner(&bodies, entry, None, Options::default(), Some(map))
}

/// Every address a body reachable from `entry` calls or branches to, including
/// `entry`, in address order.
///
/// A target outside every mapped region is refused here, at translation time,
/// with the address: that is the contract's first half of the out-of-image
/// refusal, and it is a value rather than a jump.
fn call_closure(map: &CodeMap, entry: u64) -> Result<Vec<u64>, TranslationError> {
    map.region_of(entry)
        .ok_or(TranslationError::CallTargetOutsideImage { target: entry })?;

    let mut starts: BTreeSet<u64> = [entry].into_iter().collect();
    let mut worklist: Vec<u64> = vec![entry];
    while let Some(start) = worklist.pop() {
        let (body_region, offset) = map
            .region_of(start)
            .ok_or(TranslationError::CallTargetOutsideImage { target: start })?;
        let code = map
            .body_at(body_region)
            .ok_or(TranslationError::CallTargetOutsideImage { target: start })?;
        for (index, chunk) in code[offset..].as_chunks::<4>().0.iter().enumerate() {
            let word = u32::from_le_bytes(*chunk);
            let Ok(instruction) = arm64::decode(word, index * 4) else {
                // A word this engine cannot decode is the translator's own
                // refusal, not a target problem: the unit translation reports it
                // with the offset when it decodes this body for real.
                continue;
            };
            let Some(displacement) = branch_displacement(instruction) else {
                continue;
            };
            if !matches!(
                instruction,
                Arm64Instruction::Branch { .. } | Arm64Instruction::BranchLink { .. }
            ) {
                continue;
            }
            let here = start + (index as u64) * 4;
            let target = here as i64 + displacement;
            if target < 0 {
                continue;
            }
            let target = target as u64;
            if !map.contains(target) {
                return Err(TranslationError::CallTargetOutsideImage { target });
            }
            if starts.insert(target) {
                worklist.push(target);
            }
        }

        // A `br`/`blr` whose register provably holds a bound GOT slot names its
        // callee as surely as a direct call does, so the address it resolves to
        // is a unit start too. The seeding is bounded by construction: only an
        // address the map already holds is seeded, at most one per resolved
        // slot, and the visited set that terminates the direct walk terminates
        // this one as well.
        let instructions: Option<Vec<Arm64Instruction>> = code[offset..]
            .as_chunks::<4>()
            .0
            .iter()
            .enumerate()
            .map(|(index, chunk)| arm64::decode(u32::from_le_bytes(*chunk), index * 4).ok())
            .collect();
        let Some(instructions) = instructions else {
            // A word this engine cannot decode stops the indirect scan of this
            // body; the unit translation reports that word with its offset.
            continue;
        };
        let Ok(indirect) = indirect_targets(&instructions, start, Some(map)) else {
            // The refusal is the unit translation's to report, with the slot or
            // the register named. Nothing is seeded from a body that refuses.
            continue;
        };
        for target in indirect.into_values() {
            if !map.contains(target) {
                return Err(TranslationError::CallTargetOutsideImage { target });
            }
            if starts.insert(target) {
                worklist.push(target);
            }
        }
    }
    Ok(starts.into_iter().collect())
}

pub(crate) fn translate_unit(
    bodies: &[UnitBody<'_>],
    entry: u64,
) -> Result<Vec<u8>, TranslationError> {
    translate_unit_inner(bodies, entry, None, Options::default(), None)
}

/// Translate a unit with an explicit emission shape.
pub(crate) fn translate_unit_with_options(
    bodies: &[UnitBody<'_>],
    entry: u64,
    options: Options,
) -> Result<Vec<u8>, TranslationError> {
    translate_unit_inner(bodies, entry, None, options, None)
}

/// Translate the body at `entry` alone, with its calls resolved by `runtime`.
/// Translate the unit at `entry`, returning the code and the guest ranges it
/// covers.
///
/// The ranges are the unit's own bodies, from the address each begins at to the
/// address after its last instruction. The runtime records them beside the
/// cached block so that a body discovered later can evict every translation whose
/// bytes it invalidates - and the translator is the only thing that knows them:
/// reading the map afterwards would be a second copy of the same fact, made later,
/// and it drifts the moment a body is split.
/// A translated unit: the code, and the guest ranges it covers.
pub(crate) type TranslatedUnit = (Vec<u8>, Vec<(u64, u64)>);

pub(crate) fn translate_from_map_on_demand(
    map: &CodeMap,
    entry: u64,
    runtime: u64,
    options: Options,
) -> Result<TranslatedUnit, TranslationError> {
    // The entry body alone is the contract: a caller is judged on its own body,
    // so a callee's refusal is never the caller's (`docs/CALLS.md`, contract item
    // 2 and the coverage section's property 3, which is the eager closure's
    // measurement at `ec42e8d`). The closure below is an optimisation on top of
    // that contract and never a replacement for it: it is taken only when every
    // body in it lowers, and otherwise this translates exactly what it always
    // did and the calls dispatch.
    let closure = on_demand_unit_bodies(map, entry)?;
    let closure_error = if closure.len() > 1 {
        match translate_unit_on_demand(&closure, entry, runtime, map, options) {
            Ok(code) => return Ok((code, covered_ranges(&closure))),
            Err(error) => Some(error),
        }
    } else {
        None
    };
    let single = [unit_body_at(map, entry)?];
    match translate_unit_on_demand(&single, entry, runtime, map, options) {
        Ok(code) => Ok((code, covered_ranges(&single))),
        // The fallback's error is the only one the caller sees, and it is a
        // consequence rather than a cause: a body that branches into another
        // body it did not carry has no label to reach, so it reports a missing
        // label whatever stopped the unit from carrying it. Naming the first
        // failure beside the second is what makes that visible; the variant and
        // the caller's own judgement stay the fallback's.
        Err(TranslationError::BackendFailure { reason }) => {
            let reason = match closure_error {
                Some(error) => format!("{reason} (the unit attempt refused first: {error})"),
                None => reason,
            };
            Err(TranslationError::BackendFailure { reason })
        }
        Err(error) => Err(error),
    }
}

/// The guest ranges a unit's bodies occupy.
fn covered_ranges(bodies: &[UnitBody<'_>]) -> Vec<(u64, u64)> {
    bodies
        .iter()
        .map(|body| (body.address, body.address + body.code.len() as u64))
        .collect()
}

/// The body that starts at `address`.
///
/// It runs to the next address the map names in the same region, or to the end of
/// the region: a call into it stops at the next function, and a return address is
/// a body start because the map is split at call sites.
/// The start of the body that holds `address`, when the map has one there.
///
/// `unit_body_at` answers with a body that begins at the address it is given, so
/// it cannot answer this: a mid-body address needs the body it sits inside.
fn containing_body_start(map: &CodeMap, address: u64) -> Option<u64> {
    // `region_of` answers with the region that covers the address and where the
    // address sits inside it, which is exactly the body that holds it: a region
    // is a body in this map. Asking `body_at` instead answers only for a body's
    // first address, so it says `None` for every address in the middle.
    map.region_of(address).map(|(start, _)| start)
}

fn unit_body_at(map: &CodeMap, address: u64) -> Result<UnitBody<'_>, TranslationError> {
    let (region_start, offset) = map
        .region_of(address)
        .ok_or(TranslationError::CallTargetOutsideImage { target: address })?;
    let region = map
        .body_at(region_start)
        .ok_or(TranslationError::CallTargetOutsideImage { target: address })?;
    let mut end = region.len();
    // Only the addresses inside this region can bound this body, so the walk asks for
    // that window rather than for every address in the map. The whole-map walk cost the
    // map per body - 40,717 addresses, each one a tree descent - measured at 39 ms mean
    // per translation on `busybox ls /`.
    let region_end = region_start.saturating_add(region.len() as u64);
    for other in map.addresses_in(address.saturating_add(1), region_end) {
        if let Some((other_region, other_offset)) = map.region_of(other)
            && other_region == region_start
        {
            end = end.min(other_offset);
        }
    }
    if end <= offset {
        return Err(TranslationError::CallTargetOutsideImage { target: address });
    }
    Ok(UnitBody {
        address,
        code: &region[offset..end],
    })
}

/// The bodies one on-demand unit carries, in address order: the entry, the bodies
/// it calls or branches to, and the bodies those calls return into, transitively,
/// up to [`MAX_ON_DEMAND_UNIT_BODIES`].
///
/// Only an address the map already holds as a body is followed. An address
/// outside the image is not made known by the closure: it stays a dispatch, and
/// the runtime refuses it by name when the call executes. A body past the bound is
/// not followed either, so a call to it dispatches and the chain pays one loop
/// iteration instead of a longer first entry - which is the behaviour the bound is
/// for, and it is defined rather than a cliff.
fn on_demand_unit_bodies(map: &CodeMap, entry: u64) -> Result<Vec<UnitBody<'_>>, TranslationError> {
    let mut starts: std::collections::BTreeSet<u64> = [entry].into_iter().collect();
    let mut queue: std::collections::VecDeque<u64> = [entry].into_iter().collect();
    while let Some(start) = queue.pop_front() {
        if starts.len() >= MAX_ON_DEMAND_UNIT_BODIES {
            break;
        }
        let Ok(body) = unit_body_at(map, start) else {
            continue;
        };
        if !body.code.len().is_multiple_of(4) {
            continue;
        }
        let mut instructions = Vec::with_capacity(body.code.len() / 4);
        let mut decoded = true;
        for (index, chunk) in body.code.as_chunks::<4>().0.iter().enumerate() {
            match arm64::decode(u32::from_le_bytes(*chunk), index * 4) {
                Ok(instruction) => instructions.push(instruction),
                Err(_) => {
                    decoded = false;
                    break;
                }
            }
        }
        if !decoded {
            // A word this engine cannot decode is the unit translation's refusal
            // to report, with its offset. Nothing is followed from here.
            continue;
        }
        let follow = |target: u64,
                      starts: &mut std::collections::BTreeSet<u64>,
                      queue: &mut std::collections::VecDeque<u64>| {
            if starts.len() >= MAX_ON_DEMAND_UNIT_BODIES {
                return;
            }
            if map.body_at(target).is_some() && starts.insert(target) {
                queue.push_back(target);
            }
        };
        for (index, instruction) in instructions.iter().enumerate() {
            let here = start + (index as u64) * 4;
            if let Some(displacement) = branch_displacement(*instruction) {
                let target = here as i64 + displacement;
                if target >= 0 {
                    let target = target as u64;
                    follow(target, &mut starts, &mut queue);
                    // A branch - conditional as much as unconditional - may name
                    // an address inside a body rather than its start. The body
                    // that holds it is what has to be carried, so the branch has
                    // a label to reach and does not leave through the dispatcher,
                    // which refuses a mid-body entry.
                    if map.body_at(target).is_none()
                        && let Some(start) = containing_body_start(map, target)
                    {
                        follow(start, &mut starts, &mut queue);
                    }
                }
            }
            // A call returns to the instruction after it, and that instruction is
            // a body start because the map splits bodies at call sites. Including
            // it is what lets the return be a jump inside the unit rather than an
            // exit the dispatcher re-enters.
            if matches!(
                instruction,
                Arm64Instruction::BranchLink { .. } | Arm64Instruction::BranchLinkRegister { .. }
            ) {
                follow(here + 4, &mut starts, &mut queue);
            }
        }
        if let Ok(indirect) = indirect_targets(&instructions, start, Some(map)) {
            for target in indirect.into_values() {
                follow(target, &mut starts, &mut queue);
            }
        }
    }
    let mut bodies = Vec::with_capacity(starts.len());
    for start in starts {
        bodies.push(unit_body_at(map, start)?);
    }
    Ok(bodies)
}

/// Translate one body whose calls to other bodies are resolved at run time.
///
/// The block carries `runtime`, the address of the [`crate::runtime::TranslationRuntime`]
/// that produced it, and a call that leaves the body is emitted as a call to that
/// runtime rather than as a branch to a label. Nothing here needs to know whether
/// the callee lowers: the runtime decides that when the call executes.
/// The on-demand path, with an explicit emission shape.
pub(crate) fn translate_unit_on_demand(
    bodies: &[UnitBody<'_>],
    entry: u64,
    runtime: u64,
    map: &CodeMap,
    options: Options,
) -> Result<Vec<u8>, TranslationError> {
    translate_unit_inner(bodies, entry, Some((runtime, map)), options, Some(map))
}

fn translate_unit_inner(
    bodies: &[UnitBody<'_>],
    entry: u64,
    on_demand: Option<(u64, &CodeMap)>,
    options: Options,
    slots: Option<&CodeMap>,
) -> Result<Vec<u8>, TranslationError> {
    if bodies.is_empty() {
        return Err(TranslationError::EmptyInput);
    }

    let mut decoded: Vec<(u64, Vec<Arm64Instruction>)> = Vec::with_capacity(bodies.len());
    for body in bodies {
        if body.code.is_empty() {
            return Err(TranslationError::EmptyInput);
        }
        if !body.code.len().is_multiple_of(4) {
            let offset = body.code.len() / 4 * 4;
            return Err(TranslationError::TruncatedInstruction {
                offset,
                remaining: body.code.len() - offset,
            });
        }
        let mut instructions = Vec::with_capacity(body.code.len() / 4);
        for (index, chunk) in body.code.as_chunks::<4>().0.iter().enumerate() {
            let offset = index * 4;
            let word = u32::from_le_bytes(*chunk);
            let instruction = arm64::decode(word, offset)?;
            if !is_supported(instruction) {
                // The decoder read this word; this side will not emit it. The
                // variant says which, because the two refusals have different
                // next steps and used to be told apart only by the call stack.
                return Err(TranslationError::NotLowered { word, offset });
            }
            instructions.push(instruction);
        }
        decoded.push((body.address, instructions));
    }

    // Every instruction address in the unit, so a branch can be resolved to any
    // body rather than only to its own.
    let mut addresses: Vec<u64> = Vec::new();
    for (base, instructions) in &decoded {
        for index in 0..instructions.len() {
            addresses.push(base + (index as u64) * 4);
        }
    }
    // Bodies may be given in any order; every lookup below is a binary search,
    // so the list is sorted here rather than trusted.
    addresses.sort_unstable();
    let has_address = |address: u64| addresses.binary_search(&address).is_ok();

    for (base, instructions) in &decoded {
        for (index, instruction) in instructions.iter().enumerate() {
            let Some(displacement) = branch_displacement(*instruction) else {
                continue;
            };
            // `target` is body-relative, so a branch that leaves its body
            // backwards is a negative offset naming a lower address - not an
            // invalid target. The question is whether the address it names is
            // reachable, and that is asked of the address, the way
            // `discover_unit_blocks` asks it. Asking the offset first refused a
            // backward branch to a body the map holds, which is the same
            // situation a forward branch out of the body is in.
            let target = (index as i64) * 4 + displacement;
            let absolute = *base as i64 + target;
            if absolute < 0 {
                return Err(TranslationError::InvalidBranchTarget { target: absolute });
            }
            if !has_address(absolute as u64) {
                // A branch that leaves every body this unit carries is the
                // dispatcher's question, not this one's: the dispatcher names the
                // address it could not enter, with the guest state that existed
                // when the branch ran, and the run's discovery is what answers it.
                // Asking the map here instead made a function untranslatable
                // because of where one of its tail branches happened to point - a
                // stub the symbol table does not cover was enough to make the
                // epilogue that tail-calls it unreachable, which is how busybox's
                // exit path died.
                //
                // A branch that stays inside a carried body is still this
                // question: its target has to be an instruction the unit emits,
                // and a mid-instruction address is refused here as it always was.
                let carried = bodies.iter().any(|body| {
                    let start = body.address;
                    let address = absolute as u64;
                    address >= start && address < start + body.code.len() as u64
                });
                let dispatchable = on_demand.is_some() && !carried;
                if !dispatchable {
                    return Err(TranslationError::InvalidBranchTarget { target: absolute });
                }
            }
        }
    }

    // Every address any branch in the unit names. A branch target is a place
    // control flow genuinely starts, so it begins a block even when it lands in
    // the middle of another carried body: without this the branch has no label
    // to reach and has to leave through the dispatcher, which refuses a mid-body
    // entry - correctly, since that rule is about addresses the guest computes.
    let mut branch_targets: std::collections::BTreeSet<u64> = std::collections::BTreeSet::new();
    for (base, instructions) in &decoded {
        for (index, instruction) in instructions.iter().enumerate() {
            if let Some(displacement) = branch_displacement(*instruction) {
                let absolute = *base as i64 + (index as i64) * 4 + displacement;
                if absolute >= 0 {
                    branch_targets.insert(absolute as u64);
                }
            }
        }
    }

    let mut blocks_per_body = Vec::with_capacity(decoded.len());
    for (base, instructions) in &decoded {
        blocks_per_body.push(discover_unit_blocks(
            *base,
            instructions,
            &has_address,
            // Same rule as the validation above: on the on-demand path a target
            // outside every carried body belongs to the dispatcher, which names
            // it with the guest's state; a target inside one is still refused
            // here unless it is an address the unit emits.
            &|address: u64| {
                on_demand.is_some()
                    && !bodies.iter().any(|body| {
                        address >= body.address && address < body.address + body.code.len() as u64
                    })
            },
            &|address: u64| branch_targets.contains(&address),
        )?);
    }

    let entry_index = decoded
        .iter()
        .position(|(base, instructions)| *base == entry && !instructions.is_empty())
        .ok_or(TranslationError::InvalidBranchTarget {
            target: entry as i64,
        })?;

    let mut encoder = Encoder::new_unit(entry);
    encoder.shared_epilogue = options.shared_epilogue;
    encoder.watched_slot = options
        .watched_register
        .map(|index| register_offset(index as usize));
    if let Some((runtime, _)) = on_demand {
        encoder.runtime = Some(runtime);
        // Every body this unit carries counts as "here": a call to one of them is
        // a jump inside the unit rather than an exit the dispatcher re-enters.
        encoder.body_ranges = bodies
            .iter()
            .map(|body| (body.address, body.address + body.code.len() as u64))
            .collect();
    }
    let mut fixups = Vec::new();
    let mut labels: Vec<(u64, usize)> = Vec::new();
    encoder.enter();

    // The entry body first, so the host falls straight into it after the entry
    // sequence; the rest follow in the order they were given.
    let mut order: Vec<usize> = Vec::with_capacity(decoded.len());
    order.push(entry_index);
    for index in 0..decoded.len() {
        if index != entry_index {
            order.push(index);
        }
    }

    let body_addresses: std::collections::BTreeSet<u64> =
        bodies.iter().map(|body| body.address).collect();
    for &body_index in &order {
        let (base, instructions) = &decoded[body_index];
        encoder.guest_address = *base;
        encoder.unit_base = Some(*base);
        // Every `BR`/`BLR` in this body must resolve here, at translation time:
        // the register's value is not knowable later, and a jump to a guess is
        // the one thing the contract forbids.
        encoder.indirect = indirect_targets(instructions, *base, slots)?;
        // A resolved target that the unit cannot emit is a run-time backend
        // failure, so it is refused here instead. A direct branch's target is
        // validated at translation time; a resolved indirect one is the same
        // question and gets the same answer. The exception is a target that
        // leaves this body on the on-demand path: that one is dispatched through
        // the runtime, which translates it when it is reached.
        let end = base.saturating_add(instructions.len() as u64 * 4);
        for target in encoder.indirect.values() {
            let dispatched = on_demand.is_some() && (*target < *base || *target >= end);
            if !dispatched && !body_addresses.contains(target) {
                return Err(TranslationError::InvalidBranchTarget {
                    target: *target as i64,
                });
            }
        }
        for block in &blocks_per_body[body_index] {
            labels.push((base + (block.start as u64) * 4, encoder.code.len()));
            encoder.charge_steps(block.end - block.start, &mut fixups);
            for (index, instruction) in instructions
                .iter()
                .enumerate()
                .take(block.end)
                .skip(block.start)
            {
                if index != block.start {
                    labels.push((base + (index as u64) * 4, encoder.code.len()));
                }
                encoder.lower(*instruction, index * 4, &mut fixups);
            }
        }
        // Straight-line code that runs past the end of its body continues at the
        // next address when the map holds a body there: a map may cut a body
        // wherever it needs to, and the address after the last instruction is
        // where the next one starts. When it does not, this is the branch-target
        // fault it always was, unchanged - same body base, same fault code. The
        // distinction is worth keeping: the fault says the translator cut a
        // block where it should not have, and a dispatch refusal would say the
        // guest branched somewhere that is not code.
        //
        // The single-body path in `translate` has no map to consult, so a
        // fall-through there is still a fault, and that is correct: a caller
        // using it has taken responsibility for the body's boundary.
        let continues = on_demand
            .as_ref()
            .is_some_and(|(_, map)| map.body_at(end).is_some());
        if continues {
            encoder.emit_dispatched_call(end);
        } else {
            encoder.store_fault_site(*base);
            let guard = encoder.jmp_rel32();
            fixups.push(Fixup {
                rel32_offset: guard,
                target: FixupTarget::Invalid,
            });
        }
    }

    // The addresses a `ret` may legitimately return to: the instruction after
    // every call in the unit.
    let mut return_addresses: Vec<u64> = Vec::new();
    for (base, instructions) in &decoded {
        for (index, instruction) in instructions.iter().enumerate() {
            if matches!(
                instruction,
                Arm64Instruction::BranchLink { .. } | Arm64Instruction::BranchLinkRegister { .. }
            ) {
                return_addresses.push(base + (index as u64) * 4 + 4);
            }
        }
    }

    // A return address is the instruction after a call. When the call is the
    // last instruction of its body there is no instruction there: returning to
    // it falls off the end of the body, which is the branch-target fault, so
    // that address dispatches to the fault rather than to a label.
    labels.sort_by_key(|(address, _)| *address);
    let return_targets: Vec<(u64, FixupTarget)> = return_addresses
        .iter()
        .map(|&address| {
            let emitted = labels
                .binary_search_by_key(&address, |(label, _)| *label)
                .is_ok();
            let target = if emitted {
                FixupTarget::Guest(address)
            } else {
                FixupTarget::Invalid
            };
            (address, target)
        })
        .collect();

    let ret_dispatch_offset = encoder.code.len();
    encoder.emit_unit_return_dispatch(&return_targets, &mut fixups);

    let invalid_offset = encoder.code.len();
    encoder.emit_invalid_branch_fault();
    let invalid_leave = encoder.jmp_rel32();
    fixups.push(Fixup {
        rel32_offset: invalid_leave,
        target: FixupTarget::Leave,
    });

    let step_budget_offset = encoder.code.len();
    encoder.emit_step_budget_fault();
    let step_budget_leave = encoder.jmp_rel32();
    fixups.push(Fixup {
        rel32_offset: step_budget_leave,
        target: FixupTarget::Leave,
    });

    let leave_offset = encoder.code.len();
    encoder.emit_epilogue();
    encoder.patch_epilogue_jumps(leave_offset);

    // The map's bodies, for the one failure message that has to say whether a
    // missing label was a body the unit did not carry or an address that is not
    // code at all.
    let map_bodies: Vec<(u64, u64)> = on_demand
        .as_ref()
        .map(|(_, map)| {
            map.addresses()
                .filter_map(|start| map.body_at(start).map(|code| (start, code.len() as u64)))
                .collect()
        })
        .unwrap_or_default();
    patch_unit_fixups(
        &mut encoder.code,
        &fixups,
        &labels,
        UnitBodies {
            map: &map_bodies,
            carried: &encoder.body_ranges,
        },
        UnitStubs {
            ret_dispatch: ret_dispatch_offset,
            invalid: invalid_offset,
            step_budget: step_budget_offset,
            leave: leave_offset,
        },
    )?;
    Ok(encoder.code)
}

/// Discover reachable basic blocks in one body of a unit.
///
/// A branch that leaves the body is a terminator, not a local edge: it jumps to
/// another body and nothing falls through to it from here.
fn discover_unit_blocks(
    base: u64,
    instructions: &[Arm64Instruction],
    has_address: &impl Fn(u64) -> bool,
    dispatchable: &impl Fn(u64) -> bool,
    leader_at: &impl Fn(u64) -> bool,
) -> Result<Vec<BasicBlock>, TranslationError> {
    let len = instructions.len();
    let local_target =
        |index: usize, displacement: i64| -> Result<Option<usize>, TranslationError> {
            let offset = (index as i64) * 4 + displacement;
            // The guest address the branch names, computed from the
            // instruction's own address: `offset` is relative to the body, so
            // adding `base` is what turns it into an address. A refusal names
            // this address, never the body-relative offset.
            let target = base as i64 + offset;
            if target < 0 {
                return Err(TranslationError::InvalidBranchTarget { target });
            }
            if !has_address(target as u64) && !dispatchable(target as u64) {
                return Err(TranslationError::InvalidBranchTarget { target });
            }
            // A target below this body's start leaves the body just as a target
            // past its end does: it is a terminator here, not a local edge. Without
            // the lower bound the wrapped offset is used as an index, which is why
            // the branch validation has to admit a backward target before this can
            // be asked about one.
            if offset < 0 || offset % 4 != 0 || offset >= (len as i64) * 4 {
                return Ok(None);
            }
            Ok(Some((offset / 4) as usize))
        };

    let mut reachable = vec![false; len];
    // Seed with the body's first instruction and with every instruction a branch
    // in the unit names. A target inside this body that only a branch from
    // another body reaches is not reachable by fallthrough from here, and
    // seeding only index 0 marked it unreachable - so it never became a leader
    // and no label was emitted for it, however right `leader_at` was.
    let mut worklist: Vec<usize> = std::iter::once(0)
        .chain((0..len).filter(|index| leader_at(base + (*index as u64) * 4)))
        .collect();
    while let Some(index) = worklist.pop() {
        if index >= len || reachable[index] {
            continue;
        }
        reachable[index] = true;
        match instructions[index] {
            // A barrier retires, so control continues at the next instruction -
            // the same walk a hint takes. Emitting nothing is not the same as
            // ending the block: without this the instructions after a barrier
            // are never reached and the block hands back an address that is not
            // a body start.
            Arm64Instruction::Barrier { .. } | Arm64Instruction::Hint { .. } => {
                if index + 1 < len {
                    worklist.push(index + 1);
                }
            }
            Arm64Instruction::Branch { displacement } => {
                if let Some(target) = local_target(index, displacement)? {
                    worklist.push(target);
                }
            }
            Arm64Instruction::BranchLink { displacement } => {
                local_target(index, displacement)?;
                if index + 1 < len {
                    worklist.push(index + 1);
                }
            }
            Arm64Instruction::BranchCondition { displacement, .. }
            | Arm64Instruction::CompareBranch { displacement, .. }
            | Arm64Instruction::CompareBranch32 { displacement, .. }
            | Arm64Instruction::TestBitBranch { displacement, .. } => {
                if let Some(target) = local_target(index, displacement)? {
                    worklist.push(target);
                }
                if index + 1 < len {
                    worklist.push(index + 1);
                }
            }
            Arm64Instruction::VectorThreeSame { .. }
            | Arm64Instruction::VectorModifiedImmediate { .. }
            | Arm64Instruction::VectorDuplicate { .. }
            | Arm64Instruction::VectorDuplicateGeneral { .. }
            | Arm64Instruction::NarrowShift { .. }
            | Arm64Instruction::NarrowArithmetic { .. }
            | Arm64Instruction::VectorCompareZero { .. }
            | Arm64Instruction::VectorExtract { .. }
            | Arm64Instruction::VectorWriteback { .. }
            | Arm64Instruction::VectorLoadStructure { .. }
            | Arm64Instruction::VectorLoadStructurePair { .. }
            | Arm64Instruction::VectorLoadStore { .. }
            | Arm64Instruction::VectorLoadStoreRegisterOffset { .. } => {
                if index + 1 < len {
                    worklist.push(index + 1);
                }
            }
            Arm64Instruction::Return => {}
            _ => {
                if index + 1 < len {
                    worklist.push(index + 1);
                }
            }
        }
    }

    let mut leaders = vec![false; len];
    if len > 0 && reachable[0] {
        leaders[0] = true;
    }
    for (index, instruction) in instructions.iter().enumerate() {
        if !reachable[index] {
            continue;
        }
        // A branch anywhere in the unit that names this address makes it a
        // leader here, including when it is not the first instruction of a body.
        if leader_at(base + (index as u64) * 4) {
            leaders[index] = true;
        }
        let control = matches!(
            instruction,
            Arm64Instruction::Branch { .. }
                | Arm64Instruction::BranchLink { .. }
                | Arm64Instruction::BranchCondition { .. }
                | Arm64Instruction::CompareBranch { .. }
                | Arm64Instruction::CompareBranch32 { .. }
                | Arm64Instruction::TestBitBranch { .. }
                | Arm64Instruction::Return
        );
        if !control {
            continue;
        }
        if let Some(displacement) = branch_displacement(*instruction)
            && let Some(target) = local_target(index, displacement)?
            && reachable[target]
        {
            leaders[target] = true;
        }
        if index + 1 < len && reachable[index + 1] {
            leaders[index + 1] = true;
        }
    }

    let mut blocks = Vec::new();
    let mut index = 0;
    while index < len {
        if !reachable[index] {
            index += 1;
            continue;
        }
        let start = index;
        let mut end = index + 1;
        while end < len && reachable[end] && !leaders[end] {
            end += 1;
        }
        blocks.push(BasicBlock { start, end });
        index = end;
    }
    Ok(blocks)
}

/// Patch a unit's fixups, resolving branch targets by guest address.
/// How a logical instruction's second source is read: shifted, then inverted.
#[derive(Clone, Copy)]
struct SecondSource {
    shift: arm64::Shift,
    amount: u8,
    invert: bool,
}

/// What the unit's own stubs are, for the fixups that name them.
#[derive(Clone, Copy)]
struct UnitStubs {
    ret_dispatch: usize,
    invalid: usize,
    step_budget: usize,
    leave: usize,
}

/// The bodies a unit could have carried and the ones it did, for the failure
/// message that has to say which of the two an address belongs to.
#[derive(Clone, Copy)]
struct UnitBodies<'a> {
    map: &'a [(u64, u64)],
    carried: &'a [(u64, u64)],
}

fn patch_unit_fixups(
    code: &mut [u8],
    fixups: &[Fixup],
    labels: &[(u64, usize)],
    bodies: UnitBodies<'_>,
    stubs: UnitStubs,
) -> Result<(), TranslationError> {
    for fixup in fixups {
        let target = match fixup.target {
            FixupTarget::Guest(address) => labels
                .binary_search_by_key(&address, |(address, _)| *address)
                .ok()
                .map(|index| labels[index].1)
                .ok_or_else(|| {
                    // Three different bugs produce this failure and the message
                    // has to say which: an address that is not a body at all, a
                    // body the unit did not carry, or a carried body whose range
                    // covers the address without labelling it. A reader with the
                    // address alone cannot tell them apart.
                    let body = bodies.map
                        .iter()
                        .find(|(start, _)| *start == address)
                        .map(|(_, length)| format!("{length} bytes"))
                        .unwrap_or_else(|| "none".to_owned());
                    let covering = bodies.carried
                        .iter()
                        .find(|(start, end)| address >= *start && address < *end)
                        .map(|(start, end)| format!("{start:#x}..{end:#x}"))
                        .unwrap_or_else(|| "none".to_owned());
                    TranslationError::BackendFailure {
                        reason: format!(
                            "branch target address {address:#x} was not emitted (map body: {body}, carried range covering it: {covering})"
                        ),
                    }
                })?,
            FixupTarget::Instruction(_) => {
                return Err(TranslationError::BackendFailure {
                    reason: "a unit fixup named a body-relative offset".to_owned(),
                });
            }
            FixupTarget::RetDispatch => stubs.ret_dispatch,
            FixupTarget::Invalid => stubs.invalid,
            FixupTarget::StepBudget => stubs.step_budget,
            FixupTarget::Leave => stubs.leave,
        };
        let displacement = i64::try_from(target)
            .ok()
            .and_then(|target| {
                let next = i64::try_from(fixup.rel32_offset).ok()?.checked_add(4)?;
                target.checked_sub(next)
            })
            .and_then(|displacement| i32::try_from(displacement).ok())
            .ok_or_else(|| TranslationError::BackendFailure {
                reason: "translated branch displacement is out of range".to_owned(),
            })?;
        code[fixup.rel32_offset..fixup.rel32_offset + 4]
            .copy_from_slice(&displacement.to_le_bytes());
    }
    Ok(())
}

/// The mnemonic and register of a branch the engine cannot resolve, if this is
/// one.
///
/// `BR` and `BLR` name themselves in the refusal instead of falling into the
/// generic unsupported-instruction error, because a register target is a
/// different fact about a body than an instruction this engine has not learned:
/// it says the function's control flow leaves the code the instruction carries.
const fn indirect_call(instruction: Arm64Instruction) -> Option<(&'static str, u8)> {
    match instruction {
        Arm64Instruction::BranchRegister { rn } => Some(("BR", rn)),
        Arm64Instruction::BranchLinkRegister { rn } => Some(("BLR", rn)),
        _ => None,
    }
}

/// The scalar conversion helper: an integer to a double or the other way.
///
/// This is a helper rather than emitted code because every edge of the
/// architecture's rule is a case the host instruction answers differently:
/// `cvttsd2si` returns the integer indefinite for NaN and for anything out of
/// range, where the architecture saturates; and the unsigned conversions have
/// no host instruction at all on the 64-bit width. Rust's own float-to-integer
/// casts are defined as saturating with NaN to zero, which is the architecture's
/// rule, so the whole instruction is three casts and a match.
///
/// `kind` is `bit 0` signed, `bit 1` float-to-int, `bit 2` the 64-bit width.
pub(crate) extern "C" fn fp_convert_helper(
    context: *mut GuestContext,
    rd: u8,
    rn: u8,
    kind: u8,
) -> u64 {
    // SAFETY: the translated block passes its own live context, the register
    // numbers come from the encoding, and both register files are inside the
    // sandbox the context points at.
    let context = unsafe { &mut *context };
    let memory = unsafe { &mut *context.memory };
    let signed = kind & 1 != 0;
    let to_int = kind & 2 != 0;
    let wide = kind & 4 != 0;
    if to_int {
        let value =
            f64::from_le_bytes(memory.vector_register(rn as usize)[..8].try_into().unwrap());
        // The block stores this into its own frame: a write here would be lost
        // the next time the frame is committed.
        match (signed, wide) {
            (true, true) => value as i64 as u64,
            (true, false) => value as i32 as u64,
            (false, true) => value as u64,
            (false, false) => value as u32 as u64,
        }
    } else {
        // `Rn` 31 is the zero register in this form, not the stack pointer.
        let source = if rn == 31 {
            0
        } else {
            context.registers[usize::from(rn) & 0x1f]
        };
        let value = match (signed, wide) {
            (true, true) => (source as i64) as f64,
            (true, false) => (source as u32 as i32) as f64,
            (false, true) => source as f64,
            (false, false) => (source as u32) as f64,
        };
        let mut register = [0u8; 16];
        register[..8].copy_from_slice(&value.to_le_bytes());
        if rd != 31 {
            memory.set_vector_register(rd as usize, register);
        }
        0
    }
}

/// The address of the unsigned-shift helper, for the sandbox to call.
pub(crate) fn vector_shift_bridge_address() -> usize {
    vector_unsigned_shift_helper as *const () as usize
}

/// The address of the pairwise and logical helper, for the sandbox to call.
pub(crate) fn vector_pairwise_bridge_address() -> usize {
    vector_pairwise_helper as *const () as usize
}

/// The address of the scalar conversion helper, for the sandbox to call.
pub(crate) fn fp_convert_bridge_address() -> usize {
    fp_convert_helper as *const () as usize
}

/// The address of the atomic load-add helper, for the sandbox to call.
pub(crate) fn atomic_load_add_bridge_address() -> usize {
    atomic_load_add_helper as *const () as usize
}

/// `LDADD`, `LDADDA`, `LDADDL`, `LDADDAL`: read a 32- or 64-bit guest value,
/// add a register to it, write the sum back, and leave the old value in the
/// destination register.
///
/// **This is exact because the guest has one thread.** The emulator runs one
/// guest thread: `clone` is answered as a fork that copies the address space and
/// runs the child to its exit inside the parent's loop, so two guest threads can
/// never be resident, and the acquire and release bits have nothing to order
/// against. Under any model with two guest threads this lowering is a wrong
/// answer, not a slow one - a thread model invalidates it, and the ordered forms
/// would have to become real barriers.
pub(crate) extern "C" fn atomic_load_add_helper(
    context: *mut GuestContext,
    rn: u8,
    rs: u8,
    width: u8,
) -> u64 {
    // SAFETY: the translated block passes its own live context, the register
    // numbers come from the encoding, and the memory is inside the sandbox the
    // context points at.
    let context = unsafe { &mut *context };
    let base = if rn == 31 {
        context.sp
    } else {
        context.registers[rn as usize]
    };
    let addend = if rs == 31 {
        0
    } else {
        context.registers[rs as usize]
    };
    let memory = unsafe { &mut *context.memory };
    let mask = if width == 8 {
        u64::MAX
    } else {
        (1u64 << (u32::from(width) * 8)) - 1
    };
    let old = memory.read_width(base, u64::from(width)).unwrap_or(0) & mask;
    let sum = old.wrapping_add(addend) & mask;
    memory
        .write_width(base, u64::from(width), sum)
        .unwrap_or_default();
    // The old value is returned rather than written into the destination here:
    // the block keeps the guest's registers in its own frame and writes them
    // back on exit, so a direct write to the context would be overwritten.
    old
}

/// `ADDP`, `UMINP` and `ORN`.
///
/// Same exception as the shift helper, for the same reason and at a smaller
/// size: six words in the whole class on busybox, and semantics that are either
/// cross-lane (`ADDP`, `UMINP` read the concatenation of the two sources, so
/// every output lane is a sum or minimum of two named input lanes) or per-bit
/// with a negation (`ORN`). Hand-emitting those would be right until it was
/// silently wrong; the emitted path stays the default for everything that runs
/// hot.
///
/// `kind_and_q` carries the operation in its low bits and the `Q` bit in bit 7,
/// because a 64-bit arrangement zeroes the upper half of the destination and a
/// helper that ignored that would leave the previous register contents there.
pub(crate) extern "C" fn vector_pairwise_helper(
    context: *mut GuestContext,
    rd: u8,
    rn: u8,
    rm: u8,
    size: u8,
    kind_and_q: u8,
) {
    // SAFETY: the translated block passes its own live context, the register
    // numbers come from the encoding, and the vector file is inside the sandbox
    // the context points at.
    let memory = unsafe { &mut *(*context).memory };
    let width = usize::from(size);
    let lanes = 16 / width;
    let half = if kind_and_q & 0x80 == 0 { 8 } else { 16 };
    let left = memory.vector_register(rn as usize);
    let right = memory.vector_register(rm as usize);
    let read = crate::interpreter::read_lane;
    let write = crate::interpreter::write_lane;
    let mut out = [0u8; 16];
    match kind_and_q & 0x7f {
        // ADDP: the manual's pairwise rule reads the second source's lanes
        // first and the first source's after them, so lane 0 is `Vm[0]+Vm[1]`.
        0 => {
            let pick = |index: usize| -> u64 {
                if index < lanes {
                    read(&right[index * width..(index + 1) * width])
                } else {
                    let at = (index - lanes) * width;
                    read(&left[at..at + width])
                }
            };
            for lane in 0..lanes {
                write(
                    &mut out[lane * width..(lane + 1) * width],
                    pick(lane * 2).wrapping_add(pick(lane * 2 + 1)),
                );
            }
        }
        // UMINP: the same read, with the unsigned minimum instead of the sum.
        1 => {
            let pick = |index: usize| -> u64 {
                if index < lanes {
                    read(&right[index * width..(index + 1) * width])
                } else {
                    let at = (index - lanes) * width;
                    read(&left[at..at + width])
                }
            };
            for lane in 0..lanes {
                write(
                    &mut out[lane * width..(lane + 1) * width],
                    pick(lane * 2).min(pick(lane * 2 + 1)),
                );
            }
        }
        // ORN: `Vn | ~Vm`, per byte.
        _ => {
            for lane in 0..lanes {
                let at = lane * width;
                let a = read(&left[at..at + width]);
                let b = read(&right[at..at + width]);
                write(&mut out[at..at + width], a | !b);
            }
        }
    }
    out[half..].fill(0);
    memory.set_vector_register(rd as usize, out);
}

/// `UQSHL (register)` and `UQRSHL`: an unsigned saturating shift by a per-lane
/// signed count.
///
/// This is a helper rather than emitted code, and that is a deliberate exception
/// worth naming: a call out to Rust per instruction costs more than the emitted
/// sequences the other vector operations use, and it is acceptable here because
/// the operation is rare (33 words of the 88 in this class on busybox, counted
/// by `examples/three_same_census.rs`) and the semantics are
/// fiddly enough that hand-emitting sixteen lanes of signed-count shifts would be
/// right until it was silently wrong. The helper route is for operations that are
/// rare and semantically awkward; it is not the default, and a hot operation
/// belongs in the emitted path.
///
/// The count is the low `bits` of the corresponding element of the second source,
/// read as a signed value. A count at or beyond the element width saturates to
/// the largest value on the left and to zero on the right; a negative count
/// shifts right; and the rounding form adds half of the shift before shifting.
pub(crate) extern "C" fn vector_unsigned_shift_helper(
    context: *mut GuestContext,
    rd: u8,
    rn: u8,
    rm: u8,
    size: u8,
    round: u8,
) {
    // SAFETY: the translated block passes its own live context, the register
    // numbers come from the encoding, and the vector file is inside the sandbox
    // the context points at.
    let memory = unsafe { &mut *(*context).memory };
    let bits = u32::from(size) * 8;
    let mask = if bits == 64 {
        u64::MAX
    } else {
        (1u64 << bits) - 1
    };
    let value = memory.vector_register(rn as usize);
    let count = memory.vector_register(rm as usize);
    let read_lane = crate::interpreter::read_lane;
    let write_lane = crate::interpreter::write_lane;
    let mut out = [0u8; 16];
    let lanes = 16 / size as usize;
    for lane in 0..lanes {
        let at = lane * size as usize;
        let v = read_lane(&value[at..at + size as usize]) & mask;
        let raw = read_lane(&count[at..at + size as usize]) & mask;
        let shift = crate::arm64::sign_extend(raw, bits);
        let result = unsigned_saturating_shift(v, shift, bits, round != 0);
        write_lane(&mut out[at..at + size as usize], result);
    }
    memory.set_vector_register(rd as usize, out);
}

/// One lane of an unsigned saturating shift by a signed count.
pub fn unsigned_saturating_shift(value: u64, count: i64, bits: u32, round: bool) -> u64 {
    let mask = if bits == 64 {
        u64::MAX
    } else {
        (1u64 << bits) - 1
    };
    let value = value & mask;
    if count >= i64::from(bits) {
        return mask;
    }
    if count > 0 {
        let shifted = u128::from(value) << u32::try_from(count).expect("count fits");
        return if shifted > u128::from(mask) {
            mask
        } else {
            shifted as u64
        };
    }
    let right = u32::try_from(-count).expect("count fits");
    if right >= bits {
        return 0;
    }
    let mut wide = u128::from(value);
    if round && right > 0 {
        wide += 1u128 << (right - 1);
    }
    ((wide >> right) as u64) & mask
}

/// Whether the translator lowers this instruction today.
///
/// The element sizes below are not a list of decisions, they are one rule read
/// off the host. The host is x86-64 with SSE2 as the floor, and SSE2 answers
/// these questions at these widths and no others:
///
/// - integer minimum, maximum, saturating add and saturating subtract exist at
///   byte and word width (`pminub`/`pmaxub`/`paddsb`/`paddsw`/`psubusb`/
///   `psubusw` and their signed twins), and at doubleword width only as
///   *signed* operations or not at all - there is no unsigned 32-bit minimum
///   and no 32-bit saturating add;
/// - a byte-wise compare exists (`pcmpeqb`), and a word or doubleword compare
///   only through the operations that are defined per width (`pcmpeqw`,
///   `pcmpeqd`);
/// - there is no variable shift of any width: a shift by a per-lane count is a
///   scalar loop or nothing.
///
/// So an operation is lowered at a width when the host instruction computes
/// *that width's* answer, and it is refused when the nearest host instruction
/// would answer a different question. `CMHS` is the worked example: `pminub`
/// compared against the second source is the byte question, so `CMHS` is
/// lowered at byte and at doubleword (where the lowering is a scalar loop) and
/// refused at word, where borrowing the byte form would produce a plausible
/// wrong mask. `SQADD` is lowered at byte and word and refused at doubleword for
/// the same reason in the other direction. A width whose lowering would answer
/// a different question stays refused, and the refusal names the word rather
/// than lowering to something right for the common case and wrong at the edge.
///
/// When a width is missing, the question to ask is which of these three it is:
/// the host has no instruction for it, the lowering would answer the wrong
/// question, or nobody has written it yet. Only the third one is a bug.
const fn is_supported(instruction: Arm64Instruction) -> bool {
    matches!(
        instruction,
        Arm64Instruction::Hint { .. }
            | Arm64Instruction::Barrier { .. }
            | Arm64Instruction::Exception { .. }
            | Arm64Instruction::Add { .. }
            | Arm64Instruction::Sub { .. }
            | Arm64Instruction::AddImmediate { .. }
            | Arm64Instruction::SubImmediate { .. }
            | Arm64Instruction::AddImmediate32 { .. }
            | Arm64Instruction::SubImmediate32 { .. }
            | Arm64Instruction::CompareImmediate32 { .. }
            | Arm64Instruction::AddShifted32 { .. }
            | Arm64Instruction::SubShifted32 { .. }
            | Arm64Instruction::And32 { .. }
            | Arm64Instruction::Orr32 { .. }
            | Arm64Instruction::Eor32 { .. }
            | Arm64Instruction::MovRegister32 { .. }
            | Arm64Instruction::CompareRegister32 { .. }
            | Arm64Instruction::AddShifted { .. }
            | Arm64Instruction::ExtendedArithmetic { .. }
            | Arm64Instruction::SubShifted { .. }
            | Arm64Instruction::Adds { .. }
            | Arm64Instruction::Subs { .. }
            | Arm64Instruction::Adds32 { .. }
            | Arm64Instruction::Subs32 { .. }
            | Arm64Instruction::AddsImmediate32 { .. }
            | Arm64Instruction::SubsImmediate32 { .. }
            | Arm64Instruction::AddsImmediate { .. }
            | Arm64Instruction::SubsImmediate { .. }
            | Arm64Instruction::MovZero { .. }
            | Arm64Instruction::MultiplyAdd { .. }
            | Arm64Instruction::MultiplyAdd32 { .. }
            | Arm64Instruction::MultiplySub { .. }
            | Arm64Instruction::MultiplySub32 { .. }
            | Arm64Instruction::MultiplyHighUnsigned { .. }
            | Arm64Instruction::MultiplyHighSigned { .. }
            | Arm64Instruction::Extract { .. }
            | Arm64Instruction::Extract32 { .. }
            | Arm64Instruction::AndImmediate { .. }
            | Arm64Instruction::OrrImmediate { .. }
            | Arm64Instruction::EorImmediate { .. }
            | Arm64Instruction::AndsImmediate { .. }
            | Arm64Instruction::AndsShifted { .. }
            | Arm64Instruction::AndImmediate32 { .. }
            | Arm64Instruction::OrrImmediate32 { .. }
            | Arm64Instruction::EorImmediate32 { .. }
            | Arm64Instruction::MovImmediate32 { .. }
            | Arm64Instruction::MovKeep32 { .. }
            | Arm64Instruction::LoadSized { .. }
            | Arm64Instruction::StoreSized { .. }
            | Arm64Instruction::LoadStoreRegisterOffset { .. }
            | Arm64Instruction::And { .. }
            | Arm64Instruction::Orr { .. }
            | Arm64Instruction::Eor { .. }
            | Arm64Instruction::Lsl { .. }
            | Arm64Instruction::Lsr { .. }
            | Arm64Instruction::Asr { .. }
            | Arm64Instruction::VariableShift { .. }
            | Arm64Instruction::Divide { .. }
            | Arm64Instruction::MovRegister { .. }
            | Arm64Instruction::MovImmediate { .. }
            | Arm64Instruction::MovKeep { .. }
            | Arm64Instruction::Load { .. }
            | Arm64Instruction::Store { .. }
            | Arm64Instruction::LoadStoreIndexed { .. }
            | Arm64Instruction::CompareRegister { .. }
            | Arm64Instruction::CompareImmediate { .. }
            | Arm64Instruction::Branch { .. }
            | Arm64Instruction::BranchCondition { .. }
            | Arm64Instruction::CompareBranch { .. }
            | Arm64Instruction::CompareBranch32 { .. }
            | Arm64Instruction::ConditionalSelect { .. }
            | Arm64Instruction::ConditionalSelect32 { .. }
            | Arm64Instruction::TestBitBranch { .. }
            | Arm64Instruction::BranchLink { .. }
            | Arm64Instruction::LoadStorePair { .. }
            | Arm64Instruction::LoadStorePairSigned { .. }
            | Arm64Instruction::ReadSystemRegister { .. }
            | Arm64Instruction::WriteSystemRegister { .. }
            | Arm64Instruction::CompareAndSwap { .. }
            | Arm64Instruction::OneSource { .. }
            | Arm64Instruction::Swap { .. }
            | Arm64Instruction::MultiplyLong { .. }
            | Arm64Instruction::LoadExclusive { .. }
            | Arm64Instruction::StoreExclusive { .. }
            | Arm64Instruction::Bitfield { .. }
            | Arm64Instruction::VectorModifiedImmediate { .. }
            | Arm64Instruction::VectorDuplicate { .. }
            | Arm64Instruction::VectorDuplicateGeneral { .. }
            | Arm64Instruction::FpArithmetic { .. }
            | Arm64Instruction::FpCompare { .. }
            | Arm64Instruction::FpConditionalSelect { .. }
            | Arm64Instruction::FpMoveImmediate { .. }
            | Arm64Instruction::FpConvert { .. }
            | Arm64Instruction::FpConvertFormat { .. }
            | Arm64Instruction::FpNegate { .. }
            | Arm64Instruction::FpMove { .. }
            | Arm64Instruction::DataCacheZero { .. }
            | Arm64Instruction::ConditionalCompare { .. }
            | Arm64Instruction::VectorLoadStore {
                width: 1 | 2 | 4 | 8 | 16,
                ..
            }
            | Arm64Instruction::VectorLoadStoreRegisterOffset {
                width: 1 | 2 | 4 | 8 | 16,
                ..
            }
            | Arm64Instruction::VectorLoadStructure { .. }
            | Arm64Instruction::VectorLoadStructurePair { .. }
            | Arm64Instruction::NarrowShift { .. }
            | Arm64Instruction::VectorWriteback { .. }
            | Arm64Instruction::NarrowArithmetic { .. }
            | Arm64Instruction::VectorCompareZero { .. }
            | Arm64Instruction::VectorExtract { .. }
            // The 128-bit vector pair, offset form only: the image's class is
            // this one, and the indexed forms need the writeback the lowerer
            // does not do yet.
            | Arm64Instruction::VectorLoadStorePair {
                width: 4 | 8 | 16,
                ..
            }
            | Arm64Instruction::VectorThreeSame {
                op: arm64::VectorOperation::Eor
                    | arm64::VectorOperation::Orr
                    | arm64::VectorOperation::And
                    | arm64::VectorOperation::Add
                    | arm64::VectorOperation::Sub
                    | arm64::VectorOperation::Bit
                    | arm64::VectorOperation::UnsignedMaxPairwise,
                ..
            }
            // These three have a lowerable form only at the element sizes named:
            // the 64-bit saturating adds and the 64-bit element compare need
            // instructions above SSE2, so they stay refused rather than lower to
            // something that is right for the common case and wrong at the edge.
            | Arm64Instruction::VectorThreeSame {
                // `BIC` is bitwise, so the element size is the register width
                // question and not a lane question: one lowering covers it.
                op: arm64::VectorOperation::Bic
                    | arm64::VectorOperation::CompareEqual,
                size: 1 | 2 | 4,
                ..
            }
            | Arm64Instruction::VectorThreeSame {
                // `UABD` is `psubusb` in both directions and an `or`, which is
                // `max - min`; the word form is the same three instructions.
                op: arm64::VectorOperation::UnsignedAbsoluteDifference,
                size: 1 | 2,
                ..
            }
            | Arm64Instruction::AtomicLoadAdd {
                width: 4 | 8,
                ..
            }
            | Arm64Instruction::VectorThreeSame {
                // `ADDP` and `UMINP` read the concatenation of both sources, and
                // `ORN` is byte-wide: its `size` field is the operation selector,
                // so it arrives here at 8 with a byte lowering.
                op: arm64::VectorOperation::AddPairwise
                    | arm64::VectorOperation::UnsignedMinPairwise,
                size: 1 | 2,
                ..
            }
            | Arm64Instruction::VectorThreeSame {
                op: arm64::VectorOperation::Orn,
                size: 8,
                ..
            }
            | Arm64Instruction::VectorThreeSame {
                op: arm64::VectorOperation::SignedSaturatingAdd
                    | arm64::VectorOperation::UnsignedSaturatingAdd
                    | arm64::VectorOperation::UnsignedMin
                    | arm64::VectorOperation::UnsignedMax
                    | arm64::VectorOperation::UnsignedSaturatingSub
                    | arm64::VectorOperation::UnsignedHalvingSub
                    | arm64::VectorOperation::UnsignedShiftLeft
                    | arm64::VectorOperation::UnsignedRoundingShiftLeft,
                size: 1 | 2,
                ..
            }
            // The unsigned compare `a >= b` at byte and 32-bit lanes. The byte
            // form is `pminub` plus `pcmpeqb`, which SSE2 has; the 32-bit form
            // has no SSE2 unsigned minimum, so it is lowered lane by lane with a
            // scalar compare and a `sbb`/`not` to build the mask. The 16- and
            // 64-bit forms refuse until each has its own test rather than
            // lowering to something right at one width and wrong at the edge.
            | Arm64Instruction::VectorThreeSame {
                op: arm64::VectorOperation::CompareGreaterEqualUnsigned,
                size: 1 | 4,
                ..
            }
            | Arm64Instruction::BranchRegister { .. }
            | Arm64Instruction::BranchLinkRegister { .. }
            | Arm64Instruction::Adr { .. }
            | Arm64Instruction::Adrp { .. }
            | Arm64Instruction::Return
    )
}

/// Where each `BR`/`BLR` in a body goes, when its register provably holds a GOT
/// slot the map recorded.
///
/// A PLT stub reaches an imported function in three instructions: `adrp` puts a
/// page in a register, an `add` or the `ldr`'s own offset names the slot in that
/// page, the `ldr` loads the bound address, and `br` goes through it. The slot's
/// contents are guest memory the translator cannot read, so the loader records
/// what it wrote (M1 applies `GLOB_DAT` and `JUMP_SLOT`) and this reads that
/// record through the map.
///
/// Three outcomes, and the difference between them is the point:
///
/// - the register holds a recorded slot with an address in it: the call resolves
///   to that address, and it lowers like a direct call to it;
/// - the register holds a recorded slot whose value is zero: the loader did not
///   bind it, and the refusal names the slot, which is a value the caller can
///   look up, act on and report;
/// - the register holds something this analysis cannot follow: the existing
///   `IndirectCall` refusal stands, naming the register.
///
/// The analysis is deliberately conservative: any instruction it does not model
/// clears everything it knows, so a register is never credited with a value it
/// may not still hold.
fn indirect_targets(
    instructions: &[Arm64Instruction],
    guest_address: u64,
    map: Option<&CodeMap>,
) -> Result<std::collections::BTreeMap<usize, u64>, TranslationError> {
    let mut targets = std::collections::BTreeMap::new();

    // The analysis is per basic block, and every block starts from nothing. A
    // register fact that holds on the fall-through path does not hold on an edge
    // that branches into the block, and a `br` that is a join is reached by both.
    // Carrying the linear predecessor's state into it would resolve the branch
    // from a path the program may not take: a valid in-image target, no refusal,
    // no fault, and the wrong function.
    // A body whose branches leave it cannot be cut into blocks here, and that is
    // not this pass's refusal to make: the unit translation reports the branch
    // itself. Nothing is resolved from a body that cannot be cut up.
    let Ok(blocks) = discover_basic_blocks(instructions) else {
        return Ok(targets);
    };
    for block in blocks {
        let mut address_of: [Option<u64>; 32] = [None; 32];
        let mut slot_of: [Option<u64>; 32] = [None; 32];
        for (index, instruction) in instructions
            .iter()
            .enumerate()
            .take(block.end)
            .skip(block.start)
        {
            let instruction = *instruction;
            let offset = index * 4;
            match instruction {
                Arm64Instruction::Adrp { rd, immediate } => {
                    address_of.fill(None);
                    slot_of.fill(None);
                    let page = guest_address.wrapping_add(offset as u64) & !0xfff;
                    address_of[rd as usize] = Some(page.wrapping_add(immediate as u64));
                }
                Arm64Instruction::AddImmediate { rd, rn, immediate } => {
                    let base = address_of[rn as usize];
                    slot_of.fill(None);
                    address_of.fill(None);
                    address_of[rd as usize] = base.map(|base| base.wrapping_add(immediate));
                }
                Arm64Instruction::Load { rt, rn, offset } => {
                    let base = address_of[rn as usize];
                    let slot = base.map(|base| base.wrapping_add(offset as u64));
                    address_of.fill(None);
                    slot_of.fill(None);
                    slot_of[rt as usize] = slot;
                }
                Arm64Instruction::BranchRegister { rn }
                | Arm64Instruction::BranchLinkRegister { rn } => {
                    let mnemonic = if matches!(instruction, Arm64Instruction::BranchRegister { .. })
                    {
                        "BR"
                    } else {
                        "BLR"
                    };
                    match (slot_of[rn as usize], map) {
                        (Some(slot), Some(map)) => match map.slot_value(slot) {
                            Some(0) | None => {
                                return Err(TranslationError::UnresolvedCallTarget { slot });
                            }
                            Some(target) => {
                                targets.insert(index, target);
                            }
                        },
                        // No slot to resolve, or no map to resolve one against.
                        // Both are left unresolved and dispatched: a `BR` hands
                        // the register to the dispatcher, and a `BLR` does the
                        // same after storing the return address, which is the
                        // next instruction's address and is known here. The entry
                        // rule validates the target either way.
                        _ => {
                            let _ = mnemonic;
                        }
                    }
                    address_of.fill(None);
                    slot_of.fill(None);
                }
                _ => {
                    address_of.fill(None);
                    slot_of.fill(None);
                }
            }
        }
    }
    Ok(targets)
}

fn branch_displacement(instruction: Arm64Instruction) -> Option<i64> {
    match instruction {
        Arm64Instruction::Hint { .. } => None,
        Arm64Instruction::Branch { displacement }
        | Arm64Instruction::BranchCondition { displacement, .. }
        | Arm64Instruction::CompareBranch { displacement, .. }
        | Arm64Instruction::TestBitBranch { displacement, .. }
        | Arm64Instruction::CompareBranch32 { displacement, .. }
        | Arm64Instruction::BranchLink { displacement } => Some(displacement),
        _ => None,
    }
}

/// Resolve a branch displacement and reject targets outside the function body.
fn resolve_branch_target(
    index: usize,
    displacement: i64,
    instruction_count: usize,
) -> Result<usize, TranslationError> {
    let target = (index as i64)
        .checked_mul(4)
        .and_then(|pc| pc.checked_add(displacement))
        .ok_or(TranslationError::InvalidBranchTarget {
            target: displacement,
        })?;
    if target < 0 || target % 4 != 0 || target >= (instruction_count as i64) * 4 {
        return Err(TranslationError::InvalidBranchTarget { target });
    }
    Ok((target / 4) as usize)
}

fn validate_branch_targets(instructions: &[Arm64Instruction]) -> Result<(), TranslationError> {
    for (index, instruction) in instructions.iter().enumerate() {
        if let Some(displacement) = branch_displacement(*instruction) {
            resolve_branch_target(index, displacement, instructions.len())?;
        }
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct BasicBlock {
    start: usize,
    end: usize,
}

/// Discover reachable basic blocks, keeping every target inside the body.
fn discover_basic_blocks(
    instructions: &[Arm64Instruction],
) -> Result<Vec<BasicBlock>, TranslationError> {
    let len = instructions.len();
    let mut reachable = vec![false; len];
    let mut worklist = vec![0usize];
    while let Some(index) = worklist.pop() {
        if index >= len {
            return Err(TranslationError::InvalidBranchTarget {
                target: (index as i64) * 4,
            });
        }
        if reachable[index] {
            continue;
        }
        reachable[index] = true;
        let instruction = instructions[index];
        match instruction {
            // Hints (NOP, BTI, PACIA/AUTIA, WFI) retire and fall through; they
            // are not block terminators, so reachability continues past them.
            Arm64Instruction::Hint { .. } => {
                if index + 1 < len {
                    worklist.push(index + 1);
                }
            }
            Arm64Instruction::Branch { displacement } => {
                worklist.push(resolve_branch_target(index, displacement, len)?);
            }
            Arm64Instruction::BranchLink { displacement } => {
                worklist.push(resolve_branch_target(index, displacement, len)?);
                if index + 1 < len {
                    worklist.push(index + 1);
                }
            }
            Arm64Instruction::BranchCondition { displacement, .. }
            | Arm64Instruction::CompareBranch { displacement, .. }
            | Arm64Instruction::CompareBranch32 { displacement, .. }
            | Arm64Instruction::TestBitBranch { displacement, .. } => {
                worklist.push(resolve_branch_target(index, displacement, len)?);
                if index + 1 < len {
                    worklist.push(index + 1);
                }
            }
            Arm64Instruction::VectorThreeSame { .. }
            | Arm64Instruction::VectorModifiedImmediate { .. }
            | Arm64Instruction::VectorDuplicate { .. }
            | Arm64Instruction::VectorDuplicateGeneral { .. }
            | Arm64Instruction::NarrowShift { .. }
            | Arm64Instruction::NarrowArithmetic { .. }
            | Arm64Instruction::VectorCompareZero { .. }
            | Arm64Instruction::VectorWriteback { .. }
            | Arm64Instruction::VectorLoadStructure { .. }
            | Arm64Instruction::VectorLoadStructurePair { .. }
            | Arm64Instruction::VectorLoadStore { .. }
            | Arm64Instruction::VectorLoadStoreRegisterOffset { .. } => {
                if index + 1 < len {
                    worklist.push(index + 1);
                }
            }
            Arm64Instruction::Return => {}
            _ => {
                if index + 1 < len {
                    worklist.push(index + 1);
                }
            }
        }
    }

    let mut leaders = vec![false; len];
    if len > 0 && reachable[0] {
        leaders[0] = true;
    }
    for (index, instruction) in instructions.iter().enumerate() {
        if !reachable[index] {
            continue;
        }
        let control = matches!(
            instruction,
            Arm64Instruction::Branch { .. }
                | Arm64Instruction::BranchLink { .. }
                | Arm64Instruction::BranchCondition { .. }
                | Arm64Instruction::CompareBranch { .. }
                | Arm64Instruction::CompareBranch32 { .. }
                | Arm64Instruction::TestBitBranch { .. }
                | Arm64Instruction::Return
        );
        if !control {
            continue;
        }
        if let Some(displacement) = branch_displacement(*instruction) {
            let target = resolve_branch_target(index, displacement, len)?;
            if reachable[target] {
                leaders[target] = true;
            }
        }
        if index + 1 < len && reachable[index + 1] {
            leaders[index + 1] = true;
        }
    }

    let mut blocks = Vec::new();
    let mut index = 0;
    while index < len {
        if !reachable[index] {
            index += 1;
            continue;
        }
        let start = index;
        let mut end = index + 1;
        while end < len && reachable[end] && !leaders[end] {
            end += 1;
        }
        blocks.push(BasicBlock { start, end });
        index = end;
    }
    Ok(blocks)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FixupTarget {
    Instruction(usize),
    /// A guest address inside the translation unit.
    Guest(u64),
    RetDispatch,
    Invalid,
    StepBudget,
    Leave,
}

#[derive(Debug, Clone, Copy)]
struct Fixup {
    rel32_offset: usize,
    target: FixupTarget,
}

fn patch_fixups(
    code: &mut [u8],
    fixups: &[Fixup],
    labels: &[usize],
    ret_dispatch: usize,
    invalid: usize,
    step_budget: usize,
    leave: usize,
) -> Result<(), TranslationError> {
    for fixup in fixups {
        let target = match fixup.target {
            FixupTarget::Instruction(offset) => labels
                .get(offset / 4)
                .copied()
                .filter(|&label| label != usize::MAX)
                .ok_or_else(|| TranslationError::BackendFailure {
                    reason: format!("branch target offset {offset} was not emitted"),
                })?,
            FixupTarget::RetDispatch => ret_dispatch,
            FixupTarget::Invalid => invalid,
            FixupTarget::StepBudget => step_budget,
            FixupTarget::Leave => leave,
            FixupTarget::Guest(_) => {
                return Err(TranslationError::BackendFailure {
                    reason: "a single body produced a guest-address fixup".to_owned(),
                });
            }
        };
        let displacement = i64::try_from(target)
            .ok()
            .and_then(|target| {
                let next = i64::try_from(fixup.rel32_offset).ok()?.checked_add(4)?;
                target.checked_sub(next)
            })
            .and_then(|displacement| i32::try_from(displacement).ok())
            .ok_or_else(|| TranslationError::BackendFailure {
                reason: "translated branch displacement is out of range".to_owned(),
            })?;
        code[fixup.rel32_offset..fixup.rel32_offset + 4]
            .copy_from_slice(&displacement.to_le_bytes());
    }
    Ok(())
}

const RAX: u8 = 0;
const R8: u8 = 8;
const R9: u8 = 9;
const RSP: u8 = 4;
const R10: u8 = 10;
const R11: u8 = 11;

const RCX: u8 = 1;

const RDX: u8 = 2;
/// The first System V argument register, used by the shift helper's call.
const RDI: u8 = 7;

unsafe extern "C" {
    fn translation_core_read_memory_bridge();
    fn translation_core_write_memory_bridge();
    fn translation_core_read_memory_bridge8();
    fn translation_core_read_memory_bridge16();
    fn translation_core_read_memory_bridge32();
    fn translation_core_read_memory_bridge16b();
    fn translation_core_write_memory_bridge16b();
    fn translation_core_write_memory_bridge8();
    fn translation_core_write_memory_bridge16();
    fn translation_core_write_memory_bridge32();
    fn translation_core_read_memory_exclusive();
    fn translation_core_write_memory_exclusive();
    fn translation_core_record_sp_write();
    fn translation_core_record_register_write();
}
pub(crate) fn record_sp_write_bridge_address() -> usize {
    translation_core_record_sp_write as *const () as usize
}
pub(crate) fn record_register_write_bridge_address() -> usize {
    translation_core_record_register_write as *const () as usize
}
pub(crate) fn exclusive_bridge_addresses() -> (usize, usize) {
    (
        translation_core_read_memory_exclusive as *const () as usize,
        translation_core_write_memory_exclusive as *const () as usize,
    )
}
pub(crate) fn sized_memory_bridge_addresses() -> ([usize; 3], [usize; 3]) {
    (
        [
            translation_core_read_memory_bridge8 as *const () as usize,
            translation_core_read_memory_bridge16 as *const () as usize,
            translation_core_read_memory_bridge32 as *const () as usize,
        ],
        [
            translation_core_write_memory_bridge8 as *const () as usize,
            translation_core_write_memory_bridge16 as *const () as usize,
            translation_core_write_memory_bridge32 as *const () as usize,
        ],
    )
}

pub(crate) fn sixteen_byte_bridge_addresses() -> (usize, usize) {
    (
        translation_core_read_memory_bridge16b as *const () as usize,
        translation_core_write_memory_bridge16b as *const () as usize,
    )
}

pub(crate) fn memory_bridge_addresses() -> (usize, usize) {
    (
        translation_core_read_memory_bridge as *const () as usize,
        translation_core_write_memory_bridge as *const () as usize,
    )
}

core::arch::global_asm!(
    r#"
    .text
    .global translation_core_read_memory_bridge
    .type translation_core_read_memory_bridge,@function
translation_core_read_memory_bridge:
    push rax
    mov rdi, [rsp]
    mov rsi, [rsp + {memory_slot}]
    mov rdx, [rsp + {address_slot}]
    call {read_helper}
    add rsp, 8
    ret
    .size translation_core_read_memory_bridge, .-translation_core_read_memory_bridge

    .global translation_core_write_memory_bridge
    .type translation_core_write_memory_bridge,@function
translation_core_write_memory_bridge:
    push rax
    mov rdi, [rsp]
    mov rsi, [rsp + {memory_slot}]
    mov rdx, [rsp + {address_slot}]
    mov rcx, [rsp + {value_slot}]
    call {write_helper}
    add rsp, 8
    ret
    .size translation_core_write_memory_bridge, .-translation_core_write_memory_bridge
    .global translation_core_read_memory_bridge8
    .type translation_core_read_memory_bridge8,@function
translation_core_read_memory_bridge8:
    push rax
    mov rdi, [rsp]
    mov rsi, [rsp + {memory_slot}]
    mov rdx, [rsp + {address_slot}]
    call {read_helper8}
    add rsp, 8
    ret
    .size translation_core_read_memory_bridge8, .-translation_core_read_memory_bridge8
    .global translation_core_write_memory_bridge8
    .type translation_core_write_memory_bridge8,@function
translation_core_write_memory_bridge8:
    push rax
    mov rdi, [rsp]
    mov rsi, [rsp + {memory_slot}]
    mov rdx, [rsp + {address_slot}]
    mov rcx, [rsp + {value_slot}]
    call {write_helper8}
    add rsp, 8
    ret
    .size translation_core_write_memory_bridge8, .-translation_core_write_memory_bridge8
    .global translation_core_read_memory_bridge16
    .type translation_core_read_memory_bridge16,@function
translation_core_read_memory_bridge16:
    push rax
    mov rdi, [rsp]
    mov rsi, [rsp + {memory_slot}]
    mov rdx, [rsp + {address_slot}]
    call {read_helper16}
    add rsp, 8
    ret
    .size translation_core_read_memory_bridge16, .-translation_core_read_memory_bridge16
    .global translation_core_write_memory_bridge16
    .type translation_core_write_memory_bridge16,@function
translation_core_write_memory_bridge16:
    push rax
    mov rdi, [rsp]
    mov rsi, [rsp + {memory_slot}]
    mov rdx, [rsp + {address_slot}]
    mov rcx, [rsp + {value_slot}]
    call {write_helper16}
    add rsp, 8
    ret
    .size translation_core_write_memory_bridge16, .-translation_core_write_memory_bridge16
    .global translation_core_read_memory_bridge32
    .type translation_core_read_memory_bridge32,@function
translation_core_read_memory_bridge32:
    push rax
    mov rdi, [rsp]
    mov rsi, [rsp + {memory_slot}]
    mov rdx, [rsp + {address_slot}]
    call {read_helper32}
    add rsp, 8
    ret
    .size translation_core_read_memory_bridge32, .-translation_core_read_memory_bridge32
    .global translation_core_write_memory_bridge32
    .type translation_core_write_memory_bridge32,@function
translation_core_write_memory_bridge32:
    push rax
    mov rdi, [rsp]
    mov rsi, [rsp + {memory_slot}]
    mov rdx, [rsp + {address_slot}]
    mov rcx, [rsp + {value_slot}]
    call {write_helper32}
    add rsp, 8
    ret
    .size translation_core_write_memory_bridge32, .-translation_core_write_memory_bridge32

    .global translation_core_read_memory_exclusive
    .type translation_core_read_memory_exclusive,@function
translation_core_read_memory_exclusive:
    push rax
    mov rdi, [rsp]
    mov rsi, [rsp + {memory_slot}]
    mov rdx, [rsp + {address_slot}]
    mov rcx, [rsp + {width_slot}]
    call {read_exclusive_helper}
    add rsp, 8
    ret
    .size translation_core_read_memory_exclusive, .-translation_core_read_memory_exclusive

    .global translation_core_write_memory_exclusive
    .type translation_core_write_memory_exclusive,@function
translation_core_write_memory_exclusive:
    push rax
    mov rdi, [rsp]
    mov rsi, [rsp + {memory_slot}]
    mov rdx, [rsp + {address_slot}]
    mov rcx, [rsp + {value_slot}]
    mov r8, [rsp + {width_slot}]
    call {write_exclusive_helper}
    add rsp, 8
    ret
    .size translation_core_write_memory_exclusive, .-translation_core_write_memory_exclusive

    .global translation_core_record_sp_write
    .type translation_core_record_sp_write,@function
translation_core_record_sp_write:
    push rcx
    push rdx
    push rax
    mov rdi, [rsp]
    mov rsi, [rsp + {memory_slot} + 16]
    mov rdx, [rsp + {address_slot} + 16]
    mov rcx, [rsp + {value_slot} + 16]
    call {record_sp_write_helper}
    add rsp, 8
    pop rdx
    pop rcx
    ret
    .size translation_core_record_sp_write, .-translation_core_record_sp_write

    .global translation_core_record_register_write
    .type translation_core_record_register_write,@function
translation_core_record_register_write:
    push rcx
    push rdx
    push rax
    mov rdi, [rsp]
    mov rsi, [rsp + {memory_slot} + 16]
    mov rdx, [rsp + {address_slot} + 16]
    mov rcx, [rsp + {value_slot} + 16]
    call {record_register_write_helper}
    add rsp, 8
    pop rdx
    pop rcx
    ret
    .size translation_core_record_register_write, .-translation_core_record_register_write
    "#,
    memory_slot = const HELPER_MEMORY_SLOT + 16,
    address_slot = const HELPER_ADDRESS_SLOT + 16,
    value_slot = const HELPER_VALUE_SLOT + 16,
    read_helper = sym read_memory_helper,
    write_helper = sym write_memory_helper,
    read_helper8 = sym read_memory_helper8,
    write_helper8 = sym write_memory_helper8,
    read_helper16 = sym read_memory_helper16,
    write_helper16 = sym write_memory_helper16,
    read_helper32 = sym read_memory_helper32,
    write_helper32 = sym write_memory_helper32,
    width_slot = const TEMP_SLOT + 16,
    read_exclusive_helper = sym read_exclusive_helper,
    write_exclusive_helper = sym write_exclusive_helper,
    record_sp_write_helper = sym record_sp_write_helper,
    record_register_write_helper = sym record_register_write_helper,
);

// The sixteen-byte pair: the value is not in a register, so the bridge passes
// the address of the frame scratch instead of a value.
core::arch::global_asm!(
    r#"
    .text
    .global translation_core_read_memory_bridge16b
    .type translation_core_read_memory_bridge16b,@function
translation_core_read_memory_bridge16b:
    push rax
    mov rdi, [rsp]
    mov rsi, [rsp + {memory_slot}]
    mov rdx, [rsp + {address_slot}]
    lea rcx, [rsp + {scratch_slot}]
    call {read_helper16b}
    add rsp, 8
    ret
    .size translation_core_read_memory_bridge16b, .-translation_core_read_memory_bridge16b

    .global translation_core_write_memory_bridge16b
    .type translation_core_write_memory_bridge16b,@function
translation_core_write_memory_bridge16b:
    push rax
    mov rdi, [rsp]
    mov rsi, [rsp + {memory_slot}]
    mov rdx, [rsp + {address_slot}]
    lea rcx, [rsp + {scratch_slot}]
    call {write_helper16b}
    add rsp, 8
    ret
    .size translation_core_write_memory_bridge16b, .-translation_core_write_memory_bridge16b
    "#,
    memory_slot = const HELPER_MEMORY_SLOT + 16,
    address_slot = const HELPER_ADDRESS_SLOT + 16,
    scratch_slot = const SCRATCH_SLOT + 16,
    read_helper16b = sym read_memory_helper16b,
    write_helper16b = sym write_memory_helper16b,
);

/// Read sixteen bytes into `out`, reporting the first byte that faulted.
pub(crate) extern "C" fn read_memory_helper16b(
    context: *mut GuestContext,
    memory: *mut GuestMemory,
    address: u64,
    out: *mut u8,
) {
    // SAFETY: the translated block passes its own live context, sandbox and frame
    // scratch, and `out` names sixteen writable bytes in that frame.
    let memory = unsafe { &*memory };
    for index in 0..16u64 {
        match memory.read_width(address.wrapping_add(index), 1) {
            Ok(value) => unsafe { *out.wrapping_add(index as usize) = value as u8 },
            Err(_) => {
                // SAFETY: the same context pointer was supplied to the block.
                unsafe {
                    (*context).fault = 1;
                    (*context).fault_address = address.wrapping_add(index);
                    (*context).fault_address_valid = 1;
                }
                return;
            }
        }
    }
}

/// Write sixteen bytes from `src`, reporting the first byte that faulted.
pub(crate) extern "C" fn write_memory_helper16b(
    context: *mut GuestContext,
    memory: *mut GuestMemory,
    address: u64,
    src: *const u8,
) {
    // SAFETY: the same context pointer was supplied to the translated block, and `src`
    // names sixteen readable bytes in that frame.
    let watched = unsafe { &*context };
    for index in 0..16u64 {
        let value = unsafe { *src.wrapping_add(index as usize) };
        crate::runtime::record_store_watch(
            address.wrapping_add(index),
            1,
            u64::from(value),
            watched.registers,
            watched.sp,
            watched.pc,
            watched.fault_pc,
        );
    }
    // SAFETY: the translated block passes its own live context, sandbox and frame
    // scratch, and `src` names sixteen readable bytes in that frame.
    let memory = unsafe { &mut *memory };
    for index in 0..16u64 {
        let value = unsafe { *src.wrapping_add(index as usize) };
        if memory
            .write_width(address.wrapping_add(index), 1, u64::from(value))
            .is_err()
        {
            // SAFETY: the same context pointer was supplied to the block.
            unsafe {
                (*context).fault = 1;
                (*context).fault_address = address.wrapping_add(index);
                (*context).fault_address_valid = 1;
            }
            return;
        }
    }
}

extern "C" fn read_memory_helper8(
    context: *mut GuestContext,
    memory: *mut GuestMemory,
    address: u64,
) -> u64 {
    // SAFETY: the translated block receives these pointers from its live context.
    match unsafe { &*memory }.read_width(address, 1) {
        Ok(value) => value,
        Err(_) => {
            // SAFETY: the same context pointer was supplied to the translated block.
            unsafe {
                (*context).fault = 1;
                (*context).fault_address = address;
                (*context).fault_address_valid = 1;
            };
            0
        }
    }
}

extern "C" fn write_memory_helper8(
    context: *mut GuestContext,
    memory: *mut GuestMemory,
    address: u64,
    value: u64,
) {
    // SAFETY: the same context pointer was supplied to the translated block.
    let watched = unsafe { &*context };
    crate::runtime::record_store_watch(
        address,
        1,
        value,
        watched.registers,
        watched.sp,
        watched.pc,
        watched.fault_pc,
    );
    // SAFETY: the translated block receives these pointers from its live context.
    if unsafe { &mut *memory }
        .write_width(address, 1, value)
        .is_err()
    {
        // SAFETY: the same context pointer was supplied to the translated block.
        unsafe {
            (*context).fault = 1;
            (*context).fault_address = address;
            (*context).fault_address_valid = 1;
        };
    }
}

/// Record a write to the guest's stack pointer, for the ring a fault prints.
extern "C" fn record_sp_write_helper(
    _context: *mut GuestContext,
    memory: *mut GuestMemory,
    pc: u64,
    sp: u64,
) {
    // SAFETY: the translated block receives this pointer from its live context.
    unsafe { &mut *memory }.record_sp_write(pc, sp);
}

/// Record a write to the watched guest register, for the ring a host reads.
extern "C" fn record_register_write_helper(
    _context: *mut GuestContext,
    memory: *mut GuestMemory,
    pc: u64,
    value: u64,
) {
    // SAFETY: the translated block receives this pointer from its live context.
    unsafe { &mut *memory }.record_register_write(pc, value);
}

/// A load-exclusive: the load, then the monitor taken on the address.
extern "C" fn read_exclusive_helper(
    context: *mut GuestContext,
    memory: *mut GuestMemory,
    address: u64,
    width: u64,
) -> u64 {
    // SAFETY: the translated block receives these pointers from its live context.
    match unsafe { &mut *memory }.read_exclusive(address, width) {
        Ok(value) => value,
        Err(_) => {
            // SAFETY: the same context pointer was supplied to the translated block.
            unsafe {
                (*context).fault = 1;
                (*context).fault_address = address;
                (*context).fault_address_valid = 1;
            };
            0
        }
    }
}

/// A store-exclusive: zero when the monitor was still held, one when it was not.
extern "C" fn write_exclusive_helper(
    context: *mut GuestContext,
    memory: *mut GuestMemory,
    address: u64,
    value: u64,
    width: u64,
) -> u64 {
    // SAFETY: the translated block receives these pointers from its live context.
    match unsafe { &mut *memory }.write_exclusive(address, width, value) {
        Ok(status) => status,
        Err(_) => {
            // SAFETY: the same context pointer was supplied to the translated block.
            unsafe {
                (*context).fault = 1;
                (*context).fault_address = address;
                (*context).fault_address_valid = 1;
            };
            1
        }
    }
}

extern "C" fn read_memory_helper16(
    context: *mut GuestContext,
    memory: *mut GuestMemory,
    address: u64,
) -> u64 {
    // SAFETY: the translated block receives these pointers from its live context.
    match unsafe { &*memory }.read_width(address, 2) {
        Ok(value) => value,
        Err(_) => {
            // SAFETY: the same context pointer was supplied to the translated block.
            unsafe {
                (*context).fault = 1;
                (*context).fault_address = address;
                (*context).fault_address_valid = 1;
            };
            0
        }
    }
}

extern "C" fn write_memory_helper16(
    context: *mut GuestContext,
    memory: *mut GuestMemory,
    address: u64,
    value: u64,
) {
    // SAFETY: the same context pointer was supplied to the translated block.
    let watched = unsafe { &*context };
    crate::runtime::record_store_watch(
        address,
        2,
        value,
        watched.registers,
        watched.sp,
        watched.pc,
        watched.fault_pc,
    );
    // SAFETY: the translated block receives these pointers from its live context.
    if unsafe { &mut *memory }
        .write_width(address, 2, value)
        .is_err()
    {
        // SAFETY: the same context pointer was supplied to the translated block.
        unsafe {
            (*context).fault = 1;
            (*context).fault_address = address;
            (*context).fault_address_valid = 1;
        };
    }
}

extern "C" fn read_memory_helper32(
    context: *mut GuestContext,
    memory: *mut GuestMemory,
    address: u64,
) -> u64 {
    // SAFETY: the translated block receives these pointers from its live context.
    match unsafe { &*memory }.read_width(address, 4) {
        Ok(value) => value,
        Err(_) => {
            // SAFETY: the same context pointer was supplied to the translated block.
            unsafe {
                (*context).fault = 1;
                (*context).fault_address = address;
                (*context).fault_address_valid = 1;
            };
            0
        }
    }
}

extern "C" fn write_memory_helper32(
    context: *mut GuestContext,
    memory: *mut GuestMemory,
    address: u64,
    value: u64,
) {
    // SAFETY: the same context pointer was supplied to the translated block.
    let watched = unsafe { &*context };
    crate::runtime::record_store_watch(
        address,
        4,
        value,
        watched.registers,
        watched.sp,
        watched.pc,
        watched.fault_pc,
    );
    // SAFETY: the translated block receives these pointers from its live context.
    if unsafe { &mut *memory }
        .write_width(address, 4, value)
        .is_err()
    {
        // SAFETY: the same context pointer was supplied to the translated block.
        unsafe {
            (*context).fault = 1;
            (*context).fault_address = address;
            (*context).fault_address_valid = 1;
        };
    }
}

extern "C" fn read_memory_helper(
    context: *mut GuestContext,
    memory: *mut GuestMemory,
    address: u64,
) -> u64 {
    // SAFETY: the translated block receives these pointers from its live context.
    match unsafe { &*memory }.read_u64(address) {
        Ok(value) => value,
        Err(_) => {
            // SAFETY: the same context pointer was supplied to the translated block.
            unsafe {
                (*context).fault = 1;
                (*context).fault_address = address;
                (*context).fault_address_valid = 1;
            };
            0
        }
    }
}

extern "C" fn write_memory_helper(
    context: *mut GuestContext,
    memory: *mut GuestMemory,
    address: u64,
    value: u64,
) {
    // SAFETY: the same context pointer was supplied to the translated block.
    let watched = unsafe { &*context };
    crate::runtime::record_store_watch(
        address,
        8,
        value,
        watched.registers,
        watched.sp,
        watched.pc,
        watched.fault_pc,
    );
    // SAFETY: the translated block receives these pointers from its live context.
    if unsafe { &mut *memory }.write_u64(address, value).is_err() {
        // SAFETY: the same context pointer was supplied to the translated block.
        unsafe {
            (*context).fault = 1;
            (*context).fault_address = address;
            (*context).fault_address_valid = 1;
        };
    }
}

/// System V argument registers that carry the guest `X0..=X5` on entry.
const ARGUMENT_REGISTERS: [u8; 6] = [7, 6, 2, 1, 8, 9];

/// Byte sink for the x86_64 the translator emits.
///
/// Register convention, fixed here and used by every path: rsp is the frame
/// base; rdi, rsi, rdx, rcx, r8 and r9 carry guest X0..=X5 from the moment a
/// block is entered, so they are guest state until the entry spill writes them
/// to the frame. After the spill every guest value lives in the frame, so the
/// remaining registers are scratch between instructions and nothing is kept
/// live across a helper call.
struct Encoder {
    code: Vec<u8>,
    guest_address: u64,
    /// The guest address the block this encoder is part of was entered at.
    /// Every site that names an address emits `[ctx.pc] + (absolute -
    /// block_entry)`, never the address itself.
    block_entry: u64,
    /// The guest address of the instruction being lowered, for the stack
    /// pointer ring.
    current_pc: u64,
    /// The frame slot of the watched guest register, when a host set one.
    watched_slot: Option<usize>,
    /// Set when the instruction being lowered has written that slot.
    pending_register_write: bool,
    /// Whether an instruction's own lowering is running. The block's entry and
    /// exit copies move every register slot too, and those are not guest
    /// writes: they are the block loading and storing the context it was given.
    lowering: bool,
    /// When set, this encoder is emitting one body of a translation unit and
    /// branch targets are resolved as guest addresses against the unit.
    unit_base: Option<u64>,
    /// When set, a call that leaves the emitted body is not resolved here: the
    /// block calls the runtime at this address, which translates the target the
    /// first time it executes and caches it.
    runtime: Option<u64>,
    /// The guest address ranges of the bodies this unit carries, when a call may
    /// leave it. A call to an address inside one of them is a jump within the
    /// unit; anything else exits to the dispatcher.
    body_ranges: Vec<(u64, u64)>,
    /// Emit one epilogue at the end of the block and jump to it from every exit,
    /// rather than emitting an identical copy of it at each exit path.
    shared_epilogue: bool,
    /// The rel32 displacements of the exit jumps waiting for that epilogue.
    epilogue_jumps: Vec<usize>,
    /// Where each `BR`/`BLR` in the body being emitted goes, by instruction
    /// index. Every one of them is resolved before lowering starts.
    indirect: std::collections::BTreeMap<usize, u64>,
}

/// The width and sign of one guest memory access, carried together so a
/// lowering function's argument list stays readable.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct MemoryAccess {
    width: u8,
    signed: bool,
}

/// The fields of one register-pair access, so the lowering takes one argument
/// rather than seven and the dispatch reads as a value rather than a list.
struct PairAccess {
    rt: u8,
    rt2: u8,
    rn: u8,
    offset: i64,
    load: bool,
    mode: arm64::AddressMode,
    width: u8,
    /// Sign-extend each loaded word into its 64-bit register (`LDPSW`).
    signed: bool,
}

impl Encoder {
    fn new(guest_address: u64) -> Self {
        Self {
            code: Vec::new(),
            guest_address,
            block_entry: guest_address,
            current_pc: guest_address,
            watched_slot: None,
            pending_register_write: false,
            lowering: false,
            unit_base: None,
            runtime: None,
            body_ranges: Vec::new(),
            shared_epilogue: false,
            epilogue_jumps: Vec::new(),
            indirect: std::collections::BTreeMap::new(),
        }
    }

    /// Start a unit body: branches resolve to guest addresses, and `bl` writes
    /// a guest address into `X30` rather than a body-relative offset.
    fn new_unit(guest_address: u64) -> Self {
        Self {
            code: Vec::new(),
            guest_address,
            block_entry: guest_address,
            current_pc: guest_address,
            watched_slot: None,
            pending_register_write: false,
            lowering: false,
            unit_base: Some(guest_address),
            runtime: None,
            body_ranges: Vec::new(),
            shared_epilogue: false,
            epilogue_jumps: Vec::new(),
            indirect: std::collections::BTreeMap::new(),
        }
    }

    /// Emit `reg = [ctx.pc] + (absolute - block_entry)`.
    ///
    /// Every site that names a guest address goes through here, so no site can
    /// bake one in. The translator knows the offset from the block's entry; the
    /// entry itself is read from the context when the block runs. A delta that
    /// does not fit a sign-extended `imm32` goes through `R11`, which every
    /// caller of this helper already treats as clobbered.
    fn guest_address(&mut self, reg: u8, absolute: u64) {
        // Zero is the single-body path's "no site" marker, not a code address:
        // it must not be computed from `pc`. Computing it as `0 - block_entry`
        // yields the right value and different bytes at every address, which is
        // exactly what a byte comparison forbids.
        if absolute == 0 {
            self.mov_imm64(reg, 0);
            return;
        }
        let delta = absolute.wrapping_sub(self.block_entry);
        self.load_frame(reg, CONTEXT_SLOT);
        self.mem_op(
            0x8b,
            reg,
            reg,
            std::mem::offset_of!(GuestContext, pc) as i32,
        );
        match i32::try_from(delta as i64) {
            Ok(immediate) => self.add_immediate(reg, immediate),
            Err(_) => {
                // The scratch must not be the destination: `add r, r` is twice
                // the delta with the loaded pc gone, which is wrong code rather
                // than a refusal. `R11` is the destination at two sites -
                // `record_register_slot` and the unit's return dispatch - and both
                // already treat `R10` as clobbered (the first saves it to
                // `TEMP2_SLOT`, the second never uses it), so the far path takes
                // `R10` there and `R11` everywhere else.
                let scratch = if reg == R11 { R10 } else { R11 };
                self.mov_imm64(scratch, delta);
                self.alu_register(0x01, reg, scratch); // add reg, scratch
            }
        }
    }

    /// Where a branch in this body goes, as the fixup that will patch it.
    fn branch_fixup_target(&self, offset: usize, displacement: i64) -> FixupTarget {
        let target = branch_target(offset, displacement);
        match self.unit_base {
            // `target` is body-relative and may be negative: a branch that
            // leaves its body backwards names a lower address, so the addition is
            // wrapping rather than overflowing.
            Some(base) => FixupTarget::Guest(base.wrapping_add(target as u64)),
            None => FixupTarget::Instruction(target),
        }
    }

    /// Reserve the frame, spill the argument registers and pick up the
    /// context pointer.
    fn enter(&mut self) {
        self.adjust_rsp(5, FRAME_SIZE as u32); // sub rsp, FRAME_SIZE
        for (index, host) in ARGUMENT_REGISTERS.into_iter().enumerate() {
            self.store_frame(register_offset(index), host);
        }
        // The seventh argument sits one word above the return address, which
        // is FRAME_SIZE past the reserved frame.
        self.load_frame(R11, FRAME_SIZE + 8);
        self.store_frame(CONTEXT_SLOT, R11);
        // `X6..=X30` come out of the context rather than being zeroed here. The
        // entry contract carries `X0..=X5` in the host's argument registers, and
        // nothing carries the rest: a block entered by `dispatch_call` is entered
        // by the same contract, so zeroing these would give a callee an empty
        // register file and its write-back would erase the caller's. The context
        // is where the caller's file is, so that is where they come from. A host
        // entry whose context holds zeros still gets zeros, which is what it had
        // before.
        for index in ARGUMENT_REGISTERS.len()..GUEST_REGISTERS {
            self.load_base(R11, register_offset(index) as i32);
            self.store_frame(register_offset(index), RAX);
        }
        self.load_base(R11, SP_OFFSET as i32);
        self.store_frame(SP_OFFSET, RAX);
        self.load_base(R11, NZCV_OFFSET as i32);
        self.and_immediate(RAX, 0xff);
        self.store_byte_frame(NZCV_OFFSET, RAX);
        // The budget belongs to the call chain, not to this entry: a callee is
        // entered with whatever its caller had left. The host boundary sets the
        // allowance once, when it enters the chain.
        self.load_base(R11, std::mem::offset_of!(GuestContext, steps) as i32);
        self.store_frame(STEPS_SLOT, RAX);
        // A block that ends the chain leaves both of these at zero; the exits
        // that hand an address out overwrite the first, and the one exit that
        // returns through the root overwrites the second.
        self.code.extend_from_slice(&[0x31, 0xc0]); // xor eax, eax
        self.store_frame(NEXT_SLOT, RAX);
        self.store_frame(RETURN_SLOT, RAX);
    }

    /// Charge `steps` guest instructions against the call's budget.
    ///
    /// Charging a whole basic block at its entry counts every executed
    /// instruction exactly once, and costs two host instructions per block
    /// rather than two per guest instruction. The block leaves when the
    /// subtraction borrows, which allows exactly `MAX_EXECUTION_STEPS`
    /// instructions before the next entry trips: the same allowance the
    /// interpreter gives, though the interpreter checks before each step and so
    /// can trip up to one block earlier.
    fn charge_steps(&mut self, steps: usize, fixups: &mut Vec<Fixup>) {
        // sub qword [rsp + STEPS_SLOT], steps
        self.code.extend_from_slice(&[0x48, 0x81, 0xac, 0x24]);
        self.code
            .extend_from_slice(&(STEPS_SLOT as u32).to_le_bytes());
        self.code.extend_from_slice(&(steps as u32).to_le_bytes());
        // jb step_budget: the subtraction borrowed, so the budget is spent.
        let rel32 = self.jcc_rel32(0x2);
        fixups.push(Fixup {
            rel32_offset: rel32,
            target: FixupTarget::StepBudget,
        });
    }

    fn emit_step_budget_fault(&mut self) {
        self.load_frame(R11, CONTEXT_SLOT);
        self.mov_imm64(RAX, STEP_BUDGET_FAULT);
        self.store_base(R11, std::mem::offset_of!(GuestContext, fault) as i32, RAX);
    }

    /// Copy the register file back out through the context and return `X0`.
    /// Copy the frame's guest state into the context, which is what `leave`
    /// does before it returns. A call that leaves the body hands the callee the
    /// same state this way.
    fn commit_frame(&mut self) {
        self.load_frame(R11, CONTEXT_SLOT);
        for index in 0..GUEST_REGISTERS {
            self.load_frame(RAX, register_offset(index));
            self.store_base(R11, register_offset(index) as i32, RAX);
        }
        self.load_frame(RAX, SP_OFFSET);
        self.store_base(R11, SP_OFFSET as i32, RAX);
        self.load_byte_frame_zero(RAX, NZCV_OFFSET);
        self.store_base(R11, NZCV_OFFSET as i32, RAX);
        // The callee continues this chain's budget rather than starting a new one.
        self.load_frame(RAX, STEPS_SLOT);
        self.store_base(R11, std::mem::offset_of!(GuestContext, steps) as i32, RAX);
    }

    /// Emit a call the runtime resolves: the target is an address, not a label,
    /// so the caller lowers whether or not the callee can be translated now.
    fn emit_dispatched_call(&mut self, target: u64) {
        // The callee is entered by the chain's dispatcher, not from here: this
        // block commits its live state to the context, hands the address out
        // through `Outcome.next`, and returns. A host call per guest level is
        // what made a deep chain overflow the host stack; a returned address
        // costs one loop iteration and no stack at all.
        self.commit_frame();
        self.guest_address(RAX, target);
        self.store_frame(NEXT_SLOT, RAX);
        self.leave();
    }

    /// Point every recorded exit jump at the shared epilogue.
    fn patch_epilogue_jumps(&mut self, target: usize) {
        for site in std::mem::take(&mut self.epilogue_jumps) {
            self.patch_rel32(site, target);
        }
    }

    /// Patch a rel32 already reserved at `offset` so it jumps to `target`.
    ///
    /// The displacement must fit in a signed 32-bit field. It cannot fail in
    /// practice - a jump to the shared epilogue is bounded by the length of the
    /// block it is in, and a block is one function body - but a silent `as i32`
    /// would truncate into a jump somewhere else entirely, so this refuses
    /// instead of writing a displacement it cannot represent.
    fn patch_rel32(&mut self, offset: usize, target: usize) {
        let displacement = target as i64 - (offset as i64 + 4);
        let displacement = i32::try_from(displacement).unwrap_or_else(|_| {
            panic!(
                "a rel32 displacement of {displacement} bytes does not fit: the block is too \
                 large for a direct jump, and truncating it would jump somewhere else"
            )
        });
        self.code[offset..offset + 4].copy_from_slice(&displacement.to_le_bytes());
    }

    /// Emit a conditional branch whose taken path leaves the body: the taken
    /// path dispatches the target and returns, the fall-through stays here.
    fn emit_conditional_dispatch(&mut self, opcode: u8, target: u64) {
        let taken = self.jcc_rel32(opcode);
        let skip = self.jmp_rel32();
        let dispatch = self.code.len();
        self.patch_rel32(taken, dispatch);
        self.emit_dispatched_call(target);
        self.leave();
        let end = self.code.len();
        self.patch_rel32(skip, end);
    }

    /// Whether a call to `target` leaves the body being emitted.
    fn leaves_body(&self, target: u64) -> bool {
        if self.runtime.is_none() || self.body_ranges.is_empty() {
            return false;
        }
        !self
            .body_ranges
            .iter()
            .any(|(start, end)| target >= *start && target < *end)
    }

    fn leave(&mut self) {
        if self.shared_epilogue {
            // The epilogue is emitted once, at the end of the block; every exit
            // path reaches it by jumping rather than carrying its own copy.
            let site = self.jmp_rel32();
            self.epilogue_jumps.push(site);
            return;
        }
        self.emit_epilogue();
    }

    /// Write the guest register file back to the context and return.
    ///
    /// This is the one sequence every exit path runs, whether it is emitted
    /// inline at each of them or once at the end of the block.
    fn emit_epilogue(&mut self) {
        self.load_frame(R11, CONTEXT_SLOT);
        for index in 0..GUEST_REGISTERS {
            self.load_frame(RAX, register_offset(index));
            self.store_base(R11, register_offset(index) as i32, RAX);
        }
        self.load_frame(RAX, SP_OFFSET);
        self.store_base(R11, SP_OFFSET as i32, RAX);
        self.load_byte_frame_zero(RAX, NZCV_OFFSET);
        self.store_base(R11, NZCV_OFFSET as i32, RAX);
        // What is left of the chain's budget goes back to the context, so the
        // caller's caller sees the same allowance the chain has had all along.
        self.load_frame(RAX, STEPS_SLOT);
        self.store_base(R11, std::mem::offset_of!(GuestContext, steps) as i32, RAX);
        // The block returns `Outcome { result, next }` in `rax:rdx`: the guest
        // `X0` the chain ends with, where it has always been, and the address the
        // chain continues at, or zero. Nothing here calls the dispatcher; the dispatcher is the loop
        // that entered this block, and it is the only host frame the chain grows.
        self.load_frame(RDX, NEXT_SLOT);
        self.load_frame(RAX, RETURN_SLOT);
        self.store_base(
            R11,
            std::mem::offset_of!(GuestContext, returned) as i32,
            RAX,
        );
        self.load_frame(RAX, register_offset(0));
        self.adjust_rsp(0, FRAME_SIZE as u32); // add rsp, FRAME_SIZE
        self.code.push(0xc3); // ret
    }

    fn lower(&mut self, instruction: Arm64Instruction, offset: usize, fixups: &mut Vec<Fixup>) {
        self.lowering = true;
        self.lower_inner(instruction, offset, fixups);
        self.lowering = false;
        if self.pending_register_write {
            self.pending_register_write = false;
            if let Some(slot) = self.watched_slot {
                self.record_register_slot(slot, "record_register_write_bridge");
            }
        }
    }

    fn lower_inner(
        &mut self,
        instruction: Arm64Instruction,
        offset: usize,
        fixups: &mut Vec<Fixup>,
    ) {
        self.current_pc = self.guest_address.wrapping_add(offset as u64);
        match instruction {
            Arm64Instruction::Hint { .. } => {}
            // A barrier on one guest thread: `DMB` and `DSB` order accesses
            // between observers and there is one, and `ISB` discards fetched
            // instructions while none is fetched across a body boundary here.
            // An `mfence` would buy nothing and serialise every path.
            Arm64Instruction::Barrier { .. } => {}
            Arm64Instruction::ConditionalSelect {
                rd,
                rn,
                rm,
                condition,
                op,
            } => self.lower_conditional_select(rd, rn, rm, condition, op, true),
            Arm64Instruction::ConditionalSelect32 {
                rd,
                rn,
                rm,
                condition,
                op,
            } => self.lower_conditional_select(rd, rn, rm, condition, op, false),

            Arm64Instruction::Adr { rd, immediate } => {
                // The label's own address, not its page: the PC of this
                // instruction plus the signed byte offset.
                let address = self
                    .guest_address
                    .wrapping_add(offset as u64)
                    .wrapping_add(immediate as u64);
                self.guest_address(RAX, address);
                if rd != 31 {
                    self.store_register_or_discard(rd, RAX);
                }
            }
            Arm64Instruction::Adrp { rd, immediate } => {
                let address = self.guest_address.wrapping_add(offset as u64);
                let page = address & !0xfff;
                self.guest_address(RAX, page.wrapping_add(immediate as u64));
                if rd != 31 {
                    self.store_register_or_discard(rd, RAX);
                }
            }
            // `add`/`sub` register, shifted-register variant: a field of 31 is
            // the zero register in all three positions, never the stack
            // pointer. `neg xd, xm` is `sub xd, xzr, xm` and lands here, so
            // reading 31 as SP made every negation subtract from the stack
            // pointer instead of from zero. The SP forms are the extended
            // variant, which has its own arm.
            Arm64Instruction::Add { rd, rn, rm } => {
                self.load_operand(RAX, rn);
                self.alu_operand(0x03, RAX, rm);
                self.store_register_or_discard(rd, RAX);
            }
            Arm64Instruction::Sub { rd, rn, rm } => {
                self.load_operand(RAX, rn);
                self.alu_operand(0x2b, RAX, rm);
                self.store_register_or_discard(rd, RAX);
            }
            Arm64Instruction::AddShifted {
                rd,
                rn,
                rm,
                shift,
                amount,
            } => {
                self.load_operand(RAX, rn);
                self.load_operand(R11, rm);
                self.shift_immediate(R11, shift, amount);
                self.alu_register(0x03, RAX, R11);
                self.store_register_or_discard(rd, RAX);
            }
            Arm64Instruction::SubShifted {
                rd,
                rn,
                rm,
                shift,
                amount,
            } => {
                self.load_operand(RAX, rn);
                self.load_operand(R11, rm);
                self.shift_immediate(R11, shift, amount);
                self.alu_register(0x2b, RAX, R11);
                self.store_register_or_discard(rd, RAX);
            }
            Arm64Instruction::ExtendedArithmetic {
                rd,
                rn,
                rm,
                option,
                amount,
                subtract,
                set_flags,
                wide,
            } => self
                .lower_extended_arithmetic(rd, rn, rm, option, amount, subtract, set_flags, wide),
            // `add`/`sub` leave host SF, ZF, CF and OF in exactly the guest
            // N, C, Z and V positions, so the result doubles as the flag
            // source: store the result, then pack the flags from it.
            Arm64Instruction::Adds {
                rd,
                rn,
                rm,
                shift,
                amount,
            } => {
                self.load_operand(RAX, rn);
                self.load_operand(R11, rm);
                self.shift_immediate(R11, shift, amount);
                self.alu_register(0x03, RAX, R11);
                // The result is stored before the flags are packed: packing
                // writes AL, CL and DL, which would otherwise destroy RAX.
                self.store_register_or_discard(rd, RAX);
                self.materialize_nzcv_add();
            }
            Arm64Instruction::Subs {
                rd,
                rn,
                rm,
                shift,
                amount,
            } => {
                self.load_operand(RAX, rn);
                self.load_operand(R11, rm);
                self.shift_immediate(R11, shift, amount);
                self.alu_register(0x2b, RAX, R11);
                self.store_register_or_discard(rd, RAX);
                self.materialize_nzcv();
            }
            Arm64Instruction::Adds32 {
                rd,
                rn,
                rm,
                shift,
                amount,
            } => {
                // Every operand and the sum itself are 32-bit, so the host's
                // carry out of bit 31 is the guest's carry and the 32-bit write
                // clears the destination's upper half.
                self.load_operand32(RAX, rn);
                self.load_operand32(R11, rm);
                self.shift_immediate32(R11, shift, amount);
                self.alu_register32(0x03, RAX, R11);
                self.store_register_or_discard(rd, RAX);
                self.materialize_nzcv_add();
            }
            Arm64Instruction::Subs32 {
                rd,
                rn,
                rm,
                shift,
                amount,
            } => {
                self.load_operand32(RAX, rn);
                self.load_operand32(R11, rm);
                self.shift_immediate32(R11, shift, amount);
                self.alu_register32(0x2b, RAX, R11);
                self.store_register_or_discard(rd, RAX);
                self.materialize_nzcv();
            }
            Arm64Instruction::AddsImmediate { rd, rn, immediate } => {
                self.load_operand(RAX, rn);
                // The operation runs even for a zero immediate: the flags
                // are the point of this form, and skipping it would leave
                // the previous instruction's flags in place.
                self.alu_immediate(0, RAX, immediate as i32);
                self.store_register_or_discard(rd, RAX);
                self.materialize_nzcv_add();
            }
            Arm64Instruction::SubsImmediate { rd, rn, immediate } => {
                self.load_operand(RAX, rn);
                self.alu_immediate(5, RAX, immediate as i32);
                self.store_register_or_discard(rd, RAX);
                self.materialize_nzcv();
            }
            Arm64Instruction::MovZero { rd } => {
                self.mov_imm64(RAX, 0);
                self.store_register_or_discard(rd, RAX);
            }
            Arm64Instruction::MultiplyAdd { rd, rn, rm, ra } => {
                self.lower_multiply_add(rd, rn, rm, ra, true, false);
            }
            Arm64Instruction::MultiplyAdd32 { rd, rn, rm, ra } => {
                self.lower_multiply_add(rd, rn, rm, ra, false, false);
            }
            Arm64Instruction::MultiplySub { rd, rn, rm, ra } => {
                self.lower_multiply_add(rd, rn, rm, ra, true, true);
            }
            Arm64Instruction::MultiplySub32 { rd, rn, rm, ra } => {
                self.lower_multiply_add(rd, rn, rm, ra, false, true);
            }
            Arm64Instruction::MultiplyHighUnsigned { rd, rn, rm } => {
                // `mul` reads RAX and leaves the high half in RDX. Both
                // are scratch between guest instructions, so the guest
                // register file in the frame is untouched.
                self.load_operand(RAX, rn);
                self.load_operand(R11, rm);
                self.mul_register(R11);
                self.store_register_or_discard(rd, RDX);
            }
            Arm64Instruction::MultiplyHighSigned { rd, rn, rm } => {
                // The signed `imul r/m64` is the one-operand form with the same
                // ModRM shape as `mul` and a reg field of 5 instead of 4: it
                // leaves the high half of the signed product in RDX, which is
                // what SMULH wants.
                self.load_operand(RAX, rn);
                self.load_operand(R11, rm);
                self.imul_one_operand(R11);
                self.store_register_or_discard(rd, RDX);
            }
            Arm64Instruction::Extract { rd, rn, rm, lsb } => {
                // "Extract" concatenates Xn:Xm with Xn the HIGH half and Xm the
                // LOW half, so the result is (Xm >> lsb) | (Xn << (64 - lsb)).
                // `shrd` takes its destination as the low half, which is why
                // the first source register is loaded second here. The two were
                // the other way round, and `ror` - the same register in both
                // slots - is why no rotate-shaped fixture could see it.
                self.load_operand(RAX, rm);
                self.load_operand(R11, rn);
                self.shrd_immediate(true, RAX, R11, lsb);
                self.store_register_or_discard(rd, RAX);
            }
            Arm64Instruction::Extract32 { rd, rn, rm, lsb } => {
                // The same funnel over 32-bit halves: (Wm >> lsb) | (Wn << (32 -
                // lsb)).
                self.load_operand32(RAX, rm);
                self.load_operand32(R11, rn);
                self.shrd_immediate(false, RAX, R11, lsb);
                self.store_register_or_discard(rd, RAX);
            }
            Arm64Instruction::AddImmediate { rd, rn, immediate } => {
                // The 64-bit add/sub immediate forms are where the guest moves
                // its stack pointer: `add sp, sp, #16` and `mov x2, sp` are
                // both this instruction with a field of 31, and 31 there means
                // SP rather than a register slot.
                self.load_frame(RAX, sp_or_register_offset(rn as usize));
                if immediate != 0 {
                    self.add_immediate(RAX, immediate as i32);
                }
                self.store_frame(sp_or_register_offset(rd as usize), RAX);
                if rd == 31 {
                    self.record_stack_pointer();
                }
            }
            Arm64Instruction::AddsImmediate32 { rd, rn, immediate } => {
                // Rn of this form is WSP when it reads 31, not the zero
                // register: `adds w0, wsp, #1` is a real encoding.
                self.load_frame32(RAX, sp_or_register_offset(rn as usize));
                // The operation runs even for a zero immediate: the flags are
                // the point of this form, and skipping it would leave the
                // previous instruction's flags in place.
                self.alu_immediate32(0, RAX, immediate as i32);
                self.store_register_or_discard(rd, RAX);
                self.materialize_nzcv_add();
            }
            Arm64Instruction::SubsImmediate32 { rd, rn, immediate } => {
                // Same form, same rule: Rn reads WSP when it is 31.
                self.load_frame32(RAX, sp_or_register_offset(rn as usize));
                self.alu_immediate32(5, RAX, immediate as i32);
                self.store_register_or_discard(rd, RAX);
                self.materialize_nzcv();
            }

            Arm64Instruction::AddImmediate32 { rd, rn, immediate } => {
                if rn == 31 {
                    self.mov_imm32(RAX, 0);
                } else {
                    self.load_operand32(RAX, rn);
                }
                if immediate != 0 {
                    self.alu_immediate32(0, RAX, immediate as i32);
                }
                if rd != 31 {
                    self.store_register_or_discard(rd, RAX);
                }
            }
            Arm64Instruction::SubImmediate32 { rd, rn, immediate } => {
                if rn == 31 {
                    self.mov_imm32(RAX, 0);
                } else {
                    self.load_operand32(RAX, rn);
                }
                if immediate != 0 {
                    self.alu_immediate32(5, RAX, immediate as i32);
                }
                if rd != 31 {
                    self.store_register_or_discard(rd, RAX);
                }
            }
            Arm64Instruction::SubImmediate { rd, rn, immediate } => {
                self.load_frame(RAX, sp_or_register_offset(rn as usize));
                if immediate != 0 {
                    self.alu_immediate(5, RAX, immediate as i32);
                }
                self.store_frame(sp_or_register_offset(rd as usize), RAX);
                if rd == 31 {
                    self.record_stack_pointer();
                }
            }
            Arm64Instruction::And {
                rd,
                rn,
                rm,
                shift,
                amount,
                invert,
            } => self.lower_logical(
                0x23,
                rd,
                rn,
                rm,
                SecondSource {
                    shift,
                    amount,
                    invert,
                },
            ),
            Arm64Instruction::Orr {
                rd,
                rn,
                rm,
                shift,
                amount,
                invert,
            } => self.lower_logical(
                0x0b,
                rd,
                rn,
                rm,
                SecondSource {
                    shift,
                    amount,
                    invert,
                },
            ),
            Arm64Instruction::Eor {
                rd,
                rn,
                rm,
                shift,
                amount,
                invert,
            } => self.lower_logical(
                0x33,
                rd,
                rn,
                rm,
                SecondSource {
                    shift,
                    amount,
                    invert,
                },
            ),
            Arm64Instruction::And32 {
                rd,
                rn,
                rm,
                shift,
                amount,
                invert,
            } => self.lower_register32(
                0x23,
                rd,
                rn,
                rm,
                SecondSource {
                    shift,
                    amount,
                    invert,
                },
            ),
            Arm64Instruction::Orr32 {
                rd,
                rn,
                rm,
                shift,
                amount,
                invert,
            } => self.lower_register32(
                0x0b,
                rd,
                rn,
                rm,
                SecondSource {
                    shift,
                    amount,
                    invert,
                },
            ),
            Arm64Instruction::Eor32 {
                rd,
                rn,
                rm,
                shift,
                amount,
                invert,
            } => self.lower_register32(
                0x33,
                rd,
                rn,
                rm,
                SecondSource {
                    shift,
                    amount,
                    invert,
                },
            ),
            Arm64Instruction::AddShifted32 {
                rd,
                rn,
                rm,
                shift,
                amount,
            } => self.lower_register32(
                0x03,
                rd,
                rn,
                rm,
                SecondSource {
                    shift,
                    amount,
                    invert: false,
                },
            ),
            Arm64Instruction::SubShifted32 {
                rd,
                rn,
                rm,
                shift,
                amount,
            } => self.lower_register32(
                0x2b,
                rd,
                rn,
                rm,
                SecondSource {
                    shift,
                    amount,
                    invert: false,
                },
            ),
            Arm64Instruction::MovRegister32 { rd, rm } => {
                if rm == 31 {
                    self.mov_imm32(RAX, 0);
                } else {
                    self.load_operand32(RAX, rm);
                }
                if rd != 31 {
                    self.store_register_or_discard(rd, RAX);
                }
            }
            Arm64Instruction::CompareRegister32 {
                rn,
                rm,
                shift,
                amount,
            } => {
                if rn == 31 {
                    self.mov_imm32(RAX, 0);
                } else {
                    self.load_operand32(RAX, rn);
                }
                if rm == 31 {
                    self.mov_imm32(R11, 0);
                } else {
                    self.load_operand32(R11, rm);
                }
                self.shift_immediate32(R11, shift, amount);
                self.alu_register32(0x3b, RAX, R11); // cmp eax, r11d
                self.materialize_nzcv();
            }
            Arm64Instruction::Lsl { rd, rn, amount } => {
                self.load_operand(RAX, rn);
                self.shift_immediate(RAX, arm64::Shift::Lsl, amount);
                self.store_register_or_discard(rd, RAX);
            }
            Arm64Instruction::Lsr { rd, rn, amount } => {
                self.load_operand(RAX, rn);
                self.shift_immediate(RAX, arm64::Shift::Lsr, amount);
                self.store_register_or_discard(rd, RAX);
            }
            Arm64Instruction::VariableShift {
                rd,
                rn,
                rm,
                op,
                wide,
            } => self.lower_variable_shift(rd, rn, rm, op, wide),
            Arm64Instruction::Divide {
                rd,
                rn,
                rm,
                signed,
                wide,
            } => self.lower_divide(rd, rn, rm, signed, wide),
            Arm64Instruction::Asr { rd, rn, amount } => {
                self.load_operand(RAX, rn);
                self.shift_immediate(RAX, arm64::Shift::Asr, amount);
                self.store_register_or_discard(rd, RAX);
            }
            Arm64Instruction::MovRegister { rd, rm } => {
                self.load_operand(RAX, rm);
                self.store_register_or_discard(rd, RAX);
            }
            // Which of the two 31s is the stack pointer differs by family, and
            // the manual is explicit: `AND (immediate)` takes SP in both the
            // source and the destination, `ORR`/`EOR (immediate)` take SP only as
            // the destination, and `ANDS (immediate)` takes neither.
            Arm64Instruction::AndImmediate { rd, rn, immediate } => {
                self.lower_logical_immediate(0x23, rd, rn, immediate, true, (true, true));
            }
            Arm64Instruction::OrrImmediate { rd, rn, immediate } => {
                self.lower_logical_immediate(0x0b, rd, rn, immediate, true, (false, true));
            }
            Arm64Instruction::EorImmediate { rd, rn, immediate } => {
                self.lower_logical_immediate(0x33, rd, rn, immediate, true, (false, true));
            }
            Arm64Instruction::AndImmediate32 { rd, rn, immediate } => {
                self.lower_logical_immediate(
                    0x23,
                    rd,
                    rn,
                    u64::from(immediate),
                    false,
                    (true, true),
                );
            }
            Arm64Instruction::AndsImmediate {
                rd,
                rn,
                immediate,
                wide,
            } => self.lower_ands_immediate(rd, rn, immediate, wide),
            Arm64Instruction::AndsShifted {
                rd,
                rn,
                rm,
                shift,
                amount,
                invert,
                wide,
            } => self.lower_ands_shifted(
                rd,
                rn,
                rm,
                SecondSource {
                    shift,
                    amount,
                    invert,
                },
                wide,
            ),
            Arm64Instruction::OrrImmediate32 { rd, rn, immediate } => {
                self.lower_logical_immediate(
                    0x0b,
                    rd,
                    rn,
                    u64::from(immediate),
                    false,
                    (false, true),
                );
            }
            Arm64Instruction::EorImmediate32 { rd, rn, immediate } => {
                self.lower_logical_immediate(
                    0x33,
                    rd,
                    rn,
                    u64::from(immediate),
                    false,
                    (false, true),
                );
            }

            Arm64Instruction::Exception { kind, immediate } => {
                // The engine surfaces the request rather than answering it: the
                // code says which exception ended the block, the immediate
                // travels beside it, and the epilogue still writes the register
                // file back, so the caller sees the guest as it stood.
                let code = match kind {
                    arm64::ExceptionKind::SupervisorCall => EXCEPTION_FAULT,
                    arm64::ExceptionKind::Breakpoint => BREAKPOINT_FAULT,
                    arm64::ExceptionKind::Halt => HALT_FAULT,
                    arm64::ExceptionKind::Undefined => UNDEFINED_FAULT,
                };
                self.load_frame(R11, CONTEXT_SLOT);
                self.mov_imm64(RAX, code);
                self.store_base(R11, std::mem::offset_of!(GuestContext, fault) as i32, RAX);
                self.mov_imm64(RAX, u64::from(immediate));
                self.store_base(
                    R11,
                    std::mem::offset_of!(GuestContext, exception) as i32,
                    RAX,
                );
                // The immediate does not say which `svc` trapped: the image has
                // many of them with the same one. The instruction's own address
                // does, and the translator knows it here.
                self.guest_address(RAX, self.current_pc);
                self.store_base(
                    R11,
                    std::mem::offset_of!(GuestContext, exception_pc) as i32,
                    RAX,
                );
                self.leave();
            }
            Arm64Instruction::ReadSystemRegister { rd, register } => {
                match register {
                    // The thread pointer is guest state, not a constant: it is
                    // read from the context so that two threads differ and a
                    // call boundary cannot change it.
                    arm64::SystemRegister::ThreadPointerEl0 => {
                        self.load_frame(R11, CONTEXT_SLOT);
                        self.mem_op(
                            0x8b,
                            RAX,
                            R11,
                            std::mem::offset_of!(GuestContext, thread_pointer) as i32,
                        );
                    }
                    _ => self.mov_imm64(RAX, register.value()),
                }
                if rd != 31 {
                    self.store_register_or_discard(rd, RAX);
                }
            }
            Arm64Instruction::MovImmediate { rd, immediate } => {
                self.mov_imm64(RAX, immediate);
                self.store_register_or_discard(rd, RAX);
            }
            Arm64Instruction::MovImmediate32 { rd, immediate } => {
                self.mov_imm64(RAX, immediate);
                self.store_register_or_discard(rd, RAX);
            }
            Arm64Instruction::MovKeep32 {
                rd,
                immediate,
                shift,
            } => {
                // MOVK reads the destination, and a destination of 31 is the
                // zero register: the kept halves are zero, not the stack
                // pointer's slot.
                self.load_operand32(RAX, rd);
                self.mov_imm64(R11, !(0xffffu64 << shift) & 0xffff_ffff);
                self.alu_register(0x23, RAX, R11);
                self.mov_imm64(R11, immediate << shift);
                self.alu_register(0x0b, RAX, R11);
                self.store_register_or_discard(rd, RAX);
            }
            Arm64Instruction::MovKeep {
                rd,
                immediate,
                shift,
            } => {
                // The 64-bit MOVK reads the destination the same way.
                self.load_operand(RAX, rd);
                self.mov_imm64(R11, !(0xffffu64 << shift));
                self.alu_register(0x23, RAX, R11);
                self.mov_imm64(R11, immediate << shift);
                self.alu_register(0x0b, RAX, R11);
                self.store_register_or_discard(rd, RAX);
            }
            Arm64Instruction::Load { rt, rn, offset } => {
                self.lower_memory(true, rt, rn, offset, 8);
            }
            Arm64Instruction::Store { rt, rn, offset } => {
                self.lower_memory(false, rt, rn, offset, 8);
            }
            Arm64Instruction::LoadStoreIndexed {
                rt,
                rn,
                offset,
                load,
                mode,
                width,
                signed,
            } => self.lower_indexed_memory(
                rt,
                rn,
                offset,
                load,
                mode,
                MemoryAccess { width, signed },
            ),
            Arm64Instruction::CompareRegister { rn, rm } => {
                self.load_operand(RAX, rn);
                if rm == 31 {
                    self.mov_imm64(R11, 0);
                } else {
                    self.load_operand(R11, rm);
                }
                self.alu_register(0x3b, RAX, R11); // cmp rax, r11
                self.materialize_nzcv();
            }
            Arm64Instruction::CompareImmediate {
                rn,
                immediate,
                operation,
            } => {
                // "Add/subtract (immediate)" reads the stack pointer from a
                // field of 31 in Rn, so `cmp sp, #0` compares against it.
                self.load_frame(RAX, sp_or_register_offset(rn as usize));
                self.mov_imm64(R11, immediate);
                match operation {
                    arm64::CompareOperation::Subtract => {
                        self.alu_register(0x3b, RAX, R11); // cmp rax, r11
                        self.materialize_nzcv();
                    }
                    arm64::CompareOperation::Add => {
                        self.alu_register(0x03, RAX, R11); // add rax, r11
                        self.materialize_nzcv_add();
                    }
                }
            }
            Arm64Instruction::CompareImmediate32 {
                rn,
                immediate,
                operation,
            } => {
                // The 32-bit form reads WSP from a field of 31 in Rn.
                self.load_frame32(RAX, sp_or_register_offset(rn as usize));
                self.mov_imm32(R11, immediate as u32);
                match operation {
                    arm64::CompareOperation::Subtract => {
                        self.alu_register32(0x3b, RAX, R11); // cmp eax, r11d
                        self.materialize_nzcv();
                    }
                    arm64::CompareOperation::Add => {
                        self.alu_register32(0x03, RAX, R11); // add eax, r11d
                        self.materialize_nzcv_add();
                    }
                }
            }
            Arm64Instruction::Branch { displacement } => {
                if let FixupTarget::Guest(target) = self.branch_fixup_target(offset, displacement)
                    && self.leaves_body(target)
                {
                    // A tail call: the callee's result is this body's result, so
                    // dispatch it and leave with whatever came back.
                    self.emit_dispatched_call(target);
                    self.leave();
                    return;
                }
                let rel32 = self.jmp_rel32();
                fixups.push(Fixup {
                    rel32_offset: rel32,
                    target: self.branch_fixup_target(offset, displacement),
                });
            }
            Arm64Instruction::BranchRegister { rn } => {
                // The target was resolved before lowering started, so this is a
                // jump to an address the map vouched for, not a jump to a
                // register. Out of the body it dispatches; inside the unit it is
                // a rel32 to the body that holds the address, exactly as a
                // direct branch to the same place would be.
                if let Some(target) = self.indirect.get(&(offset / 4)).copied() {
                    if self.leaves_body(target) {
                        self.emit_dispatched_call(target);
                        self.leave();
                        return;
                    }
                    let rel32 = self.jmp_rel32();
                    fixups.push(Fixup {
                        rel32_offset: rel32,
                        target: FixupTarget::Guest(target),
                    });
                    return;
                }
                // Nothing resolved this branch: it is a real indirect jump, so
                // the block ends by handing the register's value to the
                // dispatcher, exactly as a computed call target is handed over.
                // The dispatcher enters a body start and faults on anything
                // else, so the entry rule still decides where control may go.
                self.load_operand(RAX, rn);
                self.store_frame(NEXT_SLOT, RAX);
                self.leave();
            }
            Arm64Instruction::BranchLinkRegister { rn } => {
                let return_address = match self.unit_base {
                    Some(base) => base + (offset + 4) as u64,
                    None => (offset + 4) as u64,
                };
                self.guest_address(RAX, return_address);
                self.store_frame(register_offset(30), RAX);
                if let Some(target) = self.indirect.get(&(offset / 4)).copied() {
                    if self.leaves_body(target) {
                        self.emit_dispatched_call(target);
                        return;
                    }
                    let rel32 = self.jmp_rel32();
                    fixups.push(Fixup {
                        rel32_offset: rel32,
                        target: FixupTarget::Guest(target),
                    });
                    return;
                }
                // Nothing resolved this call: it is a real indirect call, so the
                // return address goes into X30 (already stored above) and the
                // register's value is handed to the dispatcher, which validates
                // the target. That is what the architecture does, and it is the
                // same exit a `BR` uses with one extra store.
                self.load_operand(RAX, rn);
                self.store_frame(NEXT_SLOT, RAX);
                self.leave();
            }
            Arm64Instruction::BranchLink { displacement } => {
                // Inside a unit the return address is a guest address, because
                // the caller may live in a different body; a single body keeps
                // the body-relative offset its own dispatch compares against.
                let return_address = match self.unit_base {
                    Some(base) => base + (offset + 4) as u64,
                    None => (offset + 4) as u64,
                };
                self.guest_address(RAX, return_address);
                self.store_frame(register_offset(30), RAX);
                if let FixupTarget::Guest(target) = self.branch_fixup_target(offset, displacement)
                    && self.leaves_body(target)
                {
                    // `reload_frame` inside the dispatched call already brings
                    // the callee's X0 back into the frame.
                    self.emit_dispatched_call(target);
                    return;
                }
                let rel32 = self.jmp_rel32();
                fixups.push(Fixup {
                    rel32_offset: rel32,
                    target: self.branch_fixup_target(offset, displacement),
                });
            }
            Arm64Instruction::BranchCondition {
                condition,
                displacement,
            } => {
                self.emit_condition(condition);
                self.test_register(RAX, RAX);
                if let FixupTarget::Guest(target) = self.branch_fixup_target(offset, displacement)
                    && self.leaves_body(target)
                {
                    self.emit_conditional_dispatch(0x5, target); // jne
                    return;
                }
                let rel32 = self.jcc_rel32(0x5); // jne target
                fixups.push(Fixup {
                    rel32_offset: rel32,
                    target: self.branch_fixup_target(offset, displacement),
                });
            }
            Arm64Instruction::CompareBranch {
                rt,
                nonzero,
                displacement,
            } => {
                self.load_guest_value(rt);
                self.test_register(RAX, RAX);
                let condition = if nonzero { 0x5 } else { 0x4 }; // jne / je
                if let FixupTarget::Guest(target) = self.branch_fixup_target(offset, displacement)
                    && self.leaves_body(target)
                {
                    self.emit_conditional_dispatch(condition, target);
                    return;
                }
                let rel32 = self.jcc_rel32(condition);
                fixups.push(Fixup {
                    rel32_offset: rel32,
                    target: self.branch_fixup_target(offset, displacement),
                });
            }
            Arm64Instruction::CompareBranch32 {
                rt,
                nonzero,
                displacement,
            } => {
                self.load_guest_value(rt);
                // test eax, eax - only the low word decides the branch.
                self.code.extend_from_slice(&[0x85, 0xc0]);
                let condition = if nonzero { 0x05 } else { 0x04 }; // jne / je
                if let FixupTarget::Guest(target) = self.branch_fixup_target(offset, displacement)
                    && self.leaves_body(target)
                {
                    self.emit_conditional_dispatch(condition, target);
                    return;
                }
                let rel32 = self.jcc_rel32(condition);
                fixups.push(Fixup {
                    rel32_offset: rel32,
                    target: self.branch_fixup_target(offset, displacement),
                });
            }
            Arm64Instruction::TestBitBranch {
                rt,
                bit,
                nonzero,
                displacement,
            } => {
                self.load_guest_value(rt);
                self.bit_test(RAX, bit);
                let condition = if nonzero { 0x2 } else { 0x3 }; // jc / jnc
                // A test-bit branch is a conditional branch like any other, and
                // its target leaves the carried bodies as often as not: the
                // image's own `tbz` and `tbnz` named addresses the unit did not
                // carry, and without this the fixup had no label and failed the
                // whole unit. It goes to the dispatcher instead, taken only when
                // the bit says so.
                if let FixupTarget::Guest(target) = self.branch_fixup_target(offset, displacement)
                    && self.leaves_body(target)
                {
                    self.emit_conditional_dispatch(condition, target);
                    return;
                }
                let rel32 = self.jcc_rel32(condition);
                fixups.push(Fixup {
                    rel32_offset: rel32,
                    target: self.branch_fixup_target(offset, displacement),
                });
            }
            Arm64Instruction::LoadStorePair {
                rt,
                rt2,
                rn,
                offset: displacement,
                load,
                mode,
                width,
            } => self.lower_load_store_pair(PairAccess {
                rt,
                rt2,
                rn,
                offset: displacement,
                load,
                mode,
                width,
                signed: false,
            }),
            Arm64Instruction::LoadStorePairSigned {
                rt,
                rt2,
                rn,
                offset: displacement,
                mode,
            } => self.lower_load_store_pair(PairAccess {
                rt,
                rt2,
                rn,
                offset: displacement,
                load: true,
                mode,
                width: 4,
                signed: true,
            }),
            Arm64Instruction::LoadSized {
                rt,
                rn,
                offset,
                width,
                signed,
            } => {
                self.lower_memory(true, rt, rn, offset, u64::from(width));
                if signed {
                    // The helper zero-extends into RAX, so the sign is put back
                    // from the loaded value's own top bit at its width.
                    match width {
                        1 => self.code.extend_from_slice(&[0x48, 0x0f, 0xbe, 0xc0]), // movsx rax, al
                        2 => self.code.extend_from_slice(&[0x48, 0x0f, 0xbf, 0xc0]), // movsx rax, ax
                        _ => self.code.extend_from_slice(&[0x48, 0x63, 0xc0]), // movsxd rax, eax
                    }
                    self.store_register_or_discard(rt, RAX);
                }
            }
            Arm64Instruction::StoreSized {
                rt,
                rn,
                offset,
                width,
            } => {
                self.lower_memory(false, rt, rn, offset, u64::from(width));
            }
            Arm64Instruction::LoadStoreRegisterOffset {
                rt,
                rn,
                rm,
                width,
                extend,
                scale,
                load,
                signed,
                narrow,
                post_index,
            } => {
                self.lower_register_offset_memory(
                    rt, rn, rm, width, extend, scale, load, signed, narrow, post_index,
                );
            }
            // Refused by `is_supported` until the lowering lands; the arm keeps
            // the match exhaustive.
            Arm64Instruction::DataCacheZero { rt } => self.lower_data_cache_zero(rt),
            Arm64Instruction::CompareAndSwap { rs, rt, rn, wide } => {
                self.lower_compare_and_swap(rs, rt, rn, wide)
            }
            Arm64Instruction::Swap { rs, rt, rn, width } => self.lower_swap(rs, rt, rn, width),
            Arm64Instruction::OneSource {
                rd,
                rn,
                operation,
                wide,
            } => self.lower_one_source(rd, rn, operation, wide),
            Arm64Instruction::MultiplyLong {
                rd,
                rn,
                rm,
                ra,
                subtract,
                signed,
            } => self.lower_multiply_long(rd, rn, rm, ra, subtract, signed),
            Arm64Instruction::LoadExclusive { rt, rn, width } => {
                self.lower_load_exclusive(rt, rn, width)
            }
            Arm64Instruction::StoreExclusive { rs, rt, rn, width } => {
                self.lower_store_exclusive(rs, rt, rn, width)
            }
            Arm64Instruction::Bitfield {
                rd,
                rn,
                immr,
                imms,
                op,
                wide,
            } => self.lower_bitfield(rd, rn, immr, imms, op, wide),
            Arm64Instruction::WriteSystemRegister { rt, register } => {
                self.lower_write_system_register(rt, register)
            }
            Arm64Instruction::ConditionalCompare {
                rn,
                rm,
                cond,
                nzcv,
                subtract,
                immediate,
                wide,
            } => self.lower_conditional_compare(rn, rm, cond, nzcv, immediate, subtract, wide),
            Arm64Instruction::VectorLoadStorePair {
                rt,
                rt2,
                rn,
                offset,
                load,
                width,
                mode,
            } => self.lower_vector_load_store_pair(rt, rt2, rn, offset, load, width, mode),
            Arm64Instruction::VectorModifiedImmediate { rd, q, pattern } => {
                self.lower_vector_modified_immediate(rd, q, pattern);
            }
            Arm64Instruction::VectorDuplicate {
                rd,
                rn,
                q,
                size,
                index,
            } => self.lower_vector_duplicate(rd, rn, q, size, index),
            Arm64Instruction::VectorDuplicateGeneral { rd, rn, q, size } => {
                self.lower_vector_duplicate_general(rd, rn, q, size)
            }
            Arm64Instruction::VectorLoadStore {
                rt,
                rn,
                offset,
                load,
                width,
            } => self.lower_vector_load_store(rt, rn, offset, load, width),
            Arm64Instruction::VectorLoadStoreRegisterOffset {
                rt,
                rn,
                rm,
                width,
                load,
                extend,
                shift,
            } => self.lower_vector_load_store_register_offset(
                rt,
                rn,
                rm,
                width,
                load,
                (extend, shift),
            ),
            Arm64Instruction::VectorLoadStructure {
                rt,
                rn,
                bytes,
                writeback,
                index,
            } => self.lower_vector_load_structure(rt, rn, bytes, writeback, index),
            Arm64Instruction::VectorLoadStructurePair {
                rt,
                rt2,
                rn,
                writeback,
                index,
            } => self.lower_vector_load_structure_pair(rt, rt2, rn, writeback, index),
            Arm64Instruction::NarrowShift { rd, rn, shift } => {
                self.lower_vector_narrow_shift(rd, rn, shift)
            }
            Arm64Instruction::VectorWriteback {
                rt,
                rn,
                offset,
                store,
                post,
            } => self.lower_vector_writeback(rt, rn, offset, store, post),
            Arm64Instruction::NarrowArithmetic {
                rd,
                rn,
                rm,
                q,
                size,
                subtract,
                round,
            } => self.lower_narrow_arithmetic(rd, rn, rm, q, size, subtract, round),
            Arm64Instruction::VectorCompareZero { rd, rn, q } => {
                self.lower_vector_compare_zero(rd, rn, q)
            }
            Arm64Instruction::VectorExtract {
                rd,
                rn,
                rm,
                q,
                imm4,
            } => self.lower_vector_extract(rd, rn, rm, q, imm4),
            Arm64Instruction::AtomicLoadAdd {
                rt, rn, rs, width, ..
            } => self.lower_atomic_load_add(rt, rn, rs, width),
            Arm64Instruction::VectorThreeSame {
                rd,
                rn,
                rm,
                q,
                size,
                op,
            } => self.lower_vector_three_same(rd, rn, rm, q, size, op),
            Arm64Instruction::FpArithmetic {
                rd,
                rn,
                rm,
                op,
                double,
            } => self.lower_fp_arithmetic(rd, rn, rm, op, double),
            Arm64Instruction::FpNegate {
                rd,
                rn,
                absolute,
                double,
            } => self.lower_fp_negate(rd, rn, absolute, double),
            Arm64Instruction::FpConvertFormat { rd, rn, to_double } => {
                self.lower_fp_convert_format(rd, rn, to_double)
            }
            Arm64Instruction::FpConvert { rd, rn, op, wide } => {
                // A helper call rather than emitted code: see
                // `fp_convert_helper` for why every edge of this one is a
                // helper question rather than a lowering question.
                let kind = u32::from(wide) << 2
                    | u32::from(matches!(
                        op,
                        arm64::FpConvertOperation::FloatToIntSigned
                            | arm64::FpConvertOperation::FloatToIntUnsigned
                    )) << 1
                    | u32::from(matches!(
                        op,
                        arm64::FpConvertOperation::IntToFloatSigned
                            | arm64::FpConvertOperation::FloatToIntSigned
                    ));
                // The helper reads the source from the context, so the block's
                // own copy of the registers has to be committed first: the
                // frame is the authority while the block runs, and a read of
                // the context before this point sees the values the block was
                // entered with, not the ones it has since computed.
                self.commit_frame();
                self.load_frame(RDI, CONTEXT_SLOT);
                self.code.extend_from_slice(&[0x4c, 0x8b, 0x9f]);
                self.code.extend_from_slice(
                    &(std::mem::offset_of!(GuestContext, memory) as i32).to_le_bytes(),
                ); // mov r11, [rdi + memory]
                self.code.extend_from_slice(&[0x4d, 0x8b, 0x9b]);
                self.code.extend_from_slice(
                    &(std::mem::offset_of!(GuestMemory, fp_convert_bridge) as i32).to_le_bytes(),
                ); // mov r11, [r11 + convert bridge]
                self.code.extend_from_slice(&[0xbe]);
                self.code.extend_from_slice(&u32::from(rd).to_le_bytes()); // mov esi, rd
                self.code.extend_from_slice(&[0xba]);
                self.code.extend_from_slice(&u32::from(rn).to_le_bytes()); // mov edx, rn
                self.code.extend_from_slice(&[0xb9]);
                self.code.extend_from_slice(&kind.to_le_bytes()); // mov ecx, kind
                self.code.extend_from_slice(&[0x41, 0xff, 0xd3]); // call r11
                // A conversion to an integer returns the value in RAX and the
                // block stores it; one to a double has already written the
                // vector register, which lives in memory and not in the frame.
                if matches!(
                    op,
                    arm64::FpConvertOperation::FloatToIntSigned
                        | arm64::FpConvertOperation::FloatToIntUnsigned
                ) {
                    self.store_register_or_discard(rd, RAX);
                }
            }
            Arm64Instruction::FpMoveImmediate { rd, value, double } => {
                // The immediate is a constant: materialise it and store it, with
                // the bytes above the value's width zeroed as any scalar write
                // does.
                self.mov_imm64(RAX, value);
                self.vector_address_into(R10, rd);
                self.zero_vector();
                self.store_vector_low(if double { 8 } else { 4 });
            }
            Arm64Instruction::FpConditionalSelect {
                rd,
                rn,
                rm,
                condition,
                double,
            } => self.lower_fp_conditional_select(rd, rn, rm, condition, double),
            Arm64Instruction::FpCompare {
                rn,
                rm,
                with_zero,
                signaling: _,
            } => self.lower_fp_compare(rn, rm, with_zero),
            Arm64Instruction::FpMove {
                rd,
                rn,
                form,
                width,
            } => self.lower_fp_move(rd, rn, form, width),
            Arm64Instruction::Return => {
                let rel32 = self.jmp_rel32();
                fixups.push(Fixup {
                    rel32_offset: rel32,
                    target: FixupTarget::RetDispatch,
                });
            }
        }
    }

    /// Record the guest address of the instruction that is about to touch
    /// memory, so a fault can name the instruction and not only the address.
    ///
    /// The context's `pc` is the one field a helper can read without another
    /// argument crossing the bridge: the block already holds the context
    /// pointer in its frame, so this is one immediate, one load and one store
    /// per memory access. Nothing else reads `pc` during a run - the dispatcher
    /// writes it when it enters a block - so the last writer before a fault is
    /// the instruction that faulted.
    ///
    /// The address is the block's entry, which the dispatcher left in the
    /// context, plus this instruction's offset inside the block. The offset is
    /// the only constant, so the emitted bytes stay position independent: the
    /// same body translated at two addresses is still the same bytes, which a
    /// test pins. An absolute address baked into the block would have been
    /// simpler and would have broken that.
    ///
    /// Uses `R8` and `R9`, which no lowering uses and which the entry spill
    /// leaves free: `RAX` and `R11` are both live at some of the call sites -
    /// the post-index pair store keeps its index in `RAX` across the address
    /// store - and a version that clobbered them turned every stack write in a
    /// callee into a host address.
    fn record_access_pc(&mut self) {
        // A body can be translated at an address below the entry it was
        // reached from, so the delta is signed and wraps rather than
        // panicking; the low 32 bits are the addend either way.
        let offset = self.current_pc.wrapping_sub(self.block_entry) as i32;
        self.load_frame(R8, CONTEXT_SLOT);
        self.mem_op(0x8b, R9, R8, crate::GuestContext::PC_OFFSET as i32);
        self.add_immediate(R9, offset);
        self.mem_op(
            0x89,
            R9,
            R8,
            std::mem::offset_of!(crate::GuestContext, fault_pc) as i32,
        );
    }

    fn lower_memory(&mut self, load: bool, rt: u8, rn: u8, offset: i64, width: u64) {
        let base_offset = if rn == 31 {
            SP_OFFSET
        } else {
            register_offset(rn as usize)
        };
        self.load_frame(R11, base_offset);
        if offset != 0 {
            self.add_immediate(R11, offset as i32);
        }
        self.store_frame(HELPER_ADDRESS_SLOT, R11);
        self.record_access_pc();

        if !load {
            if rt == 31 {
                self.code.extend_from_slice(&[0x31, 0xc0]); // xor eax, eax
            } else {
                self.load_frame(RAX, register_offset(rt as usize));
            }
            self.store_frame(HELPER_VALUE_SLOT, RAX);
        }

        self.call_memory_helper(load, width);

        if load && rt != 31 {
            self.store_register_or_discard(rt, RAX);
        }
    }

    /// Lower a register-offset load or store: the address is the base plus
    /// the index register, extended and optionally scaled by the access size.
    #[allow(clippy::too_many_arguments)] // one parameter per decoded field
    fn lower_register_offset_memory(
        &mut self,
        rt: u8,
        rn: u8,
        rm: u8,
        width: u8,
        extend: arm64::IndexExtend,
        scale: bool,
        load: bool,
        signed: bool,
        narrow: bool,
        post_index: bool,
    ) {
        let base_offset = if rn == 31 {
            SP_OFFSET
        } else {
            register_offset(rn as usize)
        };
        self.load_frame(R11, base_offset);
        if rm == 31 {
            self.code.extend_from_slice(&[0x31, 0xc0]); // xor eax, eax
        } else {
            self.load_operand(RAX, rm);
        }
        match extend {
            arm64::IndexExtend::Uxtw => self.code.extend_from_slice(&[0x89, 0xc0]), // mov eax, eax
            arm64::IndexExtend::Sxtw => self.code.extend_from_slice(&[0x48, 0x63, 0xc0]), // movsxd rax, eax
            arm64::IndexExtend::Lsl | arm64::IndexExtend::Sxtx => {}
        }
        if scale {
            self.shift_immediate(RAX, arm64::Shift::Lsl, width.trailing_zeros() as u8);
        }
        if post_index {
            // The access happens at the base; the base then moves to the
            // indexed address, which is kept for the write-back below.
            self.store_frame(HELPER_ADDRESS_SLOT, R11);
            self.record_access_pc();
            self.alu_register(0x03, R11, RAX); // add r11, rax
            self.store_frame(TEMP_SLOT, R11);
        } else {
            self.alu_register(0x03, R11, RAX); // add r11, rax
            self.store_frame(HELPER_ADDRESS_SLOT, R11);
            self.record_access_pc();
        }
        if !load {
            if rt == 31 {
                self.code.extend_from_slice(&[0x31, 0xc0]);
            } else {
                self.load_frame(RAX, register_offset(rt as usize));
            }
            self.store_frame(HELPER_VALUE_SLOT, RAX);
        }
        self.call_memory_helper(load, u64::from(width));
        if load && rt != 31 {
            if signed {
                let bits = width * 8;
                if narrow {
                    // `ldrsh w0`: the sign is extended within 32 bits and the
                    // upper half of the register is zero, which is what a write
                    // to a W register does. Extending to 64 here would leave
                    // 0xffff_ffff_ffff_fffe where the guest asked for
                    // 0x0000_0000_ffff_fffe.
                    self.shift_immediate32(RAX, arm64::Shift::Lsl, 32 - bits);
                    self.shift_immediate32(RAX, arm64::Shift::Asr, 32 - bits);
                    self.code.extend_from_slice(&[0x89, 0xc0]); // mov eax, eax
                } else {
                    self.shift_immediate(RAX, arm64::Shift::Lsl, 64 - bits);
                    self.shift_immediate(RAX, arm64::Shift::Asr, 64 - bits);
                }
            }
            self.store_register_or_discard(rt, RAX);
        }
        if post_index {
            self.load_frame(R11, TEMP_SLOT);
            self.store_stack_or_register(rn, R11);
        }
    }

    /// Put the address of vector register `index` in `RAX`.
    fn vector_address(&mut self, index: u8) {
        self.load_frame(R11, CONTEXT_SLOT);
        self.mem_op(
            0x8b,
            RAX,
            R11,
            std::mem::offset_of!(GuestContext, memory) as i32,
        );
        let offset = std::mem::offset_of!(crate::memory::GuestMemory, vector_registers) as i32
            + i32::from(index) * 16;
        self.add_immediate(RAX, offset);
    }

    /// Put the address of vector register `index` in `dest`, which must not be
    /// `R11`.
    fn vector_address_into(&mut self, dest: u8, index: u8) {
        self.load_frame(R11, CONTEXT_SLOT);
        self.mem_op(
            0x8b,
            dest,
            R11,
            std::mem::offset_of!(GuestContext, memory) as i32,
        );
        let offset = std::mem::offset_of!(crate::memory::GuestMemory, vector_registers) as i32
            + i32::from(index) * 16;
        self.add_immediate(dest, offset);
    }

    /// Move one byte between a vector register and guest memory.
    ///
    /// Only the byte form is lowered: it is the one the image refuses. The wider
    /// forms stay refused by `is_supported` until each has its own test, because
    /// a width mistake here moves the wrong number of bytes with no fault.
    fn lower_vector_load_store(&mut self, rt: u8, rn: u8, offset: i64, load: bool, width: u8) {
        let base_disp = if rn == 31 {
            SP_OFFSET
        } else {
            register_offset(rn as usize)
        };
        self.load_frame(R11, base_disp);
        if offset != 0 {
            self.add_immediate(R11, offset as i32);
        }
        self.vector_load_store_at_r11(rt, load, width);
    }

    /// `LDR`/`STR` (SIMD&FP) with a register offset: the address is
    /// `base + (index << shift)`, with the index extended as the encoding says.
    ///
    /// The shift applies to the **index**, not to the base: `str s0, [x0, x3,
    /// lsl #2]` is `x0 + (x3 << 2)`, and shifting the base instead would be
    /// right only when the index is zero. `Rm` 31 is `xzr`, which is an offset
    /// of zero, so the whole index term is skipped rather than read.
    fn lower_vector_load_store_register_offset(
        &mut self,
        rt: u8,
        rn: u8,
        rm: u8,
        width: u8,
        load: bool,
        (extend, shift): (crate::arm64::IndexExtend, u8),
    ) {
        let base_disp = if rn == 31 {
            SP_OFFSET
        } else {
            register_offset(rn as usize)
        };
        self.load_frame(R11, base_disp);
        if rm != 31 {
            self.load_frame(RAX, register_offset(rm as usize));
            match extend {
                crate::arm64::IndexExtend::Uxtw => {
                    self.code.extend_from_slice(&[0x89, 0xc0]); // mov eax, eax
                }
                crate::arm64::IndexExtend::Sxtw => {
                    self.code.extend_from_slice(&[0x48, 0x63, 0xc0]); // movsxd rax, eax
                }
                crate::arm64::IndexExtend::Lsl | crate::arm64::IndexExtend::Sxtx => {}
            }
            if shift != 0 {
                self.code.extend_from_slice(&[0x48, 0xc1, 0xe0, shift]); // shl rax, shift
            }
            self.code.extend_from_slice(&[0x4c, 0x03, 0xd8]); // add r11, rax
        }
        self.vector_load_store_at_r11(rt, load, width);
    }

    /// Hand the address in `R11` to the bridge and do the move. The two
    /// encodings that reach here differ only in how `R11` was computed.
    fn vector_load_store_at_r11(&mut self, rt: u8, load: bool, width: u8) {
        debug_assert!(
            matches!(width, 1 | 2 | 4 | 8 | 16),
            "the widths the bridge carries"
        );
        self.store_frame(HELPER_ADDRESS_SLOT, R11);
        self.record_access_pc();
        if width == 16 {
            // One element, one call, through the bridge that takes the scratch's
            // address: a fault leaves the register untouched rather than half
            // written.
            if !load {
                self.vector_address_into(R10, rt);
                for half in 0..2usize {
                    self.code
                        .extend_from_slice(&[0x49, 0x8b, 0x42, (half * 8) as u8]); // mov rax, [r10+half*8]
                    self.store_frame(SCRATCH_SLOT + half * 8, RAX);
                }
            }
            self.call_memory_helper16b(load);
            if load {
                self.vector_address_into(R10, rt);
                for half in 0..2usize {
                    self.load_frame(RAX, SCRATCH_SLOT + half * 8);
                    self.code
                        .extend_from_slice(&[0x49, 0x89, 0x42, (half * 8) as u8]); // mov [r10+half*8], rax
                }
            }
            return;
        }
        if !load {
            self.vector_address_into(R10, rt);
            match width {
                1 => self.code.extend_from_slice(&[0x41, 0x0f, 0xb6, 0x02]), // movzx eax, byte [r10]
                2 => self.code.extend_from_slice(&[0x41, 0x0f, 0xb7, 0x02]), // movzx eax, word [r10]
                4 => self.code.extend_from_slice(&[0x41, 0x8b, 0x02]),       // mov eax, [r10]
                _ => self.code.extend_from_slice(&[0x49, 0x8b, 0x02]),       // mov rax, [r10]
            }
            self.store_frame(HELPER_VALUE_SLOT, RAX);
        }
        self.call_memory_helper(load, u64::from(width));
        if load {
            self.store_frame(TEMP_SLOT, RAX);
            self.vector_address_into(R10, rt);
            self.code.extend_from_slice(&[0x49, 0xc7, 0x02, 0, 0, 0, 0]); // mov qword [r10], 0
            self.code
                .extend_from_slice(&[0x49, 0xc7, 0x42, 0x08, 0, 0, 0, 0]); // mov qword [r10+8], 0
            self.load_frame(RAX, TEMP_SLOT);
            match width {
                1 => self.code.extend_from_slice(&[0x41, 0x88, 0x02]), // mov [r10], al
                2 => self.code.extend_from_slice(&[0x66, 0x41, 0x89, 0x02]), // mov [r10], ax
                4 => self.code.extend_from_slice(&[0x41, 0x89, 0x02]), // mov [r10], eax
                _ => self.code.extend_from_slice(&[0x49, 0x89, 0x02]), // mov [r10], rax
            }
        }
    }

    /// `LD1 {Vt.16B}, [Xn], #16`: sixteen bytes into a vector register, then the
    /// base advances.
    ///
    /// The load goes through the sixteen-byte bridge, which reads byte by byte
    /// and reports the first that faulted, so a fault leaves the register
    /// untouched rather than half written. The writeback happens only after the
    /// load succeeded: an access that faulted must not have moved the guest's
    /// pointer, because a fault ends the run rather than retrying it.
    fn lower_vector_load_structure(
        &mut self,
        rt: u8,
        rn: u8,
        bytes: u8,
        writeback: bool,
        index: Option<u8>,
    ) {
        let base_disp = if rn == 31 {
            SP_OFFSET
        } else {
            register_offset(rn as usize)
        };
        self.load_frame(R11, base_disp);
        self.store_frame(HELPER_ADDRESS_SLOT, R11);
        self.record_access_pc();
        self.call_memory_helper16b(true);
        self.vector_address_into(R10, rt);
        for half in 0..2usize {
            self.load_frame(RAX, SCRATCH_SLOT + half * 8);
            self.code
                .extend_from_slice(&[0x49, 0x89, 0x42, (half * 8) as u8]); // mov [r10+half*8], rax
        }
        if writeback {
            self.load_frame(R11, base_disp);
            match index {
                // The register form advances by the register's value, which the
                // load frame holds in its own slot.
                Some(rm) => {
                    self.load_frame(RAX, register_offset(rm as usize));
                    self.alu_register(0x03, R11, RAX); // add r11, rax
                }
                None => self.add_immediate(R11, i32::from(bytes)),
            }
            self.store_stack_or_register(rn, R11);
        }
    }

    /// `LD1 {Vt.16B, Vt2.16B}, [Xn]`: two sixteen-byte structures.
    ///
    /// Both halves are read into the frame before either vector register is
    /// written, so a fault on the second half leaves the first register as it was
    /// and leaves the base unwritten - the order a naive implementation gets
    /// wrong, because the natural way to write this is to load and store one half
    /// and then the other.
    fn lower_vector_load_structure_pair(
        &mut self,
        rt: u8,
        rt2: u8,
        rn: u8,
        writeback: bool,
        index: Option<u8>,
    ) {
        let base_disp = if rn == 31 {
            SP_OFFSET
        } else {
            register_offset(rn as usize)
        };
        self.load_frame(R11, base_disp);
        self.store_frame(HELPER_ADDRESS_SLOT, R11);
        self.record_access_pc();
        self.call_memory_helper16b(true);
        for half in 0..2usize {
            self.load_frame(RAX, SCRATCH_SLOT + half * 8);
            self.store_frame(TEMP_SLOT + half * 8, RAX);
        }
        self.load_frame(R11, base_disp);
        self.add_immediate(R11, 16);
        self.store_frame(HELPER_ADDRESS_SLOT, R11);
        self.record_access_pc();
        self.call_memory_helper16b(true);
        self.vector_address_into(R10, rt2);
        for half in 0..2usize {
            self.load_frame(RAX, SCRATCH_SLOT + half * 8);
            self.code
                .extend_from_slice(&[0x49, 0x89, 0x42, (half * 8) as u8]); // mov [r10+half*8], rax
        }
        self.vector_address_into(R10, rt);
        for half in 0..2usize {
            self.load_frame(RAX, TEMP_SLOT + half * 8);
            self.code
                .extend_from_slice(&[0x49, 0x89, 0x42, (half * 8) as u8]);
        }
        if writeback {
            self.load_frame(R11, base_disp);
            match index {
                Some(rm) => {
                    self.load_frame(RAX, register_offset(rm as usize));
                    self.alu_register(0x03, R11, RAX); // add r11, rax
                }
                None => self.add_immediate(R11, 32),
            }
            self.store_stack_or_register(rn, R11);
        }
    }

    /// `SHRN Vd.8B, Vn.8H, #shift`: eight 16-bit lanes shifted right and
    /// truncated to eight bytes, with the destination's upper half cleared.
    ///
    /// Lane by lane over the two vector registers, because that is the lowering
    /// this milestone chose and it can be checked against the manual's loop:
    /// `result[e] = RShr(src[e], shift)` truncated to a byte. No host vector
    /// instruction is involved, so a wrong lane is a wrong byte rather than a
    /// wrong result the host happened to arrange differently.
    fn lower_vector_narrow_shift(&mut self, rd: u8, rn: u8, shift: u8) {
        debug_assert!((1..=8).contains(&shift), "the shift the decoder accepts");
        self.vector_address_into(R10, rn);
        self.vector_address_into(R9, rd);
        for lane in 0..8u8 {
            // movzx eax, word [r10 + 2*lane]
            self.code
                .extend_from_slice(&[0x41, 0x0f, 0xb7, 0x42, lane * 2]);
            // shr eax, shift
            self.code.extend_from_slice(&[0xc1, 0xe8, shift]);
            // mov [r9 + lane], al
            self.code.extend_from_slice(&[0x41, 0x88, 0x41, lane]);
        }
        // mov qword [r9 + 8], 0: SHRN writes the lower half and clears the rest.
        self.code
            .extend_from_slice(&[0x49, 0xc7, 0x41, 0x08, 0, 0, 0, 0]);
    }

    /// `ADDHN`/`SUBHN`/`RADDHN`/`RSUBHN`: two source elements added or
    /// subtracted at their own width, the sum shifted right by one destination
    /// element, and the low bits of that kept.
    ///
    /// Lane by lane over the three vector registers, for the reason the whole
    /// milestone gives: the host has no instruction that narrows across a lane
    /// boundary the way these do, and a lane-by-lane lowering can be checked
    /// against the manual's loop. The sources are whole registers and `size` is
    /// the destination element width, so a lane reads `2 * size` bytes and
    /// writes `size`.
    ///
    /// The arithmetic is done at 64 bits whatever the element width, and the
    /// bits above one element are allowed to be garbage: the shift and the
    /// store keep exactly the destination element's bits, which is the high
    /// half of the source-wide sum. A subtraction that borrows is the same
    /// question - `a - b` in two's complement shifted right by the element
    /// width carries the borrow through every bit above it, so the bits that
    /// survive the store are the ones the architecture defines.
    #[allow(clippy::too_many_arguments)] // one parameter per decoded field
    fn lower_narrow_arithmetic(
        &mut self,
        rd: u8,
        rn: u8,
        rm: u8,
        q: bool,
        size: u8,
        subtract: bool,
        round: bool,
    ) {
        debug_assert!(
            matches!(size, 1 | 2 | 4),
            "the element sizes the decoder accepts"
        );
        self.vector_address_into(R9, rn);
        self.vector_address_into(R10, rm);
        self.vector_address_into(R8, rd);
        let source_element = size * 2;
        let shift = size * 8;
        let base: u8 = if q { 8 } else { 0 };
        for lane in 0..8 / size {
            let from = lane * source_element;
            // Load one source element of each operand, zero-extended to 64 bits.
            match size {
                1 => {
                    // movzx eax, word [r9 + from] / movzx edx, word [r10 + from]
                    self.code.extend_from_slice(&[0x41, 0x0f, 0xb7, 0x41, from]);
                    self.code.extend_from_slice(&[0x41, 0x0f, 0xb7, 0x52, from]);
                }
                2 => {
                    // mov eax, [r9 + from] / mov edx, [r10 + from], both zero-extending
                    self.code.extend_from_slice(&[0x41, 0x8b, 0x41, from]);
                    self.code.extend_from_slice(&[0x41, 0x8b, 0x52, from]);
                }
                _ => {
                    // mov rax, [r9 + from] / mov rdx, [r10 + from]
                    self.code.extend_from_slice(&[0x49, 0x8b, 0x41, from]);
                    self.code.extend_from_slice(&[0x49, 0x8b, 0x52, from]);
                }
            }
            // add rax, rdx / sub rax, rdx
            if subtract {
                self.code.extend_from_slice(&[0x48, 0x29, 0xd0]);
            } else {
                self.code.extend_from_slice(&[0x48, 0x01, 0xd0]);
            }
            if round {
                let constant = 1u32 << (shift - 1);
                if size == 4 {
                    // `add rax, imm32` sign-extends, and 0x8000_0000 sign-extends
                    // to a negative number, so the constant goes through a
                    // register instead of an immediate.
                    self.code.extend_from_slice(&[0xba]);
                    self.code.extend_from_slice(&constant.to_le_bytes());
                    self.code.extend_from_slice(&[0x48, 0x01, 0xd0]);
                } else {
                    self.code.extend_from_slice(&[0x48, 0x05]);
                    self.code.extend_from_slice(&constant.to_le_bytes());
                }
            }
            // shr rax, shift
            self.code.extend_from_slice(&[0x48, 0xc1, 0xe8, shift]);
            // Store the low `size` bytes into the destination half.
            let into = base + lane * size;
            match size {
                1 => self.code.extend_from_slice(&[0x41, 0x88, 0x40, into]),
                2 => self.code.extend_from_slice(&[0x66, 0x41, 0x89, 0x40, into]),
                _ => self.code.extend_from_slice(&[0x41, 0x89, 0x40, into]),
            }
        }
        if !q {
            // The non-`2` form writes the lower half and clears the upper one.
            self.code
                .extend_from_slice(&[0x49, 0xc7, 0x40, 0x08, 0, 0, 0, 0]);
        }
    }

    /// `LDR Qt, [Xn, #imm]!`: the base moves first, then sixteen bytes are read
    /// from the moved base into a vector register.
    fn lower_vector_writeback(&mut self, rt: u8, rn: u8, offset: i64, store: bool, post: bool) {
        let base_disp = if rn == 31 {
            SP_OFFSET
        } else {
            register_offset(rn as usize)
        };
        // The accessed address: the base itself for post-index, base + offset for
        // pre-index. Both are materialised in `R11`, which is where the memory
        // paths below expect the address.
        self.load_frame(R11, base_disp);
        if !post && offset != 0 {
            self.add_immediate(R11, offset as i32);
        }
        if !post {
            // Pre-index: the guest's base is written before the access, so a fault
            // leaves it at the address the access tried. The store clobbers `R11`,
            // so the address is materialised again afterwards rather than trusted
            // to have survived it.
            self.store_frame(HELPER_ADDRESS_SLOT, R11);
            self.store_stack_or_register(rn, R11);
            // The base write clobbers `R11` and the register it wrote is now the
            // new base, so the address comes back from the frame slot rather than
            // from either: re-deriving it from the register would add the offset
            // twice.
            self.load_frame(R11, HELPER_ADDRESS_SLOT);
        }
        if store {
            self.vector_load_store_at_r11(rt, false, 16);
        } else {
            self.store_frame(HELPER_ADDRESS_SLOT, R11);
            self.record_access_pc();
            self.call_memory_helper16b(true);
            self.vector_address_into(R10, rt);
            for half in 0..2usize {
                self.load_frame(RAX, SCRATCH_SLOT + half * 8);
                self.code
                    .extend_from_slice(&[0x49, 0x89, 0x42, (half * 8) as u8]); // mov [r10+half*8], rax
            }
        }
        if post {
            // Post-index: the base moves after the access, computed from the value
            // it had, so a fault leaves it where it was.
            self.load_frame(R11, base_disp);
            if offset != 0 {
                self.add_immediate(R11, offset as i32);
            }
            self.store_stack_or_register(rn, R11);
        }
    }

    /// `CMEQ Vd.16B, Vn.16B, #0`: sixteen lanes, each all ones where the source
    /// lane is zero.
    ///
    /// Lane by lane: a byte compare, a set-if-equal and a negation, which turns
    /// the 0/1 flag into the 0x00/0xff mask the architecture defines.
    /// `LDADD` and its ordered forms: a call to `atomic_load_add_helper`.
    ///
    /// The acquire and release bits are not passed, because with one guest
    /// thread they order nothing; the helper's comment says so, and a thread
    /// model would have to pass them and act on them.
    fn lower_atomic_load_add(&mut self, rt: u8, rn: u8, rs: u8, width: u8) {
        self.load_frame(RDI, CONTEXT_SLOT);
        self.code.extend_from_slice(&[0x4c, 0x8b, 0x9f]);
        self.code
            .extend_from_slice(&(std::mem::offset_of!(GuestContext, memory) as i32).to_le_bytes());
        self.code.extend_from_slice(&[0x4d, 0x8b, 0x9b]);
        self.code.extend_from_slice(
            &(std::mem::offset_of!(GuestMemory, atomic_bridge) as i32).to_le_bytes(),
        );
        self.code.extend_from_slice(&[0xbe]);
        self.code.extend_from_slice(&u32::from(rn).to_le_bytes()); // mov esi, rn
        self.code.extend_from_slice(&[0xba]);
        self.code.extend_from_slice(&u32::from(rs).to_le_bytes()); // mov edx, rs
        self.code.extend_from_slice(&[0xb9]);
        self.code.extend_from_slice(&u32::from(width).to_le_bytes()); // mov ecx, width
        self.code.extend_from_slice(&[0x41, 0xff, 0xd3]); // call r11
        // The helper returns the old value in RAX; the destination is written
        // through the block's own register path so it survives the exit.
        self.store_register_or_discard(rt, RAX);
    }

    /// `EXT`: copy the window that starts at byte `imm` of the two sources laid
    /// end to end.
    ///
    /// Emitted rather than called out to a helper, and the reason is the one the
    /// shift forms do not have: `imm` is a field of the instruction, so the
    /// splice is at a fixed offset that the translator knows while it is
    /// emitting. A byte-granular copy at a constant offset is a handful of
    /// moves; a variable offset would have been a helper.
    fn lower_vector_extract(&mut self, rd: u8, rn: u8, rm: u8, q: bool, imm4: u8) {
        self.vector_address_into(R8, rd);
        self.vector_address_into(R9, rn);
        self.vector_address_into(R10, rm);
        let len = if q { 16u8 } else { 8u8 };
        let start = usize::from(imm4);
        let len_usize = usize::from(len);
        for byte in 0..len {
            let at = start + usize::from(byte);
            // ModRM for `[r9 + disp8]` is 0x41 and for `[r10 + disp8]` is 0x42:
            // the register number is the rm field with REX.B set, and the source
            // of the load is `al` in both.
            let (modrm, offset) = if at < len_usize {
                (0x41u8, at)
            } else {
                (0x42u8, at - len_usize)
            };
            // movzx eax, byte [r9|r10 + offset]
            self.code
                .extend_from_slice(&[0x41, 0x0f, 0xb6, modrm, offset as u8]);
            // mov [r8 + byte], al
            self.code.extend_from_slice(&[0x41, 0x88, 0x40, byte]);
        }
        if !q {
            // A 64-bit arrangement zeroes the upper half of the destination.
            self.code
                .extend_from_slice(&[0x49, 0xc7, 0x41, 0x08, 0, 0, 0, 0]);
        }
    }

    fn lower_vector_compare_zero(&mut self, rd: u8, rn: u8, q: bool) {
        self.vector_address_into(R10, rn);
        self.vector_address_into(R9, rd);
        let lanes = if q { 16u8 } else { 8u8 };
        for lane in 0..lanes {
            // movzx eax, byte [r10 + lane]
            self.code.extend_from_slice(&[0x41, 0x0f, 0xb6, 0x42, lane]);
            // test eax, eax
            self.code.extend_from_slice(&[0x85, 0xc0]);
            // sete al
            self.code.extend_from_slice(&[0x0f, 0x94, 0xc0]);
            // neg al: 0x01 becomes 0xff
            self.code.extend_from_slice(&[0xf6, 0xd8]);
            // mov [r9 + lane], al
            self.code.extend_from_slice(&[0x41, 0x88, 0x41, lane]);
        }
        if !q {
            // A 64-bit arrangement zeroes the upper half of the destination.
            self.code
                .extend_from_slice(&[0x49, 0xc7, 0x41, 0x08, 0, 0, 0, 0]); // mov qword [r9+8], 0
        }
    }

    /// The variable shifts: `LSLV`, `LSRV`, `ASRV` and `RORV` at both widths.
    ///
    /// The host masks a variable shift count the same way the architecture
    /// does: five bits at 32, six at 64. No explicit mask is needed, and a count
    /// of zero leaves the value untouched at both widths.
    /// `UDIV`/`SDIV`, both widths.
    ///
    /// The host's divides fault where the architecture answers: `div` and `idiv`
    /// both trap on a zero divisor, and `idiv` also traps on the most negative
    /// dividend over -1. Both cases are answered before the divide is issued, so
    /// the host's exception never reaches the guest. The signed form negates the
    /// dividend for that second case, which is what the architecture answers and
    /// what a two's complement negation of the most negative value produces.
    ///
    /// A 32-bit form writes `Wd`, so every path writes a 32-bit destination and
    /// the upper half of the frame slot is cleared with it.
    fn lower_divide(&mut self, rd: u8, rn: u8, rm: u8, signed: bool, wide: bool) {
        if wide {
            self.load_operand(RAX, rn);
            self.load_operand(R11, rm);
        } else {
            self.load_operand32(RAX, rn);
            self.load_operand32(R11, rm);
        }

        // test r11, r11
        self.emit_rex(wide, R11, 0, R11);
        self.code.push(0x85);
        self.code.push(0xc0 | ((R11 & 7) << 3) | (R11 & 7));
        let to_zero = self.jcc_rel32(0x4); // jz

        let mut to_done = Vec::new();
        if signed {
            // cmp r11, -1 ; je negate
            self.emit_rex(wide, 7, 0, R11);
            self.code.push(0x83);
            self.code.push(0xc0 | (7 << 3) | (R11 & 7));
            self.code.push(0xff);
            let to_negate = self.jcc_rel32(0x4); // je
            // cdq / cqo: sign-extend the dividend into the high half of the pair.
            if wide {
                self.code.extend_from_slice(&[0x48, 0x99]);
            } else {
                self.code.push(0x99);
            }
            self.emit_rex(wide, 7, 0, R11);
            self.code.push(0xf7);
            self.code.push(0xc0 | (7 << 3) | (R11 & 7)); // idiv r11
            to_done.push(self.jmp_rel32());

            self.patch_here(to_negate);
            // neg rax / eax: the quotient MIN / -1, which the architecture
            // answers with the dividend itself.
            self.emit_rex(wide, 3, 0, RAX);
            self.code.push(0xf7);
            self.code.push(0xc0 | (3 << 3) | (RAX & 7));
            to_done.push(self.jmp_rel32());
        } else {
            // xor edx, edx clears the high half of the dividend pair.
            self.code.extend_from_slice(&[0x31, 0xd2]);
            self.emit_rex(wide, 6, 0, R11);
            self.code.push(0xf7);
            self.code.push(0xc0 | (6 << 3) | (R11 & 7)); // div r11
            to_done.push(self.jmp_rel32());
        }

        self.patch_here(to_zero);
        // xor eax, eax: a zero divisor answers zero, and a 32-bit write clears
        // the upper half of the destination on both widths.
        self.code.extend_from_slice(&[0x31, 0xc0]);
        // Every path that produced a quotient lands here, past the zero answer,
        // which is why the jumps are patched after it rather than before.
        for jump in to_done {
            self.patch_here(jump);
        }

        self.store_register_or_discard(rd, RAX);
    }

    /// Point a rel32 field emitted at `patch` at the current end of the code.
    fn patch_here(&mut self, patch: usize) {
        let next = patch + 4;
        let displacement = self.code.len() as i64 - next as i64;
        let displacement = i32::try_from(displacement).expect("a local jump is within range");
        self.code[patch..next].copy_from_slice(&displacement.to_le_bytes());
    }

    fn lower_variable_shift(&mut self, rd: u8, rn: u8, rm: u8, op: arm64::Shift, wide: bool) {
        self.load_operand(RAX, rn);
        // The shift count comes from a register field, where 31 is the zero
        // register: a count of zero leaves the value alone.
        self.load_operand(RCX, rm);
        if !wide {
            self.code.extend_from_slice(&[0x89, 0xc0]); // mov eax, eax
        }
        match (op, wide) {
            (arm64::Shift::Lsl, true) => self.code.extend_from_slice(&[0x48, 0xd3, 0xe0]),
            (arm64::Shift::Lsr, true) => self.code.extend_from_slice(&[0x48, 0xd3, 0xe8]),
            (arm64::Shift::Asr, true) => self.code.extend_from_slice(&[0x48, 0xd3, 0xf8]),
            (arm64::Shift::Ror, true) => self.code.extend_from_slice(&[0x48, 0xd3, 0xc8]),
            (arm64::Shift::Lsl, false) => self.code.extend_from_slice(&[0xd3, 0xe0]),
            (arm64::Shift::Lsr, false) => self.code.extend_from_slice(&[0xd3, 0xe8]),
            (arm64::Shift::Asr, false) => self.code.extend_from_slice(&[0xd3, 0xf8]),
            (arm64::Shift::Ror, false) => self.code.extend_from_slice(&[0xd3, 0xc8]),
        }
        if !wide {
            self.code.extend_from_slice(&[0x89, 0xc0]); // mov eax, eax: zero-extend
        }
        self.store_register_or_discard(rd, RAX);
    }

    /// `CAS`: load, compare, store on a match, and write the load back on a
    /// mismatch.
    ///
    /// One thread cannot contend, so the acquire-release bits are hints; what
    /// matters is that a mismatched compare leaves memory untouched and updates
    /// the expected register with what it read.
    /// The data-processing (1 source) group: `RBIT`, `REV16`, `REV32`, `REV`,
    /// `CLZ` and `CLS`.
    ///
    /// Register 31 is the zero register in both positions: the manual's
    /// "Data-processing (1 source)" takes a register operand and a register
    /// destination, so there is no SP form, no writeback, and none of these
    /// instructions touches NZCV. Each lowering works on the guest value in
    /// RAX, and the 32-bit forms leave its upper half zero because every 32-bit
    /// x86 write to a register clears it.
    fn lower_one_source(&mut self, rd: u8, rn: u8, operation: OneSourceOperation, wide: bool) {
        if wide {
            self.load_operand(RAX, rn);
        } else {
            self.load_operand32(RAX, rn);
        }
        match operation {
            OneSourceOperation::ReverseBits => self.lower_reverse_bits(wide),
            OneSourceOperation::ReverseBytesInHalfwords => {
                self.lower_reverse_bytes_in_halfwords(wide)
            }
            OneSourceOperation::ReverseBytesInWords => self.lower_reverse_bytes_in_words(),
            OneSourceOperation::ReverseBytes => {
                if wide {
                    self.code.extend_from_slice(&[0x48, 0x0f, 0xc8]); // bswap rax
                } else {
                    self.code.extend_from_slice(&[0x0f, 0xc8]); // bswap eax
                }
            }
            OneSourceOperation::CountLeadingZeros => self.lower_count_leading_zeros(wide),
            OneSourceOperation::CountLeadingSignBits => {
                // CLS is the leading zero count of the value exclusive-ored
                // with its own arithmetic shift by one: the first bit that
                // differs from the sign bit is the only one that survives, so
                // that count is one more than the answer.
                if wide {
                    self.code.extend_from_slice(&[0x49, 0x89, 0xc3]); // mov r11, rax
                    self.code.extend_from_slice(&[0x49, 0xc1, 0xfb, 1]); // sar r11, 1
                } else {
                    self.code.extend_from_slice(&[0x41, 0x89, 0xc3]); // mov r11d, eax
                    self.code.extend_from_slice(&[0x41, 0xc1, 0xfb, 1]); // sar r11d, 1
                }
                self.code.extend_from_slice(&[0x4c, 0x31, 0xd8]); // xor rax, r11
                self.lower_count_leading_zeros(wide);
                self.code.extend_from_slice(&[0xff, 0xc8]); // dec eax
            }
        }
        self.store_register_or_discard(rd, RAX);
    }

    /// `RBIT`: swap adjacent bits, then pairs, then nibbles, then reverse the
    /// bytes. After the three mask-and-shift rounds each byte holds the reverse
    /// of itself, so reversing the byte order finishes the register.
    fn lower_reverse_bits(&mut self, wide: bool) {
        let rounds: [(u8, u64); 3] = [
            (1, 0x5555_5555_5555_5555),
            (2, 0x3333_3333_3333_3333),
            (4, 0x0f0f_0f0f_0f0f_0f0f),
        ];
        for (amount, mask) in rounds {
            if wide {
                self.mov_imm64(R11, mask);
                self.code.extend_from_slice(&[0x49, 0x89, 0xc2]); // mov r10, rax
                self.code.extend_from_slice(&[0x49, 0xc1, 0xea, amount]); // shr r10, amount
                self.code.extend_from_slice(&[0x4d, 0x21, 0xda]); // and r10, r11
                self.code.extend_from_slice(&[0x4c, 0x21, 0xd8]); // and rax, r11
                self.code.extend_from_slice(&[0x48, 0xc1, 0xe0, amount]); // shl rax, amount
                self.code.extend_from_slice(&[0x4c, 0x09, 0xd0]); // or rax, r10
            } else {
                self.mov_imm32(R11, (mask & 0xffff_ffff) as u32);
                self.code.extend_from_slice(&[0x41, 0x89, 0xc2]); // mov r10d, eax
                self.code.extend_from_slice(&[0x41, 0xc1, 0xea, amount]); // shr r10d, amount
                self.code.extend_from_slice(&[0x45, 0x21, 0xda]); // and r10d, r11d
                self.code.extend_from_slice(&[0x44, 0x21, 0xd8]); // and eax, r11d
                self.code.extend_from_slice(&[0xc1, 0xe0, amount]); // shl eax, amount
                self.code.extend_from_slice(&[0x44, 0x09, 0xd0]); // or eax, r10d
            }
        }
        if wide {
            self.code.extend_from_slice(&[0x48, 0x0f, 0xc8]); // bswap rax
        } else {
            self.code.extend_from_slice(&[0x0f, 0xc8]); // bswap eax
        }
    }

    /// `REV16`: every halfword keeps its place and swaps its two bytes, which
    /// is the low byte of each halfword shifted up and the high byte shifted
    /// down.
    fn lower_reverse_bytes_in_halfwords(&mut self, wide: bool) {
        if wide {
            self.code.extend_from_slice(&[0x49, 0x89, 0xc2]); // mov r10, rax
            self.mov_imm64(R11, 0x00ff_00ff_00ff_00ff);
            self.code.extend_from_slice(&[0x4d, 0x21, 0xda]); // and r10, r11
            self.code.extend_from_slice(&[0x49, 0xc1, 0xe2, 8]); // shl r10, 8
            self.mov_imm64(R11, 0xff00_ff00_ff00_ff00);
            self.code.extend_from_slice(&[0x4c, 0x21, 0xd8]); // and rax, r11
            self.code.extend_from_slice(&[0x48, 0xc1, 0xe8, 8]); // shr rax, 8
            self.code.extend_from_slice(&[0x4c, 0x09, 0xd0]); // or rax, r10
        } else {
            self.code.extend_from_slice(&[0x41, 0x89, 0xc2]); // mov r10d, eax
            self.mov_imm32(R11, 0x00ff_00ff);
            self.code.extend_from_slice(&[0x45, 0x21, 0xda]); // and r10d, r11d
            self.code.extend_from_slice(&[0x41, 0xc1, 0xe2, 8]); // shl r10d, 8
            self.mov_imm32(R11, 0xff00_ff00);
            self.code.extend_from_slice(&[0x44, 0x21, 0xd8]); // and eax, r11d
            self.code.extend_from_slice(&[0xc1, 0xe8, 8]); // shr eax, 8
            self.code.extend_from_slice(&[0x44, 0x09, 0xd0]); // or eax, r10d
        }
    }

    /// `REV32`, 64-bit only: the two words swap places and each reverses its
    /// own four bytes.
    fn lower_reverse_bytes_in_words(&mut self) {
        self.code.extend_from_slice(&[0x49, 0x89, 0xc2]); // mov r10, rax
        self.code.extend_from_slice(&[0x49, 0xc1, 0xea, 32]); // shr r10, 32
        self.code.extend_from_slice(&[0x41, 0x0f, 0xca]); // bswap r10d
        self.code.extend_from_slice(&[0x49, 0xc1, 0xe2, 32]); // shl r10, 32
        self.code.extend_from_slice(&[0x0f, 0xc8]); // bswap eax
        self.code.extend_from_slice(&[0x4c, 0x09, 0xd0]); // or rax, r10
    }

    /// `CLZ`: `bsr` gives the index of the highest set bit, so the count is one
    /// less than the width minus that index. `bsr` leaves its destination
    /// undefined for a zero source and sets ZF, so the zero case takes its own
    /// path and produces the width itself.
    fn lower_count_leading_zeros(&mut self, wide: bool) {
        if wide {
            self.code.extend_from_slice(&[0x49, 0x89, 0xc2]); // mov r10, rax
            self.code.extend_from_slice(&[0x4d, 0x0f, 0xbd, 0xd2]); // bsr r10, r10
        } else {
            self.code.extend_from_slice(&[0x44, 0x0f, 0xbd, 0xd0]); // bsr r10d, eax
        }
        let zero = self.jcc_rel32(0x5); // jnz: the source was not zero
        self.mov_imm32(R10, u32::MAX); // mov r10d, -1
        let have_index = self.code.len();
        self.patch_rel32(zero, have_index);
        self.code.push(0xb8); // mov eax, the width minus one
        self.code
            .extend_from_slice(&(if wide { 63u32 } else { 31u32 }).to_le_bytes());
        self.code.extend_from_slice(&[0x44, 0x29, 0xd0]); // sub eax, r10d
    }

    /// `SWP <Ws>, <Wt>, [<Xn|SP>]`: the old memory value into `Rt`, `Rs` into
    /// memory.
    ///
    /// The acquire and release bits are hints at one thread, which is the
    /// reasoning the CAS lowering below records: there is nothing to order
    /// against, so every ordering lowers the same way.
    ///
    /// Both halves are here and neither can be dropped. A lowering that loads
    /// and forgets the store leaves the lock word unchanged, so a guest waiting
    /// on it spins forever; one that stores before loading returns the value it
    /// just wrote and tells the caller it won a lock it never took.
    fn lower_swap(&mut self, rs: u8, rt: u8, rn: u8, width: u8) {
        let base_disp = if rn == 31 {
            SP_OFFSET
        } else {
            register_offset(rn as usize)
        };
        self.load_frame(R11, base_disp);
        self.store_frame(HELPER_ADDRESS_SLOT, R11);
        self.record_access_pc();
        self.call_memory_helper(true, u64::from(width));
        // The old value has to survive the store path's own helper call.
        self.store_frame(TEMP_SLOT, RAX);
        if rs == 31 {
            self.code.extend_from_slice(&[0x45, 0x31, 0xdb]); // xor r11d, r11d
        } else {
            self.load_frame(R11, register_offset(rs as usize));
        }
        match width {
            1 => self.code.extend_from_slice(&[0x45, 0x0f, 0xb6, 0xdb]), // movzx r11d, r11b
            2 => self.code.extend_from_slice(&[0x45, 0x0f, 0xb7, 0xdb]), // movzx r11d, r11w
            4 => self.code.extend_from_slice(&[0x45, 0x89, 0xdb]),       // mov r11d, r11d
            _ => {}
        }
        self.store_frame(HELPER_VALUE_SLOT, R11);
        self.call_memory_helper(false, u64::from(width));
        self.load_frame(RAX, TEMP_SLOT);
        self.store_register_or_discard(rt, RAX);
    }

    fn lower_compare_and_swap(&mut self, rs: u8, rt: u8, rn: u8, wide: bool) {
        let width = if wide { 8u64 } else { 4 };
        let base_disp = if rn == 31 {
            SP_OFFSET
        } else {
            register_offset(rn as usize)
        };
        self.load_frame(R11, base_disp);
        self.store_frame(HELPER_ADDRESS_SLOT, R11);
        self.record_access_pc();
        self.call_memory_helper(true, width);
        // The loaded value has to survive the store path's own helper call.
        self.store_frame(TEMP_SLOT, RAX);
        // `Rs` is a register field, so 31 is the zero register and not a slot:
        // the compare value is zero, and a mismatch leaves the loaded value
        // nowhere.
        if rs == 31 {
            self.code.extend_from_slice(&[0x45, 0x31, 0xdb]); // xor r11d, r11d
        } else {
            self.load_frame(R11, register_offset(rs as usize));
        }
        if !wide {
            self.code.extend_from_slice(&[0x45, 0x89, 0xdb]); // mov r11d, r11d
        }
        self.code.extend_from_slice(&[0x4c, 0x39, 0xd8]); // cmp rax, r11
        let mismatch = self.jcc_rel32(0x5); // jne
        if rt == 31 {
            self.code.extend_from_slice(&[0x45, 0x31, 0xdb]); // xor r11d, r11d
        } else {
            self.load_frame(R11, register_offset(rt as usize));
        }
        if !wide {
            self.code.extend_from_slice(&[0x45, 0x89, 0xdb]); // mov r11d, r11d
        }
        self.store_frame(HELPER_VALUE_SLOT, R11);
        self.call_memory_helper(false, width);
        let done = self.jmp_rel32();
        let here = self.code.len();
        self.patch_rel32(mismatch, here);
        // A mismatch leaves the observed value in `Rs`, the comparand register -
        // not in `Rt`, which is the value the store would have written. Writing
        // `Rt` here reports nothing to the retry loop and silently clobbers the
        // register the caller passed as the new value.
        self.load_frame(RAX, TEMP_SLOT);
        if rs != 31 {
            self.store_register_or_discard(rs, RAX);
        }
        let end = self.code.len();
        self.patch_rel32(done, end);
    }

    /// The widening multiply-add: extend both operands' low 32 bits, multiply
    /// at 64, then accumulate or subtract.
    fn lower_multiply_long(
        &mut self,
        rd: u8,
        rn: u8,
        rm: u8,
        ra: u8,
        subtract: bool,
        signed: bool,
    ) {
        self.load_operand(RAX, rn);
        self.load_operand(R11, rm);
        if signed {
            self.code.extend_from_slice(&[0x48, 0x63, 0xc0]); // movsxd rax, eax
            self.code.extend_from_slice(&[0x4d, 0x63, 0xdb]); // movsxd r11, r11d
        } else {
            self.code.extend_from_slice(&[0x89, 0xc0]); // mov eax, eax
            self.code.extend_from_slice(&[0x45, 0x89, 0xdb]); // mov r11d, r11d
        }
        self.code.extend_from_slice(&[0x49, 0x0f, 0xaf, 0xc3]); // imul rax, r11
        if ra == 31 {
            if subtract {
                self.code.extend_from_slice(&[0x48, 0xf7, 0xd8]); // neg rax
            }
        } else {
            self.load_frame(R11, register_offset(ra as usize));
            if subtract {
                // The accumulator is the minuend, so the product cannot be in
                // RAX when the subtraction happens: RAX = Ra - product.
                self.code.extend_from_slice(&[0x49, 0x29, 0xc3]); // sub r11, rax
                self.code.extend_from_slice(&[0x4c, 0x89, 0xd8]); // mov rax, r11
            } else {
                self.code.extend_from_slice(&[0x4c, 0x01, 0xd8]); // add rax, r11
            }
        }
        if rd != 31 {
            self.store_register_or_discard(rd, RAX);
        }
    }

    /// `LDXR`/`LDAXR`: the load, then the monitor on the address.
    fn lower_load_exclusive(&mut self, rt: u8, rn: u8, width: u8) {
        let base_disp = if rn == 31 {
            SP_OFFSET
        } else {
            register_offset(rn as usize)
        };
        self.load_frame(R11, base_disp);
        self.store_frame(HELPER_ADDRESS_SLOT, R11);
        self.record_access_pc();
        self.mov_imm64(R11, u64::from(width));
        self.store_frame(TEMP_SLOT, R11);
        self.call_exclusive_helper(true);
        if rt != 31 {
            self.store_register_or_discard(rt, RAX);
        }
    }

    /// `STXR`/`STLXR`: store if the monitor is held, and report in `Rs`.
    fn lower_store_exclusive(&mut self, rs: u8, rt: u8, rn: u8, width: u8) {
        let base_disp = if rn == 31 {
            SP_OFFSET
        } else {
            register_offset(rn as usize)
        };
        self.load_frame(R11, base_disp);
        self.store_frame(HELPER_ADDRESS_SLOT, R11);
        self.record_access_pc();
        if rt == 31 {
            self.code.extend_from_slice(&[0x31, 0xc0]); // xor eax, eax
        } else {
            self.load_frame(RAX, register_offset(rt as usize));
        }
        self.store_frame(HELPER_VALUE_SLOT, RAX);
        self.mov_imm64(R11, u64::from(width));
        self.store_frame(TEMP_SLOT, R11);
        self.call_exclusive_helper(false);
        if rs != 31 {
            self.store_frame(register_offset(rs as usize), RAX);
        }
    }

    /// The exclusive helper call: the width travels in the frame, because the
    /// monitor is about the address rather than the width.
    fn call_exclusive_helper(&mut self, load: bool) {
        self.load_frame(RAX, CONTEXT_SLOT);
        self.mem_op(
            0x8b,
            R11,
            RAX,
            std::mem::offset_of!(GuestContext, memory) as i32,
        );
        self.store_frame(HELPER_MEMORY_SLOT, R11);
        let helper_offset = if load {
            std::mem::offset_of!(GuestMemory, read_exclusive_bridge)
        } else {
            std::mem::offset_of!(GuestMemory, write_exclusive_bridge)
        };
        self.mem_op(0x8b, R11, R11, helper_offset as i32);
        self.code.extend_from_slice(&[0x41, 0xff, 0xd3]); // call r11
        self.leave_on_fault();
    }

    /// `SBFM`/`BFM`/`UBFM`: rotate, mask, then extend or insert.
    ///
    /// The field is the source rotated right by `immr` and masked to
    /// `imms + 1` bits. `immr == 0` skips the rotate; `imms == 63` makes the
    /// mask all ones; and when `imms < immr` the rotation is what wraps the
    /// field round, which is the case a shift-then-mask gets wrong.
    fn lower_bitfield(
        &mut self,
        rd: u8,
        rn: u8,
        immr: u8,
        imms: u8,
        op: arm64::BitfieldOperation,
        wide: bool,
    ) {
        let bits = if wide { 64u32 } else { 32 };
        // The field starts at `immr`, so when it does not wrap its width is
        // `imms - immr + 1`. Masking `imms + 1` bits keeps the bits the rotation
        // brought in from the top and turns `lsr w0, w0, #27` into a rotate.
        let width = if imms >= immr {
            u32::from(imms - immr) + 1
        } else {
            u32::from(imms) + 1
        };
        let ones: u64 = if width >= 64 {
            u64::MAX
        } else {
            (1u64 << width) - 1
        };
        // The family is two placements and the fields decide which.
        // `imms >= immr` takes `width` bits of the source from `immr` and puts
        // them at bit 0, so the mask is the field's own ones. `imms < immr`
        // puts the source's low `width` bits at bit `datasize - immr`, so the
        // mask is the ones rotated right by `immr`. That placement is the same
        // for all three operations - `BFM`'s `BFI`, `UBFM`'s `LSL`/`LSR` and
        // `SBFM`'s shift aliases - so the mask does not depend on `op`; getting
        // it wrong is a plausible number rather than a fault, which is how the
        // unsigned `lsl` lost its field above bit zero until glibc's
        // `__drand48_iterate` produced a state with a missing short.
        let mask: u64 = if imms < immr {
            if wide {
                ones.rotate_right(u32::from(immr) % 64)
            } else {
                u64::from((ones as u32).rotate_right(u32::from(immr) % 32))
            }
        } else {
            ones
        };

        self.load_operand(RAX, rn);
        if !wide {
            self.code.extend_from_slice(&[0x89, 0xc0]); // mov eax, eax
        }
        if immr != 0 {
            if wide {
                self.code.extend_from_slice(&[0x48, 0xc1, 0xc8, immr]); // ror rax, imm8
            } else {
                self.code.extend_from_slice(&[0xc1, 0xc8, immr % 32]); // ror eax, imm8
            }
        }
        if mask != u64::MAX {
            self.mov_imm64(R11, mask);
            self.code.extend_from_slice(&[0x4c, 0x21, 0xd8]); // and rax, r11 (REX.R for the r11 source)
        }
        match op {
            arm64::BitfieldOperation::Unsigned => {}
            arm64::BitfieldOperation::Signed => {
                // Sign-extend from the field's own top bit, which is `width - 1`
                // after the mask rather than `imms` of the source.
                let shift = 64 - width.min(bits);
                if shift != 0 {
                    self.code.push(0x48);
                    self.code.push(0xc1);
                    self.code.push(0xe0);
                    self.code.push(shift as u8); // shl rax, shift
                    self.code.push(0x48);
                    self.code.push(0xc1);
                    self.code.push(0xf8);
                    self.code.push(shift as u8); // sar rax, shift
                }
            }
            arm64::BitfieldOperation::Insert => {
                // The destination keeps every bit the field does not cover. A
                // 32-bit form writes `Wd`, so only its low word survives and the
                // upper half is cleared by the write rather than kept.
                self.load_frame(R11, register_offset(rd as usize));
                if !wide {
                    // mov r11d, r11d
                    self.emit_rex(false, R11, 0, R11);
                    self.code
                        .extend_from_slice(&[0x89, 0xc0 | ((R11 & 7) << 3) | (R11 & 7)]);
                }
                if mask == u64::MAX {
                    // The field covers every bit, so the destination contributes
                    // nothing.
                    self.code.extend_from_slice(&[0x45, 0x31, 0xdb]); // xor r11d, r11d
                } else {
                    self.mov_imm64(RCX, !mask);
                    self.code.extend_from_slice(&[0x49, 0x21, 0xcb]); // and r11, rcx
                }
                self.code.extend_from_slice(&[0x49, 0x0b, 0xc3]); // or rax, r11
            }
        }
        self.store_register_or_discard(rd, RAX);
    }

    /// `MSR TPIDR_EL0, Xt`: the guest sets its own thread pointer.
    ///
    /// It lands in the context field the read form already reads, so the guest's
    /// write and the engine's read cannot disagree: there is one copy, and the
    /// engine's TLS accesses go through the same field.
    fn lower_write_system_register(&mut self, rt: u8, register: arm64::SystemRegister) {
        let field = match register {
            arm64::SystemRegister::ThreadPointerEl0 => {
                std::mem::offset_of!(GuestContext, thread_pointer)
            }
            _ => unreachable!("only TPIDR_EL0 decodes as writable"),
        };
        self.load_frame(RAX, register_offset(rt as usize));
        self.load_frame(R11, CONTEXT_SLOT);
        self.mem_op(0x89, RAX, R11, field as i32);
    }

    /// `DC ZVA, Xt`: zero the line at the address in `Xt`.
    ///
    /// Four sixteen-byte calls through the bridge that carries an element,
    /// because [`arm64::CACHE_LINE_BYTES`] is four of them. The scratch is
    /// zeroed once, so every call writes zeros, and the address is stored for
    /// each call rather than kept in a register across it: the bridge reads the
    /// address from its frame slot. The address itself is read straight from the
    /// guest register frame - `load_guest_value` does not answer in `RAX`, and
    /// storing `RAX` after it was storing whatever it happened to hold.
    fn lower_data_cache_zero(&mut self, rt: u8) {
        self.code.extend_from_slice(&[0x31, 0xc0]); // xor eax, eax
        for half in 0..2usize {
            self.store_frame(SCRATCH_SLOT + half * 8, RAX);
        }
        self.load_frame(R11, register_offset(rt as usize));
        for element in 0..(arm64::CACHE_LINE_BYTES / 16) {
            self.store_frame(HELPER_ADDRESS_SLOT, R11);
            self.record_access_pc();
            self.call_memory_helper16b(false);
            if element + 1 != arm64::CACHE_LINE_BYTES / 16 {
                self.load_frame(R11, HELPER_ADDRESS_SLOT);
                self.add_immediate(R11, 16);
            }
        }
    }

    /// `CCMN Wn, <Wm|#imm5>, #nzcv, cond`.
    ///
    /// The flags are written either way, from one store: the condition picks
    /// which value is stored, not where it goes. Both operands are the 32-bit
    /// forms, so the sum is taken in 32 bits. `load_guest_value` always answers
    /// in `RAX`, so the second operand is moved to `RCX` before the first is
    /// loaded - loading both into `RAX` leaves the sum of one operand and
    /// whatever `RCX` happened to hold, which is a wrong answer that still
    /// looks like a flag computation.
    #[allow(clippy::too_many_arguments)] // one parameter per decoded field
    fn lower_conditional_compare(
        &mut self,
        rn: u8,
        rm: u8,
        cond: arm64::Condition,
        nzcv: u8,
        immediate: bool,
        subtract: bool,
        wide: bool,
    ) {
        self.emit_condition(cond);
        self.test_register(RAX, RAX);
        let holds = self.jcc_rel32(0x5); // jne: the condition holds
        // The condition does not hold: the flags are the immediate in the
        // instruction, exactly and only those four bits.
        self.mov_imm64(RAX, u64::from(nzcv));
        self.store_byte_frame(NZCV_OFFSET, RAX);
        let done = self.jmp_rel32();
        let compare = self.code.len();
        self.patch_rel32(holds, compare);
        if wide {
            self.load_operand(RAX, rn);
            if immediate {
                self.mov_imm64(R11, u64::from(rm));
            } else {
                self.load_operand(R11, rm);
            }
        } else {
            self.load_operand32(RAX, rn);
            if immediate {
                self.mov_imm32(R11, u32::from(rm));
            } else {
                self.load_operand32(R11, rm);
            }
        }
        // `CCMP` subtracts and `CCMN` adds, and the carry means the opposite
        // thing in the two: after a subtract guest C is "no borrow", which is
        // the host's carry clear.
        if subtract {
            if wide {
                self.code.extend_from_slice(&[0x4c, 0x29, 0xd8]); // sub rax, r11
            } else {
                self.code.extend_from_slice(&[0x44, 0x29, 0xd8]); // sub eax, r11d
            }
            self.pack_nzcv_sub();
        } else {
            if wide {
                self.code.extend_from_slice(&[0x4c, 0x01, 0xd8]); // add rax, r11
            } else {
                self.code.extend_from_slice(&[0x44, 0x01, 0xd8]); // add eax, r11d
            }
            self.pack_nzcv_add();
        }
        self.store_byte_frame(NZCV_OFFSET, RAX);
        let end = self.code.len();
        self.patch_rel32(done, end);
    }

    /// `LDP`/`STP` of two vector registers through the sixteen-byte bridge.
    ///
    /// Each register is one call, not two halves of eight bytes: a fault then
    /// leaves a whole element unwritten instead of a torn one.
    #[allow(clippy::too_many_arguments)] // one parameter per decoded field
    fn lower_vector_load_store_pair(
        &mut self,
        rt: u8,
        rt2: u8,
        rn: u8,
        offset: i64,
        load: bool,
        width: u8,
        mode: arm64::AddressMode,
    ) {
        debug_assert!(matches!(width, 4 | 8 | 16), "the widths the pair carries");
        let base_disp = if rn == 31 {
            SP_OFFSET
        } else {
            register_offset(rn as usize)
        };
        // The offset form and the pre-index form both access at base + offset:
        // pre-index also writes that address back, which happens below. Only
        // the post-index form accesses at the base itself and writes back
        // afterwards.
        //
        // This used to be zero for every mode but pre-index, so the offset was
        // dropped in the plain form and `stp q2, q3, [x5, #-32]` wrote at
        // `x5` and `x5 + 16`. That is the second half of the overlapping block
        // copy glibc's `memcpy` does above 32 bytes, so every such copy came
        // out with its head right and its tail short - and the first body that
        // exercised it was the one at `0xa3300`.
        let element_base = match mode {
            arm64::AddressMode::PostIndex => 0,
            _ => offset,
        };
        for (index, register) in [rt, rt2].into_iter().enumerate() {
            self.load_frame(R11, base_disp);
            let element = element_base + (index as i64) * i64::from(width);
            if element != 0 {
                self.add_immediate(R11, element as i32);
            }
            // One element through the same move the single-register forms use,
            // so the 32- and 64-bit pairs get the scalar bridge and its zeroing
            // of the rest of the register for free rather than by a second
            // implementation of the width table.
            self.vector_load_store_at_r11(register, load, width);
        }
        // The writeback goes through the stack-pointer path: a base of SP is
        // legal here - `ldp q0, q1, [sp], #32` is an ordinary instruction - and
        // declining to move SP, as this used to, runs plausible code with a
        // wrong register. It is emitted after the accesses, which is what the
        // ISA says the post-index form does; the fixture cannot tell the two
        // orders apart, so this is the reading of the manual and not a bug the
        // tests caught.
        if matches!(
            mode,
            arm64::AddressMode::PreIndex | arm64::AddressMode::PostIndex
        ) {
            self.load_frame(R11, base_disp);
            self.add_immediate(R11, offset as i32);
            self.store_stack_or_register(rn, R11);
        }
    }

    /// Call the sixteen-byte bridge, which takes the frame scratch's address
    /// rather than a value.
    fn call_memory_helper16b(&mut self, load: bool) {
        self.load_frame(RAX, CONTEXT_SLOT);
        self.mem_op(
            0x8b,
            R11,
            RAX,
            std::mem::offset_of!(GuestContext, memory) as i32,
        );
        self.store_frame(HELPER_MEMORY_SLOT, R11);
        let helper_offset = if load {
            std::mem::offset_of!(GuestMemory, read_memory_bridge16b)
        } else {
            std::mem::offset_of!(GuestMemory, write_memory_bridge16b)
        };
        self.mem_op(0x8b, R11, R11, helper_offset as i32);
        self.code.extend_from_slice(&[0x41, 0xff, 0xd3]); // call r11
        self.leave_on_fault();
    }

    fn lower_vector_duplicate(&mut self, rd: u8, rn: u8, q: bool, size: u8, index: u8) {
        self.vector_address(rn);
        let lane = i32::from(size) * i32::from(index);
        if lane != 0 {
            self.add_immediate(RAX, lane);
        }
        match size {
            1 => self.code.extend_from_slice(&[0x0f, 0xb6, 0x00]),
            2 => self.code.extend_from_slice(&[0x0f, 0xb7, 0x00]),
            4 => self.code.extend_from_slice(&[0x8b, 0x00]),
            _ => self.code.extend_from_slice(&[0x48, 0x8b, 0x00]),
        }
        let multiplier: u64 = match size {
            1 => 0x0101_0101_0101_0101,
            2 => 0x0001_0001_0001_0001,
            4 => 0x0000_0001_0000_0001,
            _ => 1,
        };
        if multiplier != 1 {
            self.mov_imm64(R11, multiplier);
            self.code.extend_from_slice(&[0x49, 0x0f, 0xaf, 0xc3]);
        }
        self.store_frame(TEMP_SLOT, RAX);
        self.vector_address(rd);
        self.load_frame(R11, TEMP_SLOT);
        self.code.extend_from_slice(&[0x4c, 0x89, 0x18]);
        if q {
            self.code.extend_from_slice(&[0x4c, 0x89, 0x58, 0x08]);
        }
    }

    /// `DUP Vd.<T>, Wn`: the general-register form of the broadcast.
    ///
    /// The only difference from the element form above is the source: this one
    /// reads a `W`/`X` register, so the value is masked to the element size and
    /// then multiplied by the repeating pattern, exactly as the element form
    /// does once it has its lane.
    fn lower_vector_duplicate_general(&mut self, rd: u8, rn: u8, q: bool, size: u8) {
        self.load_operand(RAX, rn);
        match size {
            1 => self.code.extend_from_slice(&[0x0f, 0xb6, 0xc0]), // movzx eax, al
            2 => self.code.extend_from_slice(&[0x0f, 0xb7, 0xc0]), // movzx eax, ax
            4 => self.code.extend_from_slice(&[0x89, 0xc0]),       // mov eax, eax
            _ => {}
        }
        let multiplier: u64 = match size {
            1 => 0x0101_0101_0101_0101,
            2 => 0x0001_0001_0001_0001,
            4 => 0x0000_0001_0000_0001,
            _ => 1,
        };
        if multiplier != 1 {
            self.mov_imm64(R11, multiplier);
            self.code.extend_from_slice(&[0x49, 0x0f, 0xaf, 0xc3]); // imul rax, r11
        }
        self.store_frame(TEMP_SLOT, RAX);
        self.vector_address(rd);
        self.load_frame(R11, TEMP_SLOT);
        self.code.extend_from_slice(&[0x4c, 0x89, 0x18]); // mov [rax], r11
        if q {
            self.code.extend_from_slice(&[0x4c, 0x89, 0x58, 0x08]); // mov [rax+8], r11
        }
    }

    /// `movdqu xmm, [rax]`.
    fn vector_load(&mut self, index: u8, xmm: u8) {
        self.vector_address(index);
        self.code.extend_from_slice(&[0xf3, 0x0f, 0x6f]);
        self.code.push((xmm & 7) << 3);
    }

    /// Write a vector register back, sixteen bytes or the low eight.
    /// `MOVI`/`MVNI`: the pattern is a constant the decoder already expanded, so
    /// this builds it in a host vector register and stores it.
    fn lower_vector_modified_immediate(&mut self, rd: u8, q: bool, pattern: u64) {
        self.mov_imm64(RAX, pattern);
        self.code.extend_from_slice(&[0x66, 0x48, 0x0f, 0x6e, 0xc0]); // movq xmm0, rax
        if q {
            self.mov_imm64(R11, pattern);
            self.code
                .extend_from_slice(&[0x66, 0x49, 0x0f, 0x3a, 0x22, 0xc3, 0x01]); // pinsrq xmm0, r11, 1
        }
        // Both forms store all sixteen bytes. `MOVQ xmm0, rax` zeroes the upper
        // half of the host register, so the eight bytes the 64-bit form does not
        // name are the zeros the architecture says they are, and the store above
        // writes them. This used to compute the destination address and then
        // overwrite it with zero before storing, which wrote to address `0x8` in
        // the host process: `movi v31.2s, #0` in libc's `copysignf` killed the
        // run. The store it was trying to make was already made.
        self.vector_store(rd, 0, true);
    }

    /// `fadd`, `fsub`, `fmul` or `fdiv` at either precision.
    ///
    /// The guest's vector registers live in memory, so the operation is a load,
    /// an operation against the second operand's memory, and a store - no
    /// register is allocated and nothing has to be kept live across it. The
    /// write is four or eight bytes into a register that is zeroed first,
    /// because a scalar write zeroes the bytes above the value's width. The only
    /// difference between the two rows is the `F2`/`F3` prefix and the store
    /// width: `movsd` and `movss` and the `sd`/`ss` arithmetic share their
    /// opcodes and ModRM bytes.
    fn lower_fp_arithmetic(
        &mut self,
        rd: u8,
        rn: u8,
        rm: u8,
        op: arm64::FpArithmeticOperation,
        double: bool,
    ) {
        let prefix = if double { 0xf2 } else { 0xf3 };
        // Each address is materialised in turn, because the sequence that
        // computes one uses the frame's scratch register: holding two addresses
        // at once across it would need a scratch the encoder does not have.
        self.vector_address_into(RAX, rm);
        self.code.extend_from_slice(&[prefix, 0x0f, 0x10, 0x08]); // movsd/movss xmm1, [rax]
        self.vector_address_into(R10, rn);
        self.code
            .extend_from_slice(&[prefix, 0x41, 0x0f, 0x10, 0x02]); // movsd/movss xmm0, [r10]
        // addsd/addss, subsd/subss, mulsd/mulss, divsd/divss xmm0, xmm1
        let opcode = match op {
            arm64::FpArithmeticOperation::Add => 0x58,
            arm64::FpArithmeticOperation::Sub => 0x5c,
            arm64::FpArithmeticOperation::Mul => 0x59,
            arm64::FpArithmeticOperation::Div => 0x5e,
        };
        self.code.extend_from_slice(&[prefix, 0x0f, opcode, 0xc1]);
        self.vector_address_into(R10, rd);
        self.zero_vector();
        // movsd/movss [r10], xmm0
        self.code
            .extend_from_slice(&[prefix, 0x41, 0x0f, 0x11, 0x02]);
    }

    /// `fcvt` between single and double.
    ///
    /// A load, a conversion and a store, with no helper: unlike the conversions
    /// between an integer and a float there is no saturation edge to answer,
    /// because the destination's range is far larger than the source's in the
    /// widening direction and the narrowing direction is the rounding the host
    /// instruction already does - nearest, ties to even, which is the
    /// architecture's default and the only mode this engine models.
    fn lower_fp_convert_format(&mut self, rd: u8, rn: u8, to_double: bool) {
        self.vector_address_into(RAX, rn);
        if to_double {
            self.code.extend_from_slice(&[0xf3, 0x0f, 0x10, 0x00]); // movss xmm0, [rax]
            self.code.extend_from_slice(&[0xf3, 0x0f, 0x5a, 0xc0]); // cvtss2sd xmm0, xmm0
        } else {
            self.code.extend_from_slice(&[0xf2, 0x0f, 0x10, 0x00]); // movsd xmm0, [rax]
            self.code.extend_from_slice(&[0xf2, 0x0f, 0x5a, 0xc0]); // cvtsd2ss xmm0, xmm0
        }
        self.vector_address_into(R10, rd);
        self.zero_vector();
        if to_double {
            self.code.extend_from_slice(&[0xf2, 0x41, 0x0f, 0x11, 0x02]); // movsd [r10], xmm0
        } else {
            self.code.extend_from_slice(&[0xf3, 0x41, 0x0f, 0x11, 0x02]); // movss [r10], xmm0
        }
    }

    /// `fcsel`: one register or the other, chosen by the guest's flags.
    ///
    /// The select is on the bytes of the value rather than on a number, so both
    /// are moved as bits and `cmovne` picks one - which is why `-0.0` and a NaN
    /// payload survive a select they would not survive an arithmetic
    /// reconstruction. Four bytes are moved for the `S` row and eight for the
    /// `D` row, and the destination is zeroed first so a narrow select does not
    /// leave the bytes above it holding the register's previous value.
    fn lower_fp_conditional_select(
        &mut self,
        rd: u8,
        rn: u8,
        rm: u8,
        condition: arm64::Condition,
        double: bool,
    ) {
        self.emit_condition(condition);
        self.vector_address_into(R10, rn);
        if double {
            self.code.extend_from_slice(&[0x49, 0x8b, 0x0a]); // mov rcx, [r10]
        } else {
            self.code.extend_from_slice(&[0x41, 0x8b, 0x0a]); // mov ecx, [r10]
        }
        self.vector_address_into(R10, rm);
        if double {
            self.code.extend_from_slice(&[0x49, 0x8b, 0x12]); // mov rdx, [r10]
        } else {
            self.code.extend_from_slice(&[0x41, 0x8b, 0x12]); // mov edx, [r10]
        }
        self.test_register(RAX, RAX);
        if double {
            self.code.extend_from_slice(&[0x48, 0x0f, 0x45, 0xd1]); // cmovne rdx, rcx
        } else {
            self.code.extend_from_slice(&[0x0f, 0x45, 0xd1]); // cmovne edx, ecx
        }
        self.vector_address_into(R10, rd);
        self.zero_vector();
        if double {
            self.code.extend_from_slice(&[0x49, 0x89, 0x12]); // mov [r10], rdx
        } else {
            self.code.extend_from_slice(&[0x41, 0x89, 0x12]); // mov [r10], edx
        }
    }

    /// `fcmp` / `fcmpe` on `D` registers: `ucomisd`, then the guest's flags.
    ///
    /// The host and the guest disagree about what the comparison flags mean, so
    /// the three host flags are read into a guest `NZCV` byte: `N` is always
    /// zero, `Z` is equality, `C` is "greater than or equal" (and one when the
    /// operands are unordered, which is the architecture's rule), and `V` is
    /// "unordered". The signaling form differs only in whether a quiet NaN
    /// raises the invalid exception, which this emulator does not model, so it
    /// sets the same flags.
    fn lower_fp_compare(&mut self, rn: u8, rm: u8, with_zero: bool) {
        self.vector_address_into(RAX, rn);
        self.code.extend_from_slice(&[0xf2, 0x0f, 0x10, 0x00]); // movsd xmm0, [rax]
        if with_zero {
            self.code.extend_from_slice(&[0x66, 0x0f, 0x57, 0xc9]); // xorpd xmm1, xmm1
        } else {
            self.vector_address_into(RAX, rm);
            self.code.extend_from_slice(&[0xf2, 0x0f, 0x10, 0x08]); // movsd xmm1, [rax]
        }
        self.code.extend_from_slice(&[0x66, 0x0f, 0x2e, 0xc1]); // ucomisd xmm0, xmm1
        self.code.extend_from_slice(&[0x0f, 0x9b, 0xc0]); // setnp al  (ordered)
        self.code.extend_from_slice(&[0x0f, 0x94, 0xc1]); // sete cl   (equal)
        self.code.extend_from_slice(&[0x0f, 0x92, 0xc2]); // setb dl   (below)
        self.code.extend_from_slice(&[0x20, 0xc1]); // and cl, al  (Z)
        self.code.extend_from_slice(&[0x20, 0xc2]); // and dl, al  (below and ordered)
        self.code.extend_from_slice(&[0x80, 0xf2, 0x01]); // xor dl, 1 (C)
        self.code.extend_from_slice(&[0x34, 0x01]); // xor al, 1   (V)
        self.code.extend_from_slice(&[0xc0, 0xe1, 0x02]); // shl cl, 2
        self.code.extend_from_slice(&[0xc0, 0xe2, 0x01]); // shl dl, 1
        self.code.extend_from_slice(&[0x08, 0xd1]); // or cl, dl
        self.code.extend_from_slice(&[0x08, 0xc1]); // or cl, al
        self.code.extend_from_slice(&[0x88, 0xc8]); // mov al, cl
        self.store_byte_frame(NZCV_OFFSET, RAX);
    }

    /// `fneg` and `fabs` at either precision: flip or clear the sign bit.
    ///
    /// The architecture defines both as sign-bit operations, not arithmetic,
    /// so this is the bit the value carries rather than a negation computed on
    /// the number: `-0.0` and a NaN keep their payload. The bit is the top of
    /// the value's own width, bit 31 for an `S` register and bit 63 for a `D`,
    /// and the destination is zeroed above that width.
    fn lower_fp_negate(&mut self, rd: u8, rn: u8, absolute: bool, double: bool) {
        self.vector_address_into(R10, rn);
        if double {
            self.code.extend_from_slice(&[0x49, 0x8b, 0x02]); // mov rax, [r10]
            if absolute {
                self.code.extend_from_slice(&[0x48, 0x0f, 0xba, 0xf0, 0x3f]); // btr rax, 63
            } else {
                self.code.extend_from_slice(&[0x48, 0x0f, 0xba, 0xf8, 0x3f]); // btc rax, 63
            }
        } else {
            self.code.extend_from_slice(&[0x41, 0x8b, 0x02]); // mov eax, [r10]
            if absolute {
                self.code.extend_from_slice(&[0x0f, 0xba, 0xf0, 0x1f]); // btr eax, 31
            } else {
                self.code.extend_from_slice(&[0x0f, 0xba, 0xf8, 0x1f]); // btc eax, 31
            }
        }
        self.vector_address_into(R10, rd);
        self.zero_vector();
        self.store_vector_low(if double { 8 } else { 4 });
    }

    /// `FMOV`: move a value between the floating-point register file and a
    /// general-purpose register, or between two floating-point registers.
    ///
    /// Both write paths start from the destination register. The scalar forms
    /// zero the sixteen bytes and then store the width they move; the element
    /// form stores eight bytes at offset 8 and touches nothing below it,
    /// because the low half of the destination is the half it exists to keep.
    /// The source is read into `RAX` before the destination address is even
    /// computed, so the two fields may name the same register.
    fn lower_fp_move(&mut self, rd: u8, rn: u8, form: arm64::FpMoveForm, width: u8) {
        debug_assert!(matches!(width, 4 | 8), "an S or a D register");
        match form {
            arm64::FpMoveForm::ScalarToScalar => {
                self.vector_address_into(R10, rn);
                self.code.extend_from_slice(&[0x49, 0x8b, 0x02]); // mov rax, [r10]
                self.vector_address_into(R10, rd);
                self.zero_vector();
                self.store_vector_low(width);
            }
            arm64::FpMoveForm::GprToScalar => {
                self.load_operand(RAX, rn);
                self.vector_address_into(R10, rd);
                self.zero_vector();
                self.store_vector_low(width);
            }
            arm64::FpMoveForm::ScalarToGpr => {
                self.vector_address_into(R10, rn);
                if width == 4 {
                    self.code.extend_from_slice(&[0x41, 0x8b, 0x02]); // mov eax, [r10]
                } else {
                    self.code.extend_from_slice(&[0x49, 0x8b, 0x02]); // mov rax, [r10]
                }
                self.store_register_or_discard(rd, RAX);
            }
            arm64::FpMoveForm::ElementToGpr => {
                self.vector_address_into(R10, rn);
                self.code.extend_from_slice(&[0x49, 0x8b, 0x42, 0x08]); // mov rax, [r10+8]
                self.store_register_or_discard(rd, RAX);
            }
            arm64::FpMoveForm::GprToElement => {
                self.load_operand(RAX, rn);
                self.vector_address_into(R10, rd);
                self.code.extend_from_slice(&[0x49, 0x89, 0x42, 0x08]); // mov [r10+8], rax
            }
        }
    }

    /// Zero all sixteen bytes of the vector register `R10` points at.
    fn zero_vector(&mut self) {
        self.code.extend_from_slice(&[0x49, 0xc7, 0x02, 0, 0, 0, 0]); // mov qword [r10], 0
        self.code
            .extend_from_slice(&[0x49, 0xc7, 0x42, 0x08, 0, 0, 0, 0]); // mov qword [r10+8], 0
    }

    /// Store the low `width` bytes of `RAX` into the vector register `R10`
    /// points at, leaving the bytes above them as they are.
    fn store_vector_low(&mut self, width: u8) {
        if width == 4 {
            self.code.extend_from_slice(&[0x41, 0x89, 0x02]); // mov [r10], eax
        } else {
            self.code.extend_from_slice(&[0x49, 0x89, 0x02]); // mov [r10], rax
        }
    }

    fn vector_store(&mut self, index: u8, xmm: u8, q: bool) {
        self.vector_address(index);
        if q {
            self.code.extend_from_slice(&[0xf3, 0x0f, 0x7f]);
        } else {
            self.code.extend_from_slice(&[0x66, 0x0f, 0xd6]);
        }
        self.code.push((xmm & 7) << 3);
    }

    fn lower_vector_three_same(
        &mut self,
        rd: u8,
        rn: u8,
        rm: u8,
        q: bool,
        size: u8,
        op: arm64::VectorOperation,
    ) {
        use arm64::VectorOperation as Op;
        self.vector_load(rn, 0);
        self.vector_load(rm, 1);
        let opcode: &[u8] = match op {
            Op::Eor => &[0x66, 0x0f, 0xef],
            Op::Orr => &[0x66, 0x0f, 0xeb],
            Op::And => &[0x66, 0x0f, 0xdb],
            Op::Add => match size {
                1 => &[0x66, 0x0f, 0xfc],
                2 => &[0x66, 0x0f, 0xfd],
                4 => &[0x66, 0x0f, 0xfe],
                _ => &[0x66, 0x0f, 0xd4],
            },
            Op::Sub => match size {
                1 => &[0x66, 0x0f, 0xf8],
                2 => &[0x66, 0x0f, 0xf9],
                4 => &[0x66, 0x0f, 0xfa],
                _ => &[0x66, 0x0f, 0xfb],
            },
            Op::CompareEqual => match size {
                1 => &[0x66, 0x0f, 0x74],
                2 => &[0x66, 0x0f, 0x75],
                _ => &[0x66, 0x0f, 0x76],
            },
            Op::UnsignedMax => match size {
                1 => &[0x66, 0x0f, 0xde],
                _ => &[],
            },
            Op::UnsignedMin => match size {
                1 => &[0x66, 0x0f, 0xda],
                _ => &[],
            },
            Op::UnsignedSaturatingSub => match size {
                1 => &[0x66, 0x0f, 0xd8],
                _ => &[0x66, 0x0f, 0xd9],
            },
            Op::SignedSaturatingAdd => match size {
                1 => &[0x66, 0x0f, 0xec],
                _ => &[0x66, 0x0f, 0xed],
            },
            Op::UnsignedSaturatingAdd => match size {
                1 => &[0x66, 0x0f, 0xdc],
                _ => &[0x66, 0x0f, 0xdd],
            },
            _ => &[],
        };
        if !opcode.is_empty() {
            self.code.extend_from_slice(opcode);
            self.code.push(0xc1);
        } else if op == Op::CompareGreaterEqualUnsigned && size == 4 {
            // No SSE2 unsigned 32-bit minimum, so the comparison is done lane by
            // lane in scalar registers. For each lane: load the two 32-bit
            // values, `cmp` them unsigned, and turn the borrow into the mask the
            // instruction defines - `sbb edx, edx` gives all ones when `a < b`,
            // and `not` flips it, so the result is 0xffffffff where `a >= b` and
            // zero elsewhere, which is what `CMHS` writes.
            self.vector_address_into(R8, rd);
            self.vector_address_into(R9, rn);
            self.vector_address_into(R10, rm);
            for lane in 0..4u8 {
                let at = lane * 4;
                self.code.extend_from_slice(&[0x41, 0x8b, 0x41, at]); // mov eax, [r9+at]
                self.code.extend_from_slice(&[0x41, 0x8b, 0x4a, at]); // mov ecx, [r10+at]
                self.code.extend_from_slice(&[0x39, 0xc8]); // cmp eax, ecx
                self.code.extend_from_slice(&[0x19, 0xd2]); // sbb edx, edx
                self.code.extend_from_slice(&[0xf7, 0xd2]); // not edx
                self.code.extend_from_slice(&[0x41, 0x89, 0x50, at]); // mov [r8+at], edx
            }
        } else if op == Op::CompareGreaterEqualUnsigned {
            // `a >= b` is `min(a, b) == b`, so it is two SSE2 instructions
            // rather than a compare the host does not have. `xmm0` holds the
            // first source and `xmm1` the second.
            //
            // `xmm2` is the scratch: it takes the min (or max), is compared
            // against the other operand, and the result is moved back into
            // `xmm0` for the store that follows.
            self.code.extend_from_slice(&[0x66, 0x0f, 0x6f, 0xd0]); // movdqa xmm2, xmm0
            self.code.extend_from_slice(&[0x66, 0x0f, 0xda, 0xd1]); // pminub xmm2, xmm1
            self.code.extend_from_slice(&[0x66, 0x0f, 0x74, 0xd1]); // pcmpeqb xmm2, xmm1
            self.code.extend_from_slice(&[0x66, 0x0f, 0x6f, 0xc2]); // movdqa xmm0, xmm2
        } else if op == Op::UnsignedMaxPairwise {
            // Lane by lane rather than with a host pairwise opcode: each of the
            // sixteen output bytes is the larger of two named input bytes, the
            // low eight from the second source's adjacent pairs and the high
            // eight from the first source's, which is the concatenation the
            // manual describes. A host `pmaxub` plus a shuffle would be faster
            // and would have to be argued for lane by lane anyway.
            self.vector_address_into(R8, rm);
            self.vector_address_into(R9, rn);
            self.vector_address_into(R10, rd);
            for lane in 0..16u8 {
                let (base, at) = if lane < 8 {
                    (0x40u8, lane * 2)
                } else {
                    (0x41u8, (lane - 8) * 2)
                };
                // movzx eax, byte [base + at]
                self.code.extend_from_slice(&[0x41, 0x0f, 0xb6, base, at]);
                // movzx edx, byte [base + at + 1]
                self.code
                    .extend_from_slice(&[0x41, 0x0f, 0xb6, base | 0x10, at + 1]);
                // cmp eax, edx; cmovb eax, edx: the larger of the pair, unsigned
                self.code.extend_from_slice(&[0x39, 0xd0]);
                self.code.extend_from_slice(&[0x0f, 0x42, 0xc2]);
                // mov [r10 + lane], al
                self.code.extend_from_slice(&[0x41, 0x88, 0x42, lane]);
            }
        } else if op == Op::Bic {
            // `BIC` is `Vn & ~Vm` per bit. `pandn xmm0, xmm1` computes
            // `~xmm0 & xmm1`, which is the operands the wrong way round, so the
            // second source is moved into the scratch and the first is passed as
            // the source of the `pandn`: `xmm2 = ~Vm & Vn`.
            self.code.extend_from_slice(&[0x66, 0x0f, 0x6f, 0xd1]); // movdqa xmm2, xmm1
            self.code.extend_from_slice(&[0x66, 0x0f, 0xdf, 0xd0]); // pandn xmm2, xmm0
            self.code.extend_from_slice(&[0x66, 0x0f, 0x6f, 0xc2]); // movdqa xmm0, xmm2
        } else if matches!(op, Op::UnsignedMin | Op::UnsignedMax) {
            // `cmovb` takes the second operand when the first is below it, which
            // is the larger of the two - so the minimum is `cmova` and the maximum
            // is `cmovb`. Written the other way round the first time, and the
            // test said so with both operations answering each other's question.
            let select: &[u8] = if op == Op::UnsignedMin {
                &[0x0f, 0x47, 0xc2] // cmova eax, edx
            } else {
                &[0x0f, 0x42, 0xc2] // cmovb eax, edx
            };
            self.vector_address_into(R8, rd);
            self.vector_address_into(R9, rn);
            self.vector_address_into(R10, rm);
            for lane in 0..8u8 {
                let at = lane * 2;
                self.code.extend_from_slice(&[0x41, 0x0f, 0xb7, 0x41, at]); // movzx eax, word [r9+at]
                self.code.extend_from_slice(&[0x41, 0x0f, 0xb7, 0x52, at]); // movzx edx, word [r10+at]
                self.code.extend_from_slice(&[0x39, 0xd0]); // cmp eax, edx
                self.code.extend_from_slice(select);
                self.code.extend_from_slice(&[0x66, 0x41, 0x89, 0x40, at]); // mov [r8+at], ax
            }
        } else if matches!(op, Op::AddPairwise | Op::UnsignedMinPairwise | Op::Orn) {
            // A call rather than emitted lanes: see `vector_pairwise_helper`.
            let kind: u32 = match op {
                Op::AddPairwise => 0,
                Op::UnsignedMinPairwise => 1,
                _ => 2,
            };
            // `ORN` is byte-wide whatever its selector bits say; the other two
            // carry their lane width.
            let width = if op == Op::Orn { 1 } else { size };
            let kind_and_q = kind | if q { 0x80 } else { 0 };
            self.load_frame(RDI, CONTEXT_SLOT);
            self.code.extend_from_slice(&[0x4c, 0x8b, 0x9f]);
            self.code.extend_from_slice(
                &(std::mem::offset_of!(GuestContext, memory) as i32).to_le_bytes(),
            ); // mov r11, [rdi + memory]
            self.code.extend_from_slice(&[0x4d, 0x8b, 0x9b]);
            self.code.extend_from_slice(
                &(std::mem::offset_of!(GuestMemory, vector_pairwise_bridge) as i32).to_le_bytes(),
            ); // mov r11, [r11 + pairwise bridge]
            self.code.extend_from_slice(&[0xbe]);
            self.code.extend_from_slice(&u32::from(rd).to_le_bytes()); // mov esi, rd
            self.code.extend_from_slice(&[0xba]);
            self.code.extend_from_slice(&u32::from(rn).to_le_bytes()); // mov edx, rn
            self.code.extend_from_slice(&[0xb9]);
            self.code.extend_from_slice(&u32::from(rm).to_le_bytes()); // mov ecx, rm
            self.code.extend_from_slice(&[0x41, 0xb8]);
            self.code.extend_from_slice(&u32::from(width).to_le_bytes()); // mov r8d, width
            self.code.extend_from_slice(&[0x41, 0xb9]);
            self.code.extend_from_slice(&kind_and_q.to_le_bytes()); // mov r9d, kind|q
            self.code.extend_from_slice(&[0x41, 0xff, 0xd3]); // call r11
        } else if matches!(op, Op::UnsignedShiftLeft | Op::UnsignedRoundingShiftLeft) {
            // A call rather than sixteen emitted lanes: see
            // `vector_unsigned_shift_helper` for why this one is a helper.
            self.load_frame(RDI, CONTEXT_SLOT);
            self.code.extend_from_slice(&[0x4c, 0x8b, 0x9f]);
            self.code.extend_from_slice(
                &(std::mem::offset_of!(GuestContext, memory) as i32).to_le_bytes(),
            ); // mov r11, [rdi + memory]
            self.code.extend_from_slice(&[0x4d, 0x8b, 0x9b]);
            self.code.extend_from_slice(
                &(std::mem::offset_of!(GuestMemory, vector_shift_bridge) as i32).to_le_bytes(),
            ); // mov r11, [r11 + bridge]
            // `mov r32, imm32` takes four immediate bytes even for a value that
            // fits in one; a single byte here desynchronises the stream and the
            // block runs off into whatever the next bytes decode as.
            self.code.extend_from_slice(&[0xbe]);
            self.code.extend_from_slice(&u32::from(rd).to_le_bytes()); // mov esi, rd
            self.code.extend_from_slice(&[0xba]);
            self.code.extend_from_slice(&u32::from(rn).to_le_bytes()); // mov edx, rn
            self.code.extend_from_slice(&[0xb9]);
            self.code.extend_from_slice(&u32::from(rm).to_le_bytes()); // mov ecx, rm
            self.code.extend_from_slice(&[0x41, 0xb8]);
            self.code.extend_from_slice(&u32::from(size).to_le_bytes()); // mov r8d, size
            self.code.extend_from_slice(&[0x41, 0xb9]);
            let round = u32::from(op == Op::UnsignedRoundingShiftLeft);
            self.code.extend_from_slice(&round.to_le_bytes()); // mov r9d, round
            self.code.extend_from_slice(&[0x41, 0xff, 0xd3]); // call r11
        } else if op == Op::UnsignedHalvingSub {
            // Lane by lane, and deliberately not `psubb` plus a shift: the
            // difference is signed and the shift is arithmetic, so the wrapped
            // byte a plain subtract leaves behind would shift to a large positive
            // number wherever the first source is the smaller one. Both operands
            // are unsigned, so the extension is `movzx`; the difference fits the
            // 32-bit register and `sar` rounds toward negative infinity, which is
            // what the manual's `>>` means here.
            self.vector_address_into(R8, rd);
            self.vector_address_into(R9, rn);
            self.vector_address_into(R10, rm);
            for lane in 0..if size == 1 { 16u8 } else { 8u8 } {
                let at = lane * size;
                if size == 1 {
                    self.code.extend_from_slice(&[0x41, 0x0f, 0xb6, 0x41, at]); // movzx eax, byte [r9+at]
                    self.code.extend_from_slice(&[0x41, 0x0f, 0xb6, 0x52, at]); // movzx edx, byte [r10+at]
                } else {
                    self.code.extend_from_slice(&[0x41, 0x0f, 0xb7, 0x41, at]); // movzx eax, word [r9+at]
                    self.code.extend_from_slice(&[0x41, 0x0f, 0xb7, 0x52, at]); // movzx edx, word [r10+at]
                }
                self.code.extend_from_slice(&[0x29, 0xd0]); // sub eax, edx
                self.code.extend_from_slice(&[0xc1, 0xf8, 0x01]); // sar eax, 1
                if size == 1 {
                    self.code.extend_from_slice(&[0x41, 0x88, 0x40, at]); // mov [r8+at], al
                } else {
                    self.code.extend_from_slice(&[0x66, 0x41, 0x89, 0x40, at]); // mov [r8+at], ax
                }
            }
        } else if op == Op::UnsignedAbsoluteDifference {
            // `max - min` in both directions and an `or`: each saturating
            // subtract zeroes the lanes where the second operand is larger, so
            // one of the two carries the difference and the other carries zero.
            self.code.extend_from_slice(&[0x66, 0x0f, 0x6f, 0xd0]); // movdqa xmm2, xmm0
            self.code.extend_from_slice(&[0x66, 0x0f, 0x6f, 0xd9]); // movdqa xmm3, xmm1
            let sub: &[u8] = if size == 1 {
                &[0x66, 0x0f, 0xd8] // psubusb
            } else {
                &[0x66, 0x0f, 0xd9] // psubusw
            };
            self.code.extend_from_slice(sub);
            self.code.push(0xd1); // psubus xmm2, xmm1
            self.code.extend_from_slice(sub);
            self.code.push(0xd8); // psubus xmm3, xmm0
            self.code.extend_from_slice(&[0x66, 0x0f, 0xeb, 0xd3]); // por xmm2, xmm3
            self.code.extend_from_slice(&[0x66, 0x0f, 0x6f, 0xc2]); // movdqa xmm0, xmm2
        } else if op == Op::Bit {
            // `BIT` is the one three-same operation whose destination is also an
            // operand, so it is not one host opcode. With `xmm0` = Vn and
            // `xmm1` = Vm: `xmm2` = Vd, `xmm3` = Vm; then
            //   xmm0 = Vn & Vm           (pand)
            //   xmm3 = ~Vm & Vd          (pandn)
            //   xmm0 = xmm0 | xmm3       (por)
            // which is the manual's `(Vd & ~Vm) | (Vn & Vm)` per bit.
            self.vector_load(rd, 2);
            self.code.extend_from_slice(&[0x66, 0x0f, 0x6f, 0xd9]); // movdqa xmm3, xmm1
            self.code.extend_from_slice(&[0x66, 0x0f, 0xdb, 0xc1]); // pand xmm0, xmm1
            self.code.extend_from_slice(&[0x66, 0x0f, 0xdf, 0xda]); // pandn xmm3, xmm2
            self.code.extend_from_slice(&[0x66, 0x0f, 0xeb, 0xc3]); // por xmm0, xmm3
        }
        // The pairwise path wrote its lanes straight into the destination, so
        // storing `xmm0` afterwards would overwrite all sixteen with the first
        // source - which is what the first version of this did, and the test
        // read as the source unchanged rather than as a wrong maximum. The
        // 32-bit compare writes its lanes the same way, for the same reason.
        let wrote_lanes_directly = op == Op::UnsignedMaxPairwise
            || (op == Op::CompareGreaterEqualUnsigned && size == 4)
            || (matches!(op, Op::UnsignedMin | Op::UnsignedMax) && size == 2)
            || matches!(
                op,
                Op::UnsignedHalvingSub | Op::UnsignedShiftLeft | Op::UnsignedRoundingShiftLeft
            );
        if !wrote_lanes_directly {
            self.vector_store(rd, 0, q);
        }
    }

    fn lower_indexed_memory(
        &mut self,
        rt: u8,
        rn: u8,
        offset: i64,
        load: bool,
        mode: arm64::AddressMode,
        access: MemoryAccess,
    ) {
        let MemoryAccess { width, signed } = access;
        let base_disp = if rn == 31 {
            SP_OFFSET
        } else {
            register_offset(rn as usize)
        };
        self.load_frame(R11, base_disp);
        if offset != 0 {
            self.add_immediate(R11, offset as i32);
        }
        self.store_frame(TEMP_SLOT, R11);
        if mode == arm64::AddressMode::PreIndex {
            self.store_stack_or_register(rn, R11);
        }
        if mode == arm64::AddressMode::PostIndex {
            self.load_frame(R11, base_disp);
        }
        self.store_frame(HELPER_ADDRESS_SLOT, R11);
        self.record_access_pc();

        if !load {
            if rt == 31 {
                self.code.extend_from_slice(&[0x31, 0xc0]); // xor eax, eax
            } else {
                self.load_frame(RAX, register_offset(rt as usize));
            }
            self.store_frame(HELPER_VALUE_SLOT, RAX);
        }

        self.call_memory_helper(load, u64::from(width));

        if load && signed {
            // The helper returns the bytes zero-extended in RAX; the signed
            // forms put the sign of the loaded width into the whole register.
            let bits = u32::from(width) * 8;
            if bits < 64 {
                self.shift_immediate(RAX, arm64::Shift::Lsl, (64 - bits) as u8);
                self.shift_immediate(RAX, arm64::Shift::Asr, (64 - bits) as u8);
            }
        }

        if load && rt != 31 {
            self.store_register_or_discard(rt, RAX);
        }
        if mode == arm64::AddressMode::PostIndex {
            self.load_frame(R11, TEMP_SLOT);
            self.store_stack_or_register(rn, R11);
        }
    }

    fn call_memory_helper(&mut self, load: bool, width: u64) {
        self.load_frame(RAX, CONTEXT_SLOT);
        self.mem_op(
            0x8b,
            R11,
            RAX,
            std::mem::offset_of!(GuestContext, memory) as i32,
        );
        self.store_frame(HELPER_MEMORY_SLOT, R11);
        // Load the process-local helper pointer from the live guest sandbox
        // instead of embedding a host address in the translated block. This
        // keeps cached blocks valid across processes with different ASLR
        // layouts.
        let helper_offset = match (load, width) {
            (true, 1) => std::mem::offset_of!(GuestMemory, read_memory_bridge8),
            (true, 2) => std::mem::offset_of!(GuestMemory, read_memory_bridge16),
            (true, 4) => std::mem::offset_of!(GuestMemory, read_memory_bridge32),
            (true, _) => std::mem::offset_of!(GuestMemory, read_memory_bridge),
            (false, 1) => std::mem::offset_of!(GuestMemory, write_memory_bridge8),
            (false, 2) => std::mem::offset_of!(GuestMemory, write_memory_bridge16),
            (false, 4) => std::mem::offset_of!(GuestMemory, write_memory_bridge32),
            (false, _) => std::mem::offset_of!(GuestMemory, write_memory_bridge),
        };
        self.mem_op(0x8b, R11, R11, helper_offset as i32);
        self.code.extend_from_slice(&[0x41, 0xff, 0xd3]); // call r11
        self.leave_on_fault();
    }

    /// Leave the block at once if the last helper reported a fault, so that no
    /// later guest instruction runs. Preserves `rax`, which holds a loaded
    /// value on the success path.
    fn leave_on_fault(&mut self) {
        self.load_frame(R11, CONTEXT_SLOT);
        // cmp qword [r11 + fault], 0
        self.code.extend_from_slice(&[0x49, 0x83, 0xbb]);
        let fault = std::mem::offset_of!(GuestContext, fault) as i32;
        self.code.extend_from_slice(&fault.to_le_bytes());
        self.code.push(0);
        self.code.extend_from_slice(&[0x0f, 0x84, 0, 0, 0, 0]); // je past the exit
        let exit_start = self.code.len();
        self.leave();
        let skip = (self.code.len() - exit_start) as i32;
        self.code[exit_start - 4..exit_start].copy_from_slice(&skip.to_le_bytes());
    }

    fn lower_load_store_pair(&mut self, access: PairAccess) {
        let PairAccess {
            rt,
            rt2,
            rn,
            offset,
            load,
            mode,
            width,
            signed,
        } = access;
        let base_disp = if rn == 31 {
            SP_OFFSET
        } else {
            register_offset(rn as usize)
        };
        self.load_frame(R11, base_disp);
        if offset != 0 {
            self.add_immediate(R11, offset as i32);
        }
        self.store_frame(TEMP_SLOT, R11);
        if mode == arm64::AddressMode::PreIndex {
            self.store_stack_or_register(rn, R11);
        }
        if mode == arm64::AddressMode::PostIndex {
            self.load_frame(R11, base_disp);
        }
        self.store_frame(HELPER_ADDRESS_SLOT, R11);
        self.record_access_pc();
        self.add_immediate(R11, i32::from(width));
        self.store_frame(TEMP2_SLOT, R11);

        self.lower_pair_access(load, rt, width, signed);
        self.load_frame(R11, TEMP2_SLOT);
        self.store_frame(HELPER_ADDRESS_SLOT, R11);
        self.record_access_pc();
        self.lower_pair_access(load, rt2, width, signed);

        if mode == arm64::AddressMode::PostIndex {
            self.load_frame(R11, TEMP_SLOT);
            self.store_stack_or_register(rn, R11);
        }
        if rn == 31 {
            // Every prologue and epilogue in the image is a pair access that
            // writes back to SP. The record goes here, after both accesses and
            // the writeback, so nothing the lowering still needs is live.
            self.record_stack_pointer();
        }
    }

    /// One half of a pair access at the pair's own width. A 32-bit load is
    /// zero-extended into the 64-bit guest register, which is what every
    /// 32-bit load does and what the width-specific helper already produces;
    /// a 32-bit store writes the register's low four bytes.
    fn lower_pair_access(&mut self, load: bool, rt: u8, width: u8, signed: bool) {
        if load {
            self.call_memory_helper(true, u64::from(width));
            if signed {
                // The helper zero-extends into RAX, so the sign goes back on from
                // the loaded word's own top bit: `LDPSW` loads four bytes and the
                // answer is 64 bits wide, so the extension is always `movsxd`.
                self.code.extend_from_slice(&[0x48, 0x63, 0xc0]);
            }
            if rt != 31 {
                self.store_register_or_discard(rt, RAX);
            }
        } else {
            if rt == 31 {
                self.mov_imm64(RAX, 0);
            } else {
                self.load_frame(RAX, register_offset(rt as usize));
            }
            self.store_frame(HELPER_VALUE_SLOT, RAX);
            self.call_memory_helper(false, u64::from(width));
        }
    }

    /// Record this instruction's write to the guest's stack pointer.
    ///
    /// The guest moves SP only by writing its frame slot, so these are the only
    /// instructions worth recording, and an instruction that does not touch SP
    /// emits nothing. The call is placed at the end of the instruction's own
    /// lowering, where the lowering holds nothing in a host register that the
    /// call could clobber.
    fn record_stack_pointer(&mut self) {
        self.record_register_slot(SP_OFFSET, "record_sp_write_bridge");
    }

    /// Record the value in `slot` for the ring named by `bridge`.
    fn record_register_slot(&mut self, slot: usize, bridge: &str) {
        // The call goes through the host ABI, so every register it can clobber
        // that the lowering may still hold is saved first. The stub preserves
        // RCX and RDX itself; RAX, R10 and R11 are saved here.
        self.store_frame(HELPER_WIDTH_SLOT, RAX);
        self.store_frame(TEMP2_SLOT, R10);
        self.store_frame(SCRATCH_SLOT + 8, R11);
        self.load_frame(RAX, slot);
        self.store_frame(HELPER_VALUE_SLOT, RAX);
        self.guest_address(R11, self.current_pc);
        self.store_frame(HELPER_ADDRESS_SLOT, R11);
        self.record_access_pc();
        self.load_frame(RAX, CONTEXT_SLOT);
        self.mem_op(
            0x8b,
            R11,
            RAX,
            std::mem::offset_of!(GuestContext, memory) as i32,
        );
        self.store_frame(HELPER_MEMORY_SLOT, R11);
        let bridge_offset = if bridge == "record_sp_write_bridge" {
            std::mem::offset_of!(GuestMemory, record_sp_write_bridge)
        } else {
            std::mem::offset_of!(GuestMemory, record_register_write_bridge)
        };
        self.mem_op(0x8b, R11, R11, bridge_offset as i32);
        self.code.extend_from_slice(&[0x41, 0xff, 0xd3]); // call r11
        self.load_frame(R11, SCRATCH_SLOT + 8);
        self.load_frame(R10, TEMP2_SLOT);
        self.load_frame(RAX, HELPER_WIDTH_SLOT);
    }

    /// Store to a decoded destination register, or discard the value when the
    /// field is 31.
    ///
    /// 31 is the zero register in every form that reaches this helper, and
    /// `register_offset(31)` is the frame's stack pointer slot: a `mov xzr, #73`
    /// would otherwise write 73 into the guest's SP.
    /// Load a decoded operand register, where 31 is the zero register.
    ///
    /// `register_offset(31)` is the frame's stack-pointer slot and the
    /// assertion there is a real one, so a data-processing instruction whose
    /// operand field is 31 - `add x0, xzr, x1`, `orr x2, x3, xzr` - has to say
    /// what 31 means before it reaches it. In these forms it means zero, and a
    /// zero operand is a constant, not a slot.
    fn load_operand(&mut self, destination: u8, index: u8) {
        if index == 31 {
            self.mov_imm64(destination, 0);
        } else {
            self.load_frame(destination, register_offset(index as usize));
        }
    }

    /// The same for a 32-bit operand, where the zero is written as a 32-bit
    /// immediate so the upper half of the host register is cleared too.
    fn load_operand32(&mut self, destination: u8, index: u8) {
        if index == 31 {
            self.mov_imm32(destination, 0);
        } else {
            self.load_frame32(destination, register_offset(index as usize));
        }
    }

    /// Apply an ALU operation whose second operand is a register, or zero.
    fn alu_operand(&mut self, opcode: u8, destination: u8, index: u8) {
        if index == 31 {
            self.alu_immediate(opcode, destination, 0);
        } else {
            self.alu_frame(opcode, destination, register_offset(index as usize));
        }
    }

    fn store_register_or_discard(&mut self, index: u8, source: u8) {
        if index != 31 {
            self.store_frame(register_offset(index as usize), source);
        }
    }

    fn store_stack_or_register(&mut self, register: u8, source: u8) {
        let disp = if register == 31 {
            SP_OFFSET
        } else {
            register_offset(register as usize)
        };
        // A writeback that moves SP (`stp x29, x30, [sp, #-16]!`) is not
        // recorded yet: the lowering still holds the address and the value in
        // registers at this point, and the record call would need four more
        // frame slots to preserve them. The forms that move SP by an immediate
        // - the prologue's `sub sp, sp, #N` and its matching `add` - are
        // recorded, and those are what the census's frame arithmetic uses.
        self.store_frame(disp, source);
    }

    fn lower_logical(&mut self, opcode: u8, rd: u8, rn: u8, rm: u8, source: SecondSource) {
        if rn == 31 {
            self.code.extend_from_slice(&[0x31, 0xc0]); // xor eax, eax
        } else {
            self.load_operand(RAX, rn);
        }
        self.load_operand(R11, rm);
        self.shift_immediate(R11, source.shift, source.amount);
        if source.invert {
            // `BIC`, `ORN` and `EON` invert the second source after its shift,
            // which is the whole difference between the two halves of the group.
            self.code.extend_from_slice(&[0x49, 0xf7, 0xd3]); // not r11
        }
        self.alu_register(opcode, RAX, R11);
        self.store_register_or_discard(rd, RAX);
    }

    /// 32-bit register operand form: both sources read as `W` registers,
    /// register 31 reads as zero, and the result lands zero-extended.
    fn lower_register32(&mut self, opcode: u8, rd: u8, rn: u8, rm: u8, source: SecondSource) {
        if rn == 31 {
            self.mov_imm32(RAX, 0);
        } else {
            self.load_operand32(RAX, rn);
        }
        if rm == 31 {
            self.mov_imm32(R11, 0);
        } else {
            self.load_operand32(R11, rm);
        }
        self.shift_immediate32(R11, source.shift, source.amount);
        if source.invert {
            self.code.extend_from_slice(&[0x41, 0xf7, 0xd3]); // not r11d
        }
        self.alu_register32(opcode, RAX, R11);
        if rd != 31 {
            self.store_register_or_discard(rd, RAX);
        }
    }

    /// `ANDS`/`BICS` against a shifted register, and the `TST`/`BICS`-twin
    /// forms that discard the destination.
    ///
    /// The flags are the point of the form, and the carry is the part that goes
    /// wrong quietly: `LSL #n` carries out bit `bits - n`, and `LSR #n`, `ASR #n`
    /// and `ROR #n` carry out bit `n - 1` - the last bit shifted out, which is
    /// what Arm's `ASR_C` returns as `extended_x<shift-1>`. A shift of zero
    /// leaves the carry unchanged rather than clearing it. The host's own shift
    /// instructions leave exactly that bit in CF, so the carry is taken from
    /// there for every kind; a shift of zero emits no host shift at all, so the
    /// carry comes from the flags the block already holds. `ASR` used to take the
    /// sign bit instead, on the reading that an arithmetic shift carries out its
    /// sign; the every-body comparison found that on `ands wzr, w1, w5, asr #1`
    /// in `busybox stat /`, where this and the reference interpreter disagreed
    /// and both were wrong in the same direction.
    fn lower_ands_shifted(&mut self, rd: u8, rn: u8, rm: u8, source: SecondSource, wide: bool) {
        let SecondSource {
            shift,
            amount,
            invert,
        } = source;
        if wide {
            self.load_operand(RAX, rn);
            self.load_operand(R11, rm);
            self.shift_immediate(R11, shift, amount);
        } else {
            self.load_operand32(RAX, rn);
            self.load_operand32(R11, rm);
            self.shift_immediate32(R11, shift, amount);
        }
        // The carry is taken here, immediately after the shift: every later
        // instruction in this lowering that touches a byte or shifts would
        // overwrite CF, and CF is the only place the shifter's carry-out lives.
        if amount == 0 {
            // C unchanged: keep the bit the flags already hold.
            self.code.extend_from_slice(&[0x0f, 0xb6, 0x94, 0x24]); // movzx edx, byte [rsp+disp32]
            self.code
                .extend_from_slice(&(NZCV_OFFSET as u32).to_le_bytes());
            self.code.extend_from_slice(&[0x83, 0xe2, 0x02]); // and edx, 2
        } else {
            // Every kind of shift, arithmetic included: the host's shift leaves the last
            // bit shifted out in CF, which is the bit Arm's `ASR_C` names as
            // `extended_x<shift-1>`. The arithmetic form used to take the sign bit instead
            // and that was wrong for every amount but one.
            self.code.extend_from_slice(&[0x0f, 0x92, 0xc2]); // setc dl
            self.code.extend_from_slice(&[0x0f, 0xb6, 0xd2]); // movzx edx, dl
            self.code.extend_from_slice(&[0xc1, 0xe2, 0x01]); // shl edx, 1
        }
        if invert {
            if wide {
                self.code.extend_from_slice(&[0x49, 0xf7, 0xd3]); // not r11
            } else {
                self.code.extend_from_slice(&[0x41, 0xf7, 0xd3]); // not r11d
            }
        }
        if wide {
            self.code.extend_from_slice(&[0x4c, 0x21, 0xd8]); // and rax, r11
        } else {
            self.code.extend_from_slice(&[0x44, 0x21, 0xd8]); // and eax, r11d
        }
        self.store_register_or_discard(rd, RAX);
        // N and Z come from the result the same way every other flag-setting
        // logical form in this engine reads them: a `test` of the destination
        // width, then the host's own SF and ZF. The narrow `test eax, eax` is
        // what makes N the result's bit 31 rather than bit 7.
        if wide {
            self.code.extend_from_slice(&[0x48, 0x85, 0xc0]); // test rax, rax
        } else {
            self.code.extend_from_slice(&[0x85, 0xc0]); // test eax, eax
        }
        self.code.extend_from_slice(&[0x0f, 0x98, 0xc0]); // sets al
        self.code.extend_from_slice(&[0x0f, 0x94, 0xc1]); // setz cl
        self.code.extend_from_slice(&[0xc0, 0xe0, 0x03]); // shl al, 3
        self.code.extend_from_slice(&[0xc0, 0xe1, 0x02]); // shl cl, 2
        self.code.extend_from_slice(&[0x08, 0xc8]); // or al, cl
        self.code.extend_from_slice(&[0x08, 0xd0]); // or al, dl
        self.store_byte_frame(NZCV_OFFSET, RAX);
    }

    /// Logical immediate: one expanded mask, applied to `X` or `W` operands.
    /// The mask is materialised in `r11` because x86 has no wide immediate
    /// form for `and`/`or`/`xor`, and a 32-bit operation zero-extends the
    /// result before it is stored back into the guest register file.
    /// `ANDS` against a bitmask immediate, and its alias `TST`.
    ///
    /// Unlike the AND/ORR/EOR immediates this never names SP: in both widths a
    /// field of 31 is the zero register, so the operands are read with zero
    /// semantics and the destination is discarded. The flags are the point of
    /// the form - N and Z from the result, C and V cleared.
    fn lower_ands_immediate(&mut self, rd: u8, rn: u8, immediate: u64, wide: bool) {
        if wide {
            self.load_operand(RAX, rn);
            self.mov_imm64(R11, immediate);
            self.alu_register(0x23, RAX, R11); // and
            self.store_register_or_discard(rd, RAX);
        } else {
            self.load_operand32(RAX, rn);
            self.mov_imm32(R11, immediate as u32);
            self.alu_register32(0x23, RAX, R11);
            self.store_register_or_discard(rd, RAX);
        }
        self.materialize_nzcv_logic();
    }

    /// Pack N and Z from the host flags a logical operation left behind, with
    /// C and V clear: `ANDS` is the only logical form that writes flags and it
    /// clears both of those.
    fn materialize_nzcv_logic(&mut self) {
        self.code.extend_from_slice(&[0x0f, 0x98, 0xc0]); // sets al (N)
        self.code.extend_from_slice(&[0x0f, 0x94, 0xc1]); // setz cl (Z)
        self.code.extend_from_slice(&[0xc0, 0xe0, 0x03]); // shl al, 3
        self.code.extend_from_slice(&[0xc0, 0xe1, 0x02]); // shl cl, 2
        self.code.extend_from_slice(&[0x08, 0xc8]); // or al, cl
        self.store_byte_frame(NZCV_OFFSET, RAX);
    }

    fn lower_logical_immediate(
        &mut self,
        opcode: u8,
        rd: u8,
        rn: u8,
        immediate: u64,
        wide: bool,
        stack_pointer: (bool, bool),
    ) {
        // `stack_pointer` says whether the source and the destination name the
        // stack pointer when the field is 31. It used to say so for both, in every
        // family, which made every `mov xD, #imm` - encoded as
        // `orr xD, xzr, #imm` - answer `sp | immediate`. That is why libc's
        // `sigfillset` stored a sigset with the stack address or'd into the mask
        // and `pthread_attr_setstacksize` compared every size against
        // `sp | 0x1ffff` and rejected them all.
        if wide {
            if rn == 31 && !stack_pointer.0 {
                self.mov_imm64(RAX, 0);
            } else if rn == 31 {
                self.load_frame(RAX, SP_OFFSET);
            } else {
                self.load_guest_value(rn);
            }
            self.mov_imm64(R11, immediate);
            self.alu_register(opcode, RAX, R11);
        } else {
            if rn == 31 && !stack_pointer.0 {
                self.mov_imm32(RAX, 0);
            } else if rn == 31 {
                self.load_frame(RAX, SP_OFFSET);
            } else {
                self.load_operand32(RAX, rn);
            }
            self.mov_imm32(R11, immediate as u32);
            self.alu_register32(opcode, RAX, R11);
        }
        if rd == 31 && stack_pointer.1 {
            self.store_frame(SP_OFFSET, RAX);
        } else {
            self.store_register_or_discard(rd, RAX);
        }
    }

    /// `CSEL` and friends: evaluate the condition into `rax`, build the true
    /// side in `rcx` and the false side in `rdx`, then pick with `cmovne`.
    fn lower_conditional_select(
        &mut self,
        rd: u8,
        rn: u8,
        rm: u8,
        condition: arm64::Condition,
        op: arm64::SelectOp,
        wide: bool,
    ) {
        self.emit_condition(condition);
        self.load_select_source(RCX, rn, wide);
        self.load_select_source(RDX, rm, wide);
        match op {
            arm64::SelectOp::Csel => {}
            arm64::SelectOp::Csinc => {
                if wide {
                    self.alu_immediate(0x00, RDX, 1);
                } else {
                    self.alu_immediate32(0x00, RDX, 1);
                }
            }
            arm64::SelectOp::Csinv => self.not_register(RDX, wide),
            arm64::SelectOp::Csneg => self.neg_register(RDX, wide),
        }
        self.test_register(RAX, RAX);
        let __before = self.code.len();
        self.cmovne(RDX, RCX);
        if rd != 31 {
            self.store_register_or_discard(rd, RDX);
        }
    }

    /// Load a select operand, treating register 31 as the zero register and
    /// zero-extending the 32-bit form.
    fn load_select_source(&mut self, host: u8, guest: u8, wide: bool) {
        if guest == 31 {
            if wide {
                self.mov_imm64(host, 0);
            } else {
                self.mov_imm32(host, 0);
            }
        } else if wide {
            self.load_frame(host, register_offset(guest as usize));
        } else {
            self.load_frame32(host, register_offset(guest as usize));
        }
    }

    fn load_guest_value(&mut self, register: u8) {
        if register == 31 {
            self.mov_imm64(RAX, 0);
        } else {
            self.load_frame(RAX, register_offset(register as usize));
        }
    }

    /// After `cmp left, right`, host `SF`, `ZF`, `OF`, `CF` already match
    /// guest `N`, `Z`, `V`, and `!C`. Pack that into the dedicated frame byte.
    fn materialize_nzcv(&mut self) {
        self.code.extend_from_slice(&[0x0f, 0x98, 0xc0]); // sets al (N)
        self.code.extend_from_slice(&[0x0f, 0x94, 0xc1]); // setz cl (Z)
        self.code.extend_from_slice(&[0x0f, 0x93, 0xc2]); // setae dl (C)
        self.code.extend_from_slice(&[0x41, 0x0f, 0x90, 0xc3]); // seto r11b (V)
        self.code.extend_from_slice(&[0xc0, 0xe0, 0x03]); // shl al, 3
        self.code.extend_from_slice(&[0xc0, 0xe1, 0x02]); // shl cl, 2
        self.code.extend_from_slice(&[0xc0, 0xe2, 0x01]); // shl dl, 1
        self.code.extend_from_slice(&[0x08, 0xc8]); // or al, cl
        self.code.extend_from_slice(&[0x08, 0xd0]); // or al, dl
        self.code.extend_from_slice(&[0x44, 0x08, 0xd8]); // or al, r11b
        self.store_byte_frame(NZCV_OFFSET, RAX);
    }

    /// Like [`Self::materialize_nzcv`], but for addition: after `add` the host
    /// carry flag is the guest carry itself, while the subtraction form has to
    /// read it inverted (guest `C` is "no borrow").
    fn materialize_nzcv_add(&mut self) {
        self.pack_nzcv_add();
        self.store_byte_frame(NZCV_OFFSET, RAX);
    }

    /// The packing half of [`Self::materialize_nzcv_add`], leaving the byte in
    /// `al` so a caller with more than one path can store it once.
    fn pack_nzcv_add(&mut self) {
        self.code.extend_from_slice(&[0x0f, 0x98, 0xc0]); // sets al (N)
        self.code.extend_from_slice(&[0x0f, 0x94, 0xc1]); // setz cl (Z)
        self.code.extend_from_slice(&[0x0f, 0x92, 0xc2]); // setb dl (C)
        self.code.extend_from_slice(&[0x41, 0x0f, 0x90, 0xc3]); // seto r11b (V)
        self.code.extend_from_slice(&[0xc0, 0xe0, 0x03]); // shl al, 3
        self.code.extend_from_slice(&[0xc0, 0xe1, 0x02]); // shl cl, 2
        self.code.extend_from_slice(&[0xc0, 0xe2, 0x01]); // shl dl, 1
        self.code.extend_from_slice(&[0x08, 0xc8]); // or al, cl
        self.code.extend_from_slice(&[0x08, 0xd0]); // or al, dl
        self.code.extend_from_slice(&[0x44, 0x08, 0xd8]); // or al, r11b
    }

    /// The packing half of [`Self::materialize_nzcv`]: the flags a subtract
    /// leaves, with guest `C` read from the host carry clear.
    fn pack_nzcv_sub(&mut self) {
        self.code.extend_from_slice(&[0x0f, 0x98, 0xc0]); // sets al (N)
        self.code.extend_from_slice(&[0x0f, 0x94, 0xc1]); // setz cl (Z)
        self.code.extend_from_slice(&[0x0f, 0x93, 0xc2]); // setae dl (C)
        self.code.extend_from_slice(&[0x41, 0x0f, 0x90, 0xc3]); // seto r11b (V)
        self.code.extend_from_slice(&[0xc0, 0xe0, 0x03]); // shl al, 3
        self.code.extend_from_slice(&[0xc0, 0xe1, 0x02]); // shl cl, 2
        self.code.extend_from_slice(&[0xc0, 0xe2, 0x01]); // shl dl, 1
        self.code.extend_from_slice(&[0x08, 0xc8]); // or al, cl
        self.code.extend_from_slice(&[0x08, 0xd0]); // or al, dl
        self.code.extend_from_slice(&[0x44, 0x08, 0xd8]); // or al, r11b
    }

    /// Evaluate one guest condition from the NZCV byte into `rax` (0 or 1).
    fn emit_condition(&mut self, condition: arm64::Condition) {
        self.load_byte_frame_zero(RAX, NZCV_OFFSET);
        match condition {
            // C set and Z clear.
            arm64::Condition::Hi => {
                self.mov_register(R11, RAX);
                self.shift_immediate(R11, arm64::Shift::Lsr, 2);
                self.and_immediate(R11, 1);
                self.xor_immediate(R11, 1);
                self.shift_immediate(RAX, arm64::Shift::Lsr, 1);
                self.and_immediate(RAX, 1);
                self.alu_register(0x23, RAX, R11);
            }
            // C clear or Z set.
            arm64::Condition::Ls => {
                self.mov_register(R11, RAX);
                self.shift_immediate(R11, arm64::Shift::Lsr, 2);
                self.and_immediate(R11, 1);
                self.shift_immediate(RAX, arm64::Shift::Lsr, 1);
                self.and_immediate(RAX, 1);
                self.xor_immediate(RAX, 1);
                self.alu_register(0x0b, RAX, R11);
            }
            // N set.
            arm64::Condition::Mi => {
                self.shift_immediate(RAX, arm64::Shift::Lsr, 3);
                self.and_immediate(RAX, 1);
            }
            // N clear.
            arm64::Condition::Pl => {
                self.shift_immediate(RAX, arm64::Shift::Lsr, 3);
                self.and_immediate(RAX, 1);
                self.xor_immediate(RAX, 1);
            }
            // V set.
            arm64::Condition::Vs => {
                self.and_immediate(RAX, 1);
            }
            // V clear.
            arm64::Condition::Vc => {
                self.and_immediate(RAX, 1);
                self.xor_immediate(RAX, 1);
            }
            // Always taken.
            arm64::Condition::Al => {
                self.mov_imm64(RAX, 1);
            }
            arm64::Condition::Eq => {
                self.shift_immediate(RAX, arm64::Shift::Lsr, 2);
                self.and_immediate(RAX, 1);
            }
            arm64::Condition::Ne => {
                self.shift_immediate(RAX, arm64::Shift::Lsr, 2);
                self.and_immediate(RAX, 1);
                self.xor_immediate(RAX, 1);
            }
            arm64::Condition::Cs => {
                self.shift_immediate(RAX, arm64::Shift::Lsr, 1);
                self.and_immediate(RAX, 1);
            }
            arm64::Condition::Cc => {
                self.shift_immediate(RAX, arm64::Shift::Lsr, 1);
                self.and_immediate(RAX, 1);
                self.xor_immediate(RAX, 1);
            }
            arm64::Condition::Lt => {
                self.compute_n_xor_v();
                self.mov_register(RAX, R11);
            }
            arm64::Condition::Ge => {
                self.compute_n_xor_v();
                self.mov_register(RAX, R11);
                self.xor_immediate(RAX, 1);
            }
            arm64::Condition::Gt | arm64::Condition::Le => {
                // R11 = N ^ V, RAX = Z, then combine.
                self.mov_register(R11, RAX);
                self.shift_immediate(R11, arm64::Shift::Lsr, 3);
                self.alu_register(0x33, R11, RAX);
                self.and_immediate(R11, 1);
                self.shift_immediate(RAX, arm64::Shift::Lsr, 2);
                self.and_immediate(RAX, 1);
                self.alu_register(0x0b, RAX, R11);
                self.and_immediate(RAX, 1);
                if condition == arm64::Condition::Gt {
                    self.xor_immediate(RAX, 1);
                }
            }
        }
    }

    /// Compute `N != V` (i.e. `LT`) into `r11` from the NZCV byte in `rax`.
    fn compute_n_xor_v(&mut self) {
        self.mov_register(R11, RAX);
        self.shift_immediate(R11, arm64::Shift::Lsr, 3);
        self.alu_register(0x33, R11, RAX);
        self.and_immediate(R11, 1);
    }

    fn emit_return_dispatch(&mut self, labels: &[usize], fixups: &mut Vec<Fixup>) {
        self.load_frame(RAX, register_offset(30));
        // `HOST_FRAME` is `u64::MAX`, which is the sign-extended imm32 -1.
        self.cmp_immediate(RAX, -1);
        // `X30 == HOST_FRAME` is the root's own return address, and the one
        // hand-back that is not an address the chain could continue at. It says
        // so explicitly as well as by the value, because a `br` or `blr` can
        // name the same address: the dispatcher needs the statement, not the
        // number. A return to any other address, zero included, is a return the
        // entry rule decides - and zero is not a body, so it faults.
        let not_root = self.jcc_rel32(0x5); // jne the ordinary dispatch
        // R11 rather than RAX, because RAX holds the return address every path
        // below hands back and this must not be the reason it is reloaded.
        self.mov_imm64(R11, 1);
        self.store_frame(RETURN_SLOT, R11);
        let not_root_site = self.code.len();
        self.patch_rel32(not_root, not_root_site);
        for (index, &label) in labels.iter().enumerate().skip(1) {
            if label == usize::MAX {
                continue;
            }
            self.cmp_immediate(RAX, (index * 4) as i32);
            let rel32 = self.jcc_rel32(0x4); // je translated instruction
            fixups.push(Fixup {
                rel32_offset: rel32,
                target: FixupTarget::Instruction(index * 4),
            });
        }
        // A return to an address this body does not contain is the caller's
        // continuation: hand it to the dispatcher, which refuses it unless the
        // map holds a body there. Before the dispatcher loop this was the
        // branch-target fault, which is why a callee reached through a GOT slot
        // could not return.
        self.load_frame(RAX, register_offset(30));
        self.store_frame(NEXT_SLOT, RAX);
        self.leave();
    }

    /// Dispatch a return inside a translation unit.
    ///
    /// `X30 == HOST_FRAME` is the outermost return: leave to the host. An `X30`
    /// that names the instruction after any call in the unit jumps there,
    /// whichever body it belongs to. Anything else falls through into the
    /// branch-target fault below, which is the same refusal the single-body
    /// dispatch gives.
    fn emit_unit_return_dispatch(
        &mut self,
        return_targets: &[(u64, FixupTarget)],
        fixups: &mut Vec<Fixup>,
    ) {
        self.load_frame(RAX, register_offset(30));
        // `HOST_FRAME` is `u64::MAX`, which is the sign-extended imm32 -1.
        self.cmp_immediate(RAX, -1);
        // The root's own return, marked as a return before it leaves: see
        // `emit_return_dispatch`. A unit ends its chain the same way a single
        // body does, so the dispatcher needs the same statement here.
        let not_root = self.jcc_rel32(0x5); // jne the ordinary dispatch
        // R11, so RAX keeps the return address the hand-back below stores.
        self.mov_imm64(R11, 1);
        self.store_frame(RETURN_SLOT, R11);
        // Where the root's return goes depends on whether a dispatcher will read
        // the hand-back: with one it stores X30 like any other hand-back, and
        // without one it leaves to the host here, since a static unit has no
        // `next` to hand anywhere.
        let root_jump = self.jmp_rel32();
        let not_root_site = self.code.len();
        self.patch_rel32(not_root, not_root_site);
        for &(address, target) in return_targets {
            self.guest_address(R11, address);
            self.alu_register(0x3b, RAX, R11); // cmp rax, r11
            let rel32 = self.jcc_rel32(0x4); // je translated instruction
            fixups.push(Fixup {
                rel32_offset: rel32,
                target,
            });
        }
        // A return to an address this unit does not contain. With a runtime the
        // chain's dispatcher owns that address: it is the caller's continuation,
        // in a body this translation has never seen. Without one the unit is a
        // fixed set of bodies and an address outside it is the branch-target
        // fault, which is what the caller of this stub emits next.
        if self.runtime.is_some() {
            let hand_back = self.code.len();
            self.patch_rel32(root_jump, hand_back);
            self.load_frame(RAX, register_offset(30));
            self.store_frame(NEXT_SLOT, RAX);
            self.leave();
            return;
        }
        fixups.push(Fixup {
            rel32_offset: root_jump,
            target: FixupTarget::Leave,
        });
        // No runtime: an address this unit does not hold is the branch-target
        // fault, and RAX still holds the address the guest returned to, so it is
        // recorded. The stub that follows sets the fault itself; this only fills
        // in where it happened.
        self.load_frame(R11, CONTEXT_SLOT);
        self.store_base(
            R11,
            std::mem::offset_of!(GuestContext, fault_address) as i32,
            RAX,
        );
        self.mov_imm64(RAX, 1);
        self.store_base(
            R11,
            std::mem::offset_of!(GuestContext, fault_address_valid) as i32,
            RAX,
        );
    }

    /// Record the site a fault happened at, before jumping to a fault stub.
    ///
    /// `site` is the body the block was in, which the encoder knows at emission
    /// time. It is a body identity rather than a guest-supplied address: nothing
    /// the guest did named it, and the `valid` flag is what lets a reader tell
    /// which kind of address they are looking at. The return path stores the
    /// address the guest returned to before reaching the same stub, so there the
    /// guest's address is what is recorded.
    fn store_fault_site(&mut self, site: u64) {
        self.load_frame(R11, CONTEXT_SLOT);
        self.guest_address(RAX, site);
        self.store_base(
            R11,
            std::mem::offset_of!(GuestContext, fault_address) as i32,
            RAX,
        );
        self.mov_imm64(RAX, 1);
        self.store_base(
            R11,
            std::mem::offset_of!(GuestContext, fault_address_valid) as i32,
            RAX,
        );
    }

    /// The branch-target fault, carrying the body it was emitted for.
    ///
    /// The address stored is the body the block was in, which the encoder knows
    /// at emission time. It is a body identity, not a guest-supplied address:
    /// nothing the guest did named it, and the `valid` flag is what lets a
    /// reader tell which kind of address they are looking at. The return path
    /// stores the address the guest returned to before reaching here, so on that
    /// path the guest's address wins; on the fall-off path this is the site.
    fn emit_invalid_branch_fault(&mut self) {
        self.load_frame(R11, CONTEXT_SLOT);
        self.mov_imm64(RAX, GUEST_MEMORY_FAULT);
        self.store_base(R11, std::mem::offset_of!(GuestContext, fault) as i32, RAX);
    }

    /// `imul dst, src` (`0f af /r`) at the operand width the guest uses.
    fn imul_register(&mut self, wide: bool, destination: u8, source: u8) {
        self.emit_rex(wide, destination, 0, source);
        self.code.push(0x0f);
        self.code.push(0xaf);
        self.code
            .push(0xc0 | ((destination & 7) << 3) | (source & 7));
    }

    /// `mul src`: an unsigned `RDX:RAX = RAX * src`.
    fn mul_register(&mut self, source: u8) {
        self.rex(0, 0, source);
        self.code.push(0xf7);
        self.code.push(0xc0 | (4 << 3) | (source & 7));
    }

    /// `shrd dst, src, imm8`: `dst = dst >> imm | src << (width - imm)`, the
    /// funnel shift `EXTR` performs across the register pair.
    /// `imul r/m64`: the one-operand signed multiply, `F7 /5`, which leaves the
    /// high half of the product in RDX and is the signed twin of `mul_register`.
    fn imul_one_operand(&mut self, source: u8) {
        self.rex(0, 0, source);
        self.code.push(0xf7);
        self.code.push(0xc0 | (5 << 3) | (source & 7));
    }

    fn shrd_immediate(&mut self, wide: bool, destination: u8, source: u8, amount: u8) {
        // SHRD with an immediate is `0F AC /r ib`; `0F AD` is the CL form and
        // leaves the amount byte to be decoded as the next instruction. The
        // ModRM reg field is the register shifted in and r/m is the
        // destination, the reverse of how these arguments read.
        self.emit_rex(wide, source, 0, destination);
        self.code.push(0x0f);
        self.code.push(0xac);
        self.code
            .push(0xc0 | ((source & 7) << 3) | (destination & 7));
        self.code.push(amount);
    }

    /// Lower `MADD`/`MSUB` at either width: `rd = ra +- rn * rm`, where
    /// register 31 as the addend reads zero, which is `mul` and `mneg`.
    fn lower_multiply_add(&mut self, rd: u8, rn: u8, rm: u8, ra: u8, wide: bool, subtract: bool) {
        if ra == 31 {
            if wide {
                self.mov_imm64(RAX, 0);
            } else {
                self.mov_imm32(RAX, 0);
            }
        } else if wide {
            self.load_frame(RAX, register_offset(ra as usize));
        } else {
            self.load_frame32(RAX, register_offset(ra as usize));
        }
        if wide {
            self.load_operand(R11, rn);
        } else {
            self.load_operand32(R11, rn);
        }
        // `Rm` is a register field: 31 is the zero register, and
        // `register_offset(31)` is the stack pointer's own slot in the frame.
        if wide {
            self.load_operand(RCX, rm);
        } else {
            self.load_operand32(RCX, rm);
        }
        self.imul_register(wide, R11, RCX);
        // The addend in RAX is the base the product is added to or taken
        // from, never another factor.
        let opcode = if subtract { 0x2b } else { 0x03 };
        if wide {
            self.alu_register(opcode, RAX, R11);
        } else {
            self.alu_register32(opcode, RAX, R11);
        }
        // `Rd` = 31 is the zero register, and `register_offset(31)` is the
        // stack pointer's slot: a multiply that discards its result must not
        // write it through the frame.
        if rd != 31 {
            self.store_register_or_discard(rd, RAX);
        }
    }

    fn alu_register(&mut self, opcode: u8, reg: u8, rm: u8) {
        self.rex(reg, 0, rm);
        self.code.push(opcode);
        self.code.push(0xc0 | ((reg & 7) << 3) | (rm & 7));
    }

    fn mov_register(&mut self, destination: u8, source: u8) {
        self.rex(source, 0, destination);
        self.code.push(0x89); // mov r/m64, r64
        self.code
            .push(0xc0 | ((source & 7) << 3) | (destination & 7));
    }

    /// `cmovne r/m, r`: copy the source when ZF is clear, which is how a guest
    /// condition that evaluated to 1 selects the true side.
    fn cmovne(&mut self, destination: u8, source: u8) {
        self.emit_rex(true, destination, 0, source);
        self.code.push(0x0f);
        self.code.push(0x45);
        self.code
            .push(0xc0 | ((destination & 7) << 3) | (source & 7));
    }

    /// `not r/m` at the operand width the guest instruction uses.
    fn not_register(&mut self, reg: u8, wide: bool) {
        self.emit_rex(wide, 0, 0, reg);
        self.code.push(0xf7);
        self.code.push(0xc0 | (2 << 3) | (reg & 7));
    }

    /// `neg r/m` at the operand width the guest instruction uses.
    fn neg_register(&mut self, reg: u8, wide: bool) {
        self.emit_rex(wide, 0, 0, reg);
        self.code.push(0xf7);
        self.code.push(0xc0 | (3 << 3) | (reg & 7));
    }

    fn test_register(&mut self, reg: u8, other: u8) {
        self.alu_register(0x85, reg, other); // test r/m64, r64
    }

    fn bit_test(&mut self, reg: u8, bit: u8) {
        self.rex(0, 0, reg);
        self.code.push(0x0f);
        self.code.push(0xba);
        self.code.push(0xc0 | (4 << 3) | (reg & 7)); // bt r/m64, imm8
        self.code.push(bit);
    }

    /// Widen the operand in `R11` the way an extended-register form asks, then
    /// shift it left. Sign extension is done with a shift pair so no new
    /// instruction encoding is needed.
    /// `ADD`/`SUB` with an extended register operand.
    ///
    /// The extended operand is built in `r11` from the low bits of `rm`, widened
    /// and shifted; the arithmetic then runs at the guest's width, so a 32-bit
    /// form zero-extends its result into the destination. With `S` set the flags
    /// come from the operation, and with `S` clear the 64-bit form reads and
    /// writes the stack pointer through `Rn` and `Rd`.
    #[allow(clippy::too_many_arguments)] // one parameter per decoded field
    fn lower_extended_arithmetic(
        &mut self,
        rd: u8,
        rn: u8,
        rm: u8,
        option: arm64::Extend,
        amount: u8,
        subtract: bool,
        set_flags: bool,
        wide: bool,
    ) {
        let from_sp = !set_flags && wide;
        if from_sp && rn == 31 {
            self.load_frame(RAX, SP_OFFSET);
        } else if wide {
            self.load_operand(RAX, rn);
        } else {
            self.load_operand32(RAX, rn);
        }
        if wide {
            self.load_operand(R11, rm);
        } else {
            self.load_operand32(R11, rm);
        }
        self.extend_operand(option, amount);
        if !wide {
            // The extension sign-extends to 64 bits; the guest's 32-bit value is
            // the low word of that.
            self.code.extend_from_slice(&[0x45, 0x89, 0xdb]); // mov r11d, r11d
        }
        let opcode = if subtract { 0x2b } else { 0x03 };
        if wide {
            self.alu_register(opcode, RAX, R11);
        } else {
            self.alu_register32(opcode, RAX, R11);
        }
        if from_sp && rd == 31 {
            self.store_frame(SP_OFFSET, RAX);
        } else {
            self.store_register_or_discard(rd, RAX);
        }
        if set_flags {
            if subtract {
                self.materialize_nzcv();
            } else {
                self.materialize_nzcv_add();
            }
        }
    }

    fn extend_operand(&mut self, option: arm64::Extend, amount: u8) {
        match option {
            arm64::Extend::Uxtb => {
                self.mov_imm64(RCX, 0xff);
                self.alu_register(0x23, R11, RCX);
            }
            arm64::Extend::Uxth => {
                self.mov_imm64(RCX, 0xffff);
                self.alu_register(0x23, R11, RCX);
            }
            arm64::Extend::Uxtw => {
                self.mov_imm64(RCX, 0xffff_ffff);
                self.alu_register(0x23, R11, RCX);
            }
            arm64::Extend::Uxtx | arm64::Extend::Sxtx => {}
            arm64::Extend::Sxtb => {
                self.shift_immediate(R11, arm64::Shift::Lsl, 56);
                self.shift_immediate(R11, arm64::Shift::Asr, 56);
            }
            arm64::Extend::Sxth => {
                self.shift_immediate(R11, arm64::Shift::Lsl, 48);
                self.shift_immediate(R11, arm64::Shift::Asr, 48);
            }
            arm64::Extend::Sxtw => {
                self.shift_immediate(R11, arm64::Shift::Lsl, 32);
                self.shift_immediate(R11, arm64::Shift::Asr, 32);
            }
        }
        self.shift_immediate(R11, arm64::Shift::Lsl, amount);
    }

    fn shift_immediate(&mut self, reg: u8, shift: arm64::Shift, amount: u8) {
        if amount == 0 {
            return;
        }
        let group = match shift {
            arm64::Shift::Lsl => 4,
            arm64::Shift::Lsr => 5,
            arm64::Shift::Asr => 7,
            // A rotate has no immediate form in this engine's subset; the
            // variable form goes through its own lowering.
            arm64::Shift::Ror => 1,
        };
        self.rex(0, 0, reg);
        self.code.push(0xc1);
        self.code.push(0xc0 | (group << 3) | (reg & 7));
        self.code.push(amount);
    }

    /// `shift r/m32, imm8`; the 32-bit form keeps the guest's low word.
    fn shift_immediate32(&mut self, reg: u8, shift: arm64::Shift, amount: u8) {
        if amount == 0 {
            return;
        }
        let group = match shift {
            arm64::Shift::Lsl => 4,
            arm64::Shift::Lsr => 5,
            arm64::Shift::Asr => 7,
            // No immediate rotate in this subset; the variable form has its own
            // lowering.
            arm64::Shift::Ror => 1,
        };
        self.emit_rex(false, 0, 0, reg);
        self.code.push(0xc1);
        self.code.push(0xc0 | (group << 3) | (reg & 7));
        self.code.push(amount);
    }

    /// Emit a REX prefix; `wide` selects 64-bit operand size.
    fn emit_rex(&mut self, wide: bool, reg: u8, index: u8, base: u8) {
        let mut rex = 0x40;
        if wide {
            rex |= 0x08;
        }
        rex |= ((reg >> 3) & 1) << 2;
        rex |= ((index >> 3) & 1) << 1;
        rex |= (base >> 3) & 1;
        self.code.push(rex);
    }

    /// REX prefix with `w` set, for a 64-bit operand.
    fn rex(&mut self, reg: u8, index: u8, base: u8) {
        self.emit_rex(true, reg, index, base);
    }

    /// Emit `opcode reg, [base + disp32]` or `opcode [base + disp32], reg`.
    fn mem_op(&mut self, opcode: u8, reg: u8, base: u8, disp: i32) {
        self.rex(reg, 0, base);
        self.code.push(opcode);
        let rm = base & 7;
        self.code.push(0x80 | ((reg & 7) << 3) | rm);
        if rm == 4 {
            self.code.push(0x24); // SIB with no index and base rsp/r12
        }
        self.code.extend_from_slice(&disp.to_le_bytes());
    }

    fn load_frame(&mut self, reg: u8, disp: usize) {
        self.mem_op(0x8b, reg, RSP, disp as i32);
    }

    fn store_frame(&mut self, disp: usize, reg: u8) {
        self.mem_op(0x89, reg, RSP, disp as i32);
        // Every guest register write in every lowering ends up here, so this is
        // the one place a watch has to notice it. The record itself cannot go
        // here: the lowering may still hold live values in RAX, R10 and R11,
        // which the call would clobber. It is emitted at the end of the
        // instruction instead.
        if self.lowering && Some(disp) == self.watched_slot {
            self.pending_register_write = true;
        }
    }

    /// `mov r32, [rsp + disp32]`; the 32-bit write zero-extends into the
    /// 64-bit register, which is what a 32-bit guest operation produces.
    fn load_frame32(&mut self, reg: u8, disp: usize) {
        self.emit_rex(false, reg, 0, RSP);
        self.code.push(0x8b);
        self.code.push(0x80 | ((reg & 7) << 3) | (RSP & 7));
        self.code.push(0x24);
        self.code.extend_from_slice(&(disp as i32).to_le_bytes());
    }

    fn alu_immediate32(&mut self, group: u8, reg: u8, immediate: i32) {
        self.emit_rex(false, 0, 0, reg);
        self.code.push(0x81);
        self.code.push(0xc0 | ((group & 7) << 3) | (reg & 7));
        self.code.extend_from_slice(&immediate.to_le_bytes());
    }

    fn alu_register32(&mut self, opcode: u8, reg: u8, rm: u8) {
        self.emit_rex(false, reg, 0, rm);
        self.code.push(opcode);
        self.code.push(0xc0 | ((reg & 7) << 3) | (rm & 7));
    }

    fn mov_imm32(&mut self, reg: u8, immediate: u32) {
        self.emit_rex(false, 0, 0, reg);
        self.code.push(0xb8 + (reg & 7));
        self.code.extend_from_slice(&immediate.to_le_bytes());
    }

    fn alu_frame(&mut self, opcode: u8, reg: u8, disp: usize) {
        self.mem_op(opcode, reg, RSP, disp as i32);
    }

    fn load_byte_frame_zero(&mut self, reg: u8, disp: usize) {
        // movzx r64, byte [rsp + disp32]
        self.rex(reg, 0, RSP);
        self.code.push(0x0f);
        self.code.push(0xb6);
        self.code.push(0x80 | ((reg & 7) << 3) | (RSP & 7));
        self.code.push(0x24);
        self.code.extend_from_slice(&(disp as i32).to_le_bytes());
    }

    fn store_byte_frame(&mut self, disp: usize, reg: u8) {
        // mov byte [rsp + disp32], r8
        self.emit_rex(false, reg, 0, RSP);
        self.code.push(0x88);
        self.code.push(0x80 | ((reg & 7) << 3) | (RSP & 7));
        self.code.push(0x24);
        self.code.extend_from_slice(&(disp as i32).to_le_bytes());
    }

    fn load_base(&mut self, base: u8, disp: i32) {
        self.mem_op(0x8b, RAX, base, disp);
    }

    fn store_base(&mut self, base: u8, disp: i32, reg: u8) {
        self.mem_op(0x89, reg, base, disp);
    }

    /// `add rsp, imm32` (`group` 0) or `sub rsp, imm32` (`group` 5).
    fn adjust_rsp(&mut self, group: u8, immediate: u32) {
        self.rex(0, 0, 0);
        self.code.push(0x81);
        self.code.push(0xc0 | ((group & 7) << 3) | (RSP & 7));
        self.code.extend_from_slice(&immediate.to_le_bytes());
    }

    fn mov_imm64(&mut self, reg: u8, immediate: u64) {
        self.rex(0, 0, reg);
        self.code.push(0xb8 + (reg & 7));
        self.code.extend_from_slice(&immediate.to_le_bytes());
    }

    fn add_immediate(&mut self, reg: u8, immediate: i32) {
        self.alu_immediate(0, reg, immediate);
    }

    fn and_immediate(&mut self, reg: u8, immediate: i32) {
        self.alu_immediate(4, reg, immediate);
    }

    fn xor_immediate(&mut self, reg: u8, immediate: i32) {
        self.alu_immediate(6, reg, immediate);
    }

    fn cmp_immediate(&mut self, reg: u8, immediate: i32) {
        self.alu_immediate(7, reg, immediate);
    }

    fn alu_immediate(&mut self, group: u8, reg: u8, immediate: i32) {
        self.rex(0, 0, reg);
        self.code.push(0x81);
        self.code.push(0xc0 | ((group & 7) << 3) | (reg & 7));
        self.code.extend_from_slice(&immediate.to_le_bytes());
    }

    fn jcc_rel32(&mut self, condition: u8) -> usize {
        self.code.push(0x0f);
        self.code.push(0x80 | condition);
        let offset = self.code.len();
        self.code.extend_from_slice(&[0; 4]);
        offset
    }

    fn jmp_rel32(&mut self) -> usize {
        self.code.push(0xe9);
        let offset = self.code.len();
        self.code.extend_from_slice(&[0; 4]);
        offset
    }
}

fn branch_target(offset: usize, displacement: i64) -> usize {
    (offset as i64 + displacement) as usize
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_delta_beyond_an_imm32_adds_from_a_scratch_that_is_not_the_destination() {
        // A delta that does not fit a sign-extended imm32 has to go through a
        // register. If that register is the destination, the add becomes
        // `add r, r` - twice the delta, with the loaded pc gone - which is wrong
        // code rather than a refusal. Two callers pass `R11` as the destination
        // (`record_register_slot` and the unit's return dispatch), so this is the
        // shape that would have produced it.
        let mut encoder = Encoder::new(0);
        encoder.guest_address(R11, 0x1_0000_0000);
        let code = &encoder.code;
        assert!(code.len() >= 13, "a mov imm64 and an add: {code:#04x?}");
        let add = &code[code.len() - 3..];
        assert_eq!(add[1], 0x01, "the far path ends with an add: {code:#04x?}");
        let modrm = add[2];
        let destination = (modrm >> 3) & 7;
        let scratch = modrm & 7;
        assert_ne!(
            destination, scratch,
            "the add's two operands are the same register, so the result is twice the delta: \
         {code:#04x?}"
        );
        // And the delta is loaded into the register the add uses as its source,
        // not into some third register the add then ignores.
        let mov_at = code
            .windows(2)
            .position(|window| window == [0x49, 0xb8 | scratch])
            .expect("the delta is loaded into the scratch the add reads");
        let mut delta = [0u8; 8];
        delta.copy_from_slice(&code[mov_at + 2..mov_at + 10]);
        assert_eq!(
            u64::from_le_bytes(delta),
            0x1_0000_0000,
            "the mov carries the delta the caller asked for"
        );
    }

    #[test]
    fn the_stack_pointer_accessor_is_the_only_way_to_register_31() {
        // 31 is the zero register in most forms and the stack pointer in the
        // ones that move it, so the frame offset has to be asked for by name.
        assert_eq!(
            sp_or_register_offset(31),
            SP_OFFSET,
            "31 through the accessor is the stack pointer"
        );
        assert_eq!(
            sp_or_register_offset(30),
            30 * 8,
            "and every other register is still its own slot"
        );
    }

    #[test]
    #[should_panic(expected = "register 31 is the zero register or the stack pointer")]
    fn a_register_index_of_31_cannot_reach_a_frame_slot() {
        // This is what a lowering that never decided what 31 means would do:
        // `31 * 8` is `SP_OFFSET`, so the frame would hand out the guest's
        // stack pointer as if it were X31. The assertion is the whole point of
        // the split, and this test is the proof that it fires.
        let _ = register_offset(31);
    }
    use super::*;
    use crate::exec_mem::ExecutableCode;

    /// Bit positions of the guest condition flags inside the dedicated byte.
    const NZCV_N: u8 = 1 << 3;
    const NZCV_Z: u8 = 1 << 2;
    const NZCV_C: u8 = 1 << 1;
    const NZCV_V: u8 = 1 << 0;

    fn run(function: &[u32], arguments: [u64; 6]) -> (u64, GuestContext) {
        let bytes: Vec<u8> = function
            .iter()
            .flat_map(|word| word.to_le_bytes())
            .collect();
        let block = translate(&bytes, 0).expect("translate");
        let executable = ExecutableCode::from_code(&block).expect("seal translated block");
        let mut memory = GuestMemory::new().expect("guest memory");
        let mut context = GuestContext {
            registers: {
                // A direct entry into a block is a host entry, the same thing
                // `TranslationRuntime::call` does, so the guest starts with the
                // host's frame in X30 and its own `ret` names it.
                let mut registers = [0; GUEST_REGISTERS];
                registers[30] = crate::HOST_FRAME;
                registers
            },
            sp: memory.stack_pointer(),
            flags: 0,
            thread_pointer: 0,
            exception: 0,
            exception_pc: 0,
            fault_address: 0,
            fault_address_valid: 0,
            fault: 0,
            steps: crate::MAX_EXECUTION_STEPS as u64,
            memory: &mut memory,
            ..GuestContext::entered_at(0)
        };
        let entry: extern "C" fn(u64, u64, u64, u64, u64, u64, *mut GuestContext) -> u64 = unsafe {
            // SAFETY: the block follows the ABI documented on `translate`.
            std::mem::transmute(executable.as_ptr())
        };
        let result = entry(
            arguments[0],
            arguments[1],
            arguments[2],
            arguments[3],
            arguments[4],
            arguments[5],
            &mut context,
        );
        (result, context)
    }

    /// The epilogue begins by loading the context pointer from its frame slot
    /// (`mov 0x108(%rsp),%r11`) and then guest X0 (`mov 0x0(%rsp),%rax`).
    /// Counting that pair counts copies of the epilogue, and not the context
    /// loads the fault check performs, which are followed by a compare.
    fn epilogue_copies(block: &[u8]) -> usize {
        // The epilogue's tail: `add rsp, 0x168` (FRAME_SIZE, 360) then `ret`.
        // Nothing else in a block adds the frame back and returns.
        const TAIL: [u8; 8] = [0x48, 0x81, 0xc4, 0x68, 0x01, 0x00, 0x00, 0xc3];
        block.windows(8).filter(|window| *window == TAIL).count()
    }

    #[test]
    fn a_dispatch_exit_reaches_the_shared_epilogue_like_every_other_exit() {
        // cbz x0, 0x2000 leaves the body and is dispatched through the runtime;
        // ldr x0, [x1] can fault; ret ends the body. Three exit paths, and the
        // dispatch is the one whose shape a shared epilogue changes most.
        let mut map = map_of(0x1000, &[0xb400_8000, 0xf940_0020, 0xd65f_03c0]);
        map.insert(0x2000, [0xd6, 0x5f, 0x03, 0xc0].to_vec())
            .expect("the dispatch target");

        let (inline, _covered) = translate_from_map_on_demand(&map, 0x1000, 0, Options::default())
            .expect("the body lowers");
        let (shared, _covered) = translate_from_map_on_demand(
            &map,
            0x1000,
            0,
            Options {
                shared_epilogue: true,
                ..Options::default()
            },
        )
        .expect("the body lowers with a shared epilogue");

        // Three exits in this shape: the dispatched conditional branch, the
        // faulting load, and the block's own `ret`. The return-dispatch path
        // jumps to the block's leave rather than carrying a copy of its own.
        // Five exits now: the dispatched conditional branch, the faulting load,
        // the return that ends the chain (`X30 == HOST_FRAME`), the return that hands its
        // address to the dispatcher, and the invalid-branch stub, which is what
        // a unit without a runtime falls through to. Every one leaves through the
        // epilogue.
        assert_eq!(
            epilogue_copies(&inline),
            5,
            "the inline shape carries one copy per exit, the dispatch included"
        );
        assert_eq!(
            epilogue_copies(&shared),
            1,
            "the shared shape carries one copy for the whole block, dispatch included"
        );
        assert!(shared.len() < inline.len(), "and it is smaller");
    }

    #[test]
    fn the_unit_path_refuses_what_the_decoder_refuses_too() {
        // Two bodies, so the translation goes the unit way rather than the
        // single-body one, and the second body holds a word the decoder refuses.
        // If the unit path skipped the gate, that word would reach the lowering.
        let mut map = CodeMap::new();
        map.insert(
            0x1000,
            [0xd65f_03c0u32]
                .iter()
                .flat_map(|w| w.to_le_bytes())
                .collect(),
        )
        .expect("caller");
        map.insert(
            0x2000,
            [0x4e21_8c20u32, 0xd65f_03c0]
                .iter()
                .flat_map(|w| w.to_le_bytes())
                .collect(),
        )
        .expect("callee");
        let error = translate_from_map(&map, 0x2000).expect_err("the unit must be refused");
        assert!(
            matches!(
                error,
                TranslationError::UnsupportedInstruction { offset: 0, .. }
            ),
            "the refusal must name the word, got {error:?}"
        );
    }

    #[test]
    fn an_unsupported_simd_word_fails_the_block_instead_of_being_skipped() {
        // A body that would otherwise translate cleanly, with one SIMD word the
        // engine does not implement in the middle. The refusal must name it: a
        // block that skipped the word would run on with a stale vector register
        // and no fault to trace.
        let map = map_of(
            0x1000,
            &[
                0xd280_0000, // mov x0, #0
                0x4e21_8c20, // a three-same opcode this engine refuses
                0xd65f_03c0, // ret
            ],
        );
        let error = translate_from_map(&map, 0x1000).expect_err("the block must be refused");
        assert!(
            matches!(
                error,
                TranslationError::UnsupportedInstruction { offset: 4, .. }
            ),
            "the refusal names the word and where it is, got {error:?}"
        );
    }

    #[test]
    fn a_branch_names_its_target_as_a_guest_address_not_a_body_offset() {
        // `b` backwards out of the body to 0x1000 - 0x200, which no region
        // holds: the refusal must name 0xe00, the address the branch names,
        // rather than the body-relative offset -0x200.
        let map = map_of(0x1000, &[0x17ff_ff80]);
        let error = translate_from_map(&map, 0x1000).expect_err("a branch to no region is refused");
        let named = match error {
            TranslationError::InvalidBranchTarget { target } => target as u64,
            TranslationError::CallTargetOutsideImage { target } => target,
            other => panic!("expected a refusal naming a target, got {other:?}"),
        };
        assert_eq!(named, 0xe00, "the refusal names the guest address");

        // `b` forwards to a second region at 0x1200: the same arithmetic in the
        // other direction resolves through the dispatch instead of refusing.
        let mut map = map_of(0x1000, &[0x1400_0080]);
        map.insert(0x1200, 0xd65f_03c0u32.to_le_bytes().to_vec())
            .expect("second region");
        assert!(
            translate_from_map(&map, 0x1000).is_ok(),
            "a forward branch into another region dispatches"
        );
    }

    /// The PLT-shaped stub from the differential fixture, as words:
    /// `adrp x16, #0x3000; add x16, x16, #0x18; ldr x17, [x16]; br x17`.
    const PLT_STUB_WORDS: [u32; 4] = [0xd000_0010, 0x9100_6210, 0xf940_0211, 0xd61f_0220];
    /// `movz x0, #123; ret`, the callee the slot points at.
    const PLT_CALLEE_WORDS: [u32; 2] = [0xd280_0f60, 0xd65f_03c0];

    /// A map with the stub at 0x1000, the callee at 0x1010, and the slot at
    /// 0x3018 bound to `binding`.
    fn plt_map(binding: Option<u64>) -> CodeMap {
        let bytes = |words: &[u32]| -> Vec<u8> {
            words.iter().flat_map(|word| word.to_le_bytes()).collect()
        };
        let mut map = CodeMap::new();
        map.insert(0x1000, bytes(&PLT_STUB_WORDS))
            .expect("stub body");
        map.insert(0x1010, bytes(&PLT_CALLEE_WORDS))
            .expect("callee body");
        if let Some(binding) = binding {
            map.insert_slot(0x3018, binding);
        }
        map
    }

    #[test]
    fn the_static_path_lowers_the_plt_stub_to_the_address_the_map_resolved() {
        // With no slot recorded the static path names the slot instead of
        // lowering the call, which is the refusal criterion 2 asks for.
        assert_eq!(
            translate_from_map(&plt_map(None), 0x1000),
            Err(TranslationError::UnresolvedCallTarget { slot: 0x3018 })
        );

        // With the slot bound, the same unit lowers, reaches the callee the
        // slot names, and returns what the callee returns.
        let mut memory = GuestMemory::new().expect("guest memory");
        let mut slot_page = vec![0u8; 0x100];
        slot_page[0x18..0x20].copy_from_slice(&0x1010u64.to_le_bytes());
        memory.map_region(0x3000, slot_page).expect("slot page");
        let (result, context) = run_map_with_memory(&plt_map(Some(0x1010)), 0x1000, [0; 6], memory);
        assert_eq!(context.fault, 0, "the call ran without a fault");
        assert_eq!(result, 123, "the static path reaches the resolved callee");
    }

    /// Build a map holding one region at `address` from `words`.
    fn map_of(address: u64, words: &[u32]) -> CodeMap {
        let bytes: Vec<u8> = words.iter().flat_map(|word| word.to_le_bytes()).collect();
        let mut map = CodeMap::new();
        map.insert(address, bytes).expect("one region");
        map
    }

    /// Translate from a map and run the result, the way `run` does for one body.
    fn run_map(map: &CodeMap, entry: u64, arguments: [u64; 6]) -> (u64, GuestContext) {
        run_map_with_memory(
            map,
            entry,
            arguments,
            GuestMemory::new().expect("guest memory"),
        )
    }

    /// Translate from a map and run the result against guest memory the caller
    /// prepared, for a body whose data has to be there.
    fn run_map_with_memory(
        map: &CodeMap,
        entry: u64,
        arguments: [u64; 6],
        mut memory: GuestMemory,
    ) -> (u64, GuestContext) {
        let block = translate_from_map(map, entry).expect("translate from the map");
        let executable = ExecutableCode::from_code(&block).expect("seal translated block");
        let mut context = GuestContext {
            registers: {
                // A direct entry into a block is a host entry, the same thing
                // `TranslationRuntime::call` does, so the guest starts with the
                // host's frame in X30 and its own `ret` names it.
                let mut registers = [0; GUEST_REGISTERS];
                registers[30] = crate::HOST_FRAME;
                registers
            },
            sp: memory.stack_pointer(),
            flags: 0,
            thread_pointer: 0,
            exception: 0,
            exception_pc: 0,
            fault_address: 0,
            fault_address_valid: 0,
            // The block was translated at `entry` and is entered here directly,
            // so that is the address it computes every emitted address from.
            fault: 0,
            steps: crate::MAX_EXECUTION_STEPS as u64,
            memory: &mut memory,
            ..GuestContext::entered_at(entry)
        };
        let entry_point: extern "C" fn(u64, u64, u64, u64, u64, u64, *mut GuestContext) -> u64 = unsafe {
            // SAFETY: the block follows the ABI documented on `translate`.
            std::mem::transmute(executable.as_ptr())
        };
        let result = entry_point(
            arguments[0],
            arguments[1],
            arguments[2],
            arguments[3],
            arguments[4],
            arguments[5],
            &mut context,
        );
        (result, context)
    }

    #[test]
    fn a_direct_call_reaches_a_body_the_map_holds_elsewhere() {
        // stp x29, x30, [sp, #-16]!; bl +12 -> the callee; ldp x29, x30, [sp], #16;
        // ret, then the callee: movz x0, #123; ret. The callee is a separate body
        // in the same region, entered through the map rather than by being handed
        // to the translator with the caller.
        let map = map_of(
            0x1000,
            &[
                0xa9bf_7bfd,
                0x9400_0003,
                0xa8c1_7bfd,
                0xd65f_03c0,
                0xd280_0f60,
                0xd65f_03c0,
            ],
        );
        let (result, context) = run_map(&map, 0x1000, [0; 6]);
        assert_eq!(result, 123);
        assert_eq!(context.fault, 0);
    }

    #[test]
    fn a_direct_branch_reaches_a_body_the_map_holds_elsewhere() {
        // b +8 -> the second body; then movz x0, #7; ret. A tail call enters the
        // target without writing X30, which is what the contract calls for.
        let map = map_of(
            0x1000,
            &[0x1400_0002, 0xd65f_03c0, 0xd280_00e0, 0xd65f_03c0],
        );
        let (result, context) = run_map(&map, 0x1000, [0; 6]);
        assert_eq!(result, 7);
        assert_eq!(context.fault, 0);
    }

    #[test]
    fn a_call_outside_every_region_is_refused_by_name() {
        // bl +0x8000 from 0x1000 names 0x9000, which no region covers.
        let map = map_of(0x1000, &[0x9400_2000, 0xd65f_03c0]);
        assert_eq!(
            translate_from_map(&map, 0x1000),
            Err(TranslationError::CallTargetOutsideImage { target: 0x9000 })
        );
    }

    fn translate_words(function: &[u32]) -> Result<Vec<u8>, TranslationError> {
        let bytes: Vec<u8> = function
            .iter()
            .flat_map(|word| word.to_le_bytes())
            .collect();
        translate(&bytes, 0)
    }

    #[test]
    fn a_memory_fault_stops_the_block_before_later_stores() {
        // LDR X2, [X0]; STR X2, [X1]; RET with X0 unmapped.
        let bytes: Vec<u8> = [0xf940_0002u32, 0xf900_0022, 0xd65f_03c0]
            .iter()
            .flat_map(|word| word.to_le_bytes())
            .collect();
        let block = translate(&bytes, 0).expect("translate");
        let executable = ExecutableCode::from_code(&block).expect("seal translated block");
        let mut memory = GuestMemory::new().expect("guest memory");
        memory
            .map_region(0x1000, 42u64.to_le_bytes().to_vec())
            .expect("map");
        let mut context = GuestContext {
            registers: {
                // A direct entry into a block is a host entry, the same thing
                // `TranslationRuntime::call` does, so the guest starts with the
                // host's frame in X30 and its own `ret` names it.
                let mut registers = [0; GUEST_REGISTERS];
                registers[30] = crate::HOST_FRAME;
                registers
            },
            sp: memory.stack_pointer(),
            flags: 0,
            thread_pointer: 0,
            exception: 0,
            exception_pc: 0,
            fault_address: 0,
            fault_address_valid: 0,
            fault: 0,
            steps: crate::MAX_EXECUTION_STEPS as u64,
            memory: &mut memory,
            ..GuestContext::entered_at(0)
        };
        let entry: extern "C" fn(u64, u64, u64, u64, u64, u64, *mut GuestContext) -> u64 = unsafe {
            // SAFETY: the block follows the ABI documented on `translate`.
            std::mem::transmute(executable.as_ptr())
        };
        entry(0xdead_0000, 0x1000, 0, 0, 0, 0, &mut context);
        assert_ne!(context.fault, 0);
        assert_eq!(memory.read_u64(0x1000), Ok(42));
    }

    #[test]
    fn returns_an_immediate() {
        let (result, context) = run(&[0xd280_0540, 0xd65f_03c0], [0; 6]);
        assert_eq!(result, 42);
        assert_eq!(context.registers[0], 42);
    }

    #[test]
    fn a_missing_label_says_whether_the_address_is_a_body_and_what_covers_it() {
        // Three different bugs produce this failure - an address that is not a
        // body, a body the unit did not carry, a carried range that covers the
        // address without labelling it - and the message has to say which,
        // because the next person reads it in a log and cannot ask the map.
        let mut code = vec![0u8; 16];
        let fixups = vec![Fixup {
            rel32_offset: 0,
            target: FixupTarget::Guest(0x0025_ead4),
        }];
        let error = patch_unit_fixups(
            &mut code,
            &fixups,
            &[],
            UnitBodies {
                map: &[(0x0025_ead4, 28)],
                carried: &[(0x0025_eaa4, 0x0025_eb00)],
            },
            UnitStubs {
                ret_dispatch: 0,
                invalid: 0,
                step_budget: 0,
                leave: 0,
            },
        )
        .expect_err("no label, so the fixup cannot be patched");
        let TranslationError::BackendFailure { reason } = error else {
            panic!("the failure is a backend failure: {error:?}");
        };
        assert!(
            reason.contains("0x25ead4"),
            "the reason names the address: {reason}"
        );
        assert!(
            reason.contains("map body: 28 bytes"),
            "and says the map holds a body there, with its length: {reason}"
        );
        assert!(
            reason.contains("0x25eaa4..0x25eb00"),
            "and which carried range covers it: {reason}"
        );

        // The shape the image hit: a range that ends exactly at the address. The
        // boundary is not inside it, and the message has to say so rather than
        // naming a range that does not cover the address.
        let mut code = vec![0u8; 16];
        let error = patch_unit_fixups(
            &mut code,
            &fixups,
            &[],
            UnitBodies {
                map: &[(0x0025_ead4, 28)],
                carried: &[(0x0025_eaa4, 0x0025_ead4)],
            },
            UnitStubs {
                ret_dispatch: 0,
                invalid: 0,
                step_budget: 0,
                leave: 0,
            },
        )
        .expect_err("no label, so the fixup cannot be patched");
        let TranslationError::BackendFailure { reason } = error else {
            panic!("the failure is a backend failure: {error:?}");
        };
        assert!(
            reason.contains("covering it: none"),
            "a range that ends at the address does not cover it: {reason}"
        );
    }

    #[test]
    fn every_guest_register_store_in_the_lowering_is_guarded() {
        // A decoded destination of 31 is the zero register or the stack pointer,
        // and `register_offset(31)` is the frame's stack-pointer slot: a lowering
        // that stores a destination without deciding which of the two 31 means
        // writes the guest's SP, and three bugs tonight came from that one slot.
        // This is the check that keeps a new lowering from doing it silently, and
        // it is a search over the lowering's own source rather than a list
        // somebody maintains by hand.
        //
        // Every shape that names a register slot is here with the reason it is
        // safe:
        //
        // - `register_offset(30)` twice: `bl` and `blr` write the link register,
        //   which is a real register and cannot be the zero register;
        // - `register_offset(index)` twice: the block entry copying the guest's
        //   register file from the context, where the loop stops below 31;
        // - `register_offset(index as usize)` once: inside the discarding
        //   helper, which is the guard;
        // - `register_offset(rs as usize)` once: a store-exclusive's status
        //   register, written under an `rs != 31` test;
        // - `sp_or_register_offset(rd as usize)` twice: add and sub
        //   immediate, where the ISA says 31 is SP, and each is followed by the
        //   stack-pointer record. The shifted-register add and sub used to be
        //   here too, and they were wrong: 31 in that variant is the zero
        //   register in all three positions, so `neg` subtracted from the stack
        //   pointer instead of from zero;
        // - `disp` once: inside the writeback helper, which decides what 31
        //   means before it gets there. The vector writebacks call it rather
        //   than storing the slot themselves, so a base of SP moves SP.
        let source = include_str!("translator.rs");
        let mut found: Vec<String> = Vec::new();
        for line in source.lines() {
            let Some(rest) = line.split("store_frame(").nth(1) else {
                continue;
            };
            let argument = rest.split(',').next().unwrap_or_default().trim();
            if argument.contains("register_offset") || argument == "disp" || argument == "base_disp"
            {
                found.push(argument.to_string());
            }
        }
        found.sort();
        let expected = vec![
            "disp",
            "register_offset(30)",
            "register_offset(30)",
            "register_offset(index as usize)",
            "register_offset(index)",
            "register_offset(index)",
            "register_offset(rs as usize)",
            "sp_or_register_offset(rd as usize)",
            "sp_or_register_offset(rd as usize)",
        ];
        assert_eq!(
            found, expected,
            "a lowering stores a guest register without going through a guard: decide whether 31 \
             is the zero register or SP, and add the shape here with the reason it is safe"
        );
    }

    #[test]
    fn lowers_movz_at_all_halfword_positions() {
        let immediate = 0x1234u64;
        for hw in 0..4 {
            let shift = hw * 16;
            let movz = 0xd280_0000 | (hw << 21) | ((immediate as u32) << 5);
            let (result, context) = run(&[movz, 0xd65f_03c0], [u64::MAX; 6]);
            assert_eq!(result, immediate << shift);
            assert_eq!(context.registers[0], immediate << shift);
        }
    }

    #[test]
    fn lowers_movk_at_all_halfword_positions() {
        let initial = 0x1122_3344_5566_7788u64;
        let immediate = 0xabcd_u64;
        for hw in 0..4 {
            let shift = hw * 16;
            let movk = 0xf280_0000 | (hw << 21) | ((immediate as u32) << 5);
            let (result, context) = run(&[movk, 0xd65f_03c0], [initial, 0, 0, 0, 0, 0]);
            let expected = (initial & !(0xffff << shift)) | (immediate << shift);
            assert_eq!(result, expected);
            assert_eq!(context.registers[0], expected);
        }
    }

    #[test]
    fn spills_the_argument_registers_on_entry() {
        let (result, context) = run(&[0xd65f_03c0], [11, 22, 33, 44, 55, 66]);
        assert_eq!(result, 11);
        assert_eq!(context.registers[..6], [11, 22, 33, 44, 55, 66]);
        // X6..X29 came in as zeros; X30 came in as the host frame, which is
        // what a host entry puts there.
        assert_eq!(context.registers[6..30], [0; 24]);
        assert_eq!(context.registers[30], crate::HOST_FRAME);
    }

    #[test]
    fn adds_two_guest_registers() {
        let (result, context) = run(&[0x8b01_0000, 0xd65f_03c0], [20, 22, 0, 0, 0, 0]);
        assert_eq!(result, 42);
        assert_eq!(context.registers[1], 22);
    }

    #[test]
    fn subtracts_and_keeps_the_sources() {
        let (result, context) = run(&[0xcb01_0002, 0xd65f_03c0], [50, 8, 0, 0, 0, 0]);
        assert_eq!(result, 50);
        assert_eq!(context.registers[2], 42);
        assert_eq!(context.registers[0], 50);
    }

    #[test]
    fn lowers_logical_register_instructions_with_shifts() {
        let (and_result, _) = run(&[0x8a42_0820, 0xd65f_03c0], [0, 0xff00, 0x1234, 0, 0, 0]);
        assert_eq!(and_result, 0x400);

        let (orr_result, _) = run(
            &[0xaa82_0420, 0xd65f_03c0],
            [0, 0x123, 0x8000_0000_0000_0000, 0, 0, 0],
        );
        assert_eq!(orr_result, 0xc000_0000_0000_0123);

        let (eor_result, _) = run(&[0xca02_0c20, 0xd65f_03c0], [0, 0x55, 0x13, 0, 0, 0]);
        assert_eq!(eor_result, 0x55 ^ (0x13 << 3));
    }

    #[test]
    fn compare_immediate_keeps_the_operation_that_sets_carry() {
        // W0 = 0x8000_0000 is the case where the two encodings disagree: adding
        // one does not carry out, subtracting one does not borrow. Both
        // programs below branch on carry, so a folded operation shows up as the
        // wrong branch rather than as a wrong result.
        let adds = [
            0x3100_041f,
            0x5400_0062,
            0xd280_0000,
            0xd65f_03c0,
            0xd280_0020,
            0xd65f_03c0,
        ];
        let subs = [
            0x7100_041f,
            0x5400_0062,
            0xd280_0000,
            0xd65f_03c0,
            0xd280_0020,
            0xd65f_03c0,
        ];
        let (adds_result, adds_context) = run(&adds, [0x8000_0000, 0, 0, 0, 0, 0]);
        let (subs_result, subs_context) = run(&subs, [0x8000_0000, 0, 0, 0, 0, 0]);
        assert_eq!(adds_result, 0, "ADDS WZR, W0, #1 must not set carry here");
        assert_eq!(subs_result, 1, "SUBS WZR, W0, #1 must set carry here");
        assert_eq!(
            adds_context.flags & 0b10,
            0,
            "carry must be clear after ADDS"
        );
        assert_eq!(
            subs_context.flags & 0b10,
            0b10,
            "carry must be set after SUBS"
        );
    }

    #[test]
    #[allow(clippy::assertions_on_constants)] // the point is that these constants agree
    fn frame_slots_match_the_guest_context_layout() {
        use std::mem::{offset_of, size_of};
        // The block spills X0..=X30 into the frame at register_offset and
        // copies them back through GuestContext at the struct's own offsets.
        // If either side moves without the other, the block writes over the
        // wrong slot: a fault or silent corruption, never a failed assertion.
        for index in 0..GUEST_REGISTERS {
            assert_eq!(
                register_offset(index),
                offset_of!(GuestContext, registers) + index * 8,
                "guest register x{index} moved"
            );
        }
        assert_eq!(SP_OFFSET, offset_of!(GuestContext, sp));
        assert_eq!(NZCV_OFFSET, offset_of!(GuestContext, flags));
        // The frame has to hold every slot it defines and keep rsp aligned for
        // the host calls the block makes.
        // A block is entered eight past a 16-byte boundary, and it calls the
        // memory bridges with no further adjustment, so the frame must be eight
        // past a multiple of 16 for those calls to be aligned.
        assert_eq!(
            FRAME_SIZE % 16,
            8,
            "the frame must leave rsp 16-byte aligned at the host calls the block makes"
        );
        assert!(HELPER_WIDTH_SLOT + 8 <= FRAME_SIZE);
        assert!(FRAME_SIZE >= size_of::<GuestContext>());
    }

    #[test]
    fn lowers_extract_as_a_funnel_shift() {
        // `extr x0, x0, x1, #8`: Xn is the HIGH half and Xm the LOW half, so
        // the result is (Xm >> 8) | (Xn << 56) - x1 contributes nothing at this
        // shift and x0's low byte moves to the top. This test used to assert
        // the other reading, and it passed because the lowering had the two
        // registers exchanged in the same direction: a fixture built from the
        // misreading cannot catch it.
        let (result, _) = run(
            &[0x93c1_2000, 0xd65f_03c0],
            [0x1122_3344_5566_7788, 0xab, 0, 0, 0, 0],
        );
        assert_eq!(result, 0x8800_0000_0000_0000);

        // LSB 0 is a plain move of Xm, which is the second source register.
        let (result, _) = run(
            &[0x93c1_0000, 0xd65f_03c0],
            [0x1122_3344_5566_7788, 0xab, 0, 0, 0, 0],
        );
        assert_eq!(result, 0xab);

        // ROR is EXTR with the same register in both halves.
        let (result, _) = run(
            &[0x93c2_4440, 0xd65f_03c0],
            [0x1122_3344_5566_7788, 0xab, 0x1122_3344_5566_7788, 0, 0, 0],
        );
        assert_eq!(result, 0x1122_3344_5566_7788u64.rotate_right(17));
    }

    #[test]
    fn lowers_immediate_shift_instructions() {
        let (_, context) = run(
            &[
                0xd37b_e862, // LSL X2, X3, #5
                0xd344_fca4, // LSR X4, X5, #4
                0x9343_fc06, // ASR X6, X0, #3
                0xd65f_03c0,
            ],
            [0xffff_ffff_ffff_fff8, 0, 0, 0x123, 0, 0x8000_0000_0000_0000],
        );
        assert_eq!(context.registers[2], 0x123 << 5);
        assert_eq!(context.registers[4], 0x0800_0000_0000_0000);
        assert_eq!(context.registers[6], u64::MAX);
    }

    #[test]
    fn copies_between_guest_registers() {
        let (result, context) = run(&[0xaa01_03e0, 0xd65f_03c0], [7, 7, 0, 0, 0, 0]);
        assert_eq!(result, 7);
        assert_eq!(context.registers[0], 7);
    }

    #[test]
    fn stores_then_loads_a_value_through_guest_memory() {
        let function: [u32; 3] = [0xf900_0401, 0xf940_0402, 0xd65f_03c0]; // str x1, [x0, #8]; ldr x2, [x0, #8]; ret
        let bytes: Vec<u8> = function
            .iter()
            .flat_map(|word| word.to_le_bytes())
            .collect();
        let block = translate(&bytes, 0).expect("translate");
        let executable = ExecutableCode::from_code(&block).expect("seal translated block");
        let mut memory = GuestMemory::new().expect("guest memory");
        memory.map_zeroed(0x1000, 16).expect("map guest memory");
        let mut context = GuestContext {
            registers: {
                // A direct entry into a block is a host entry, the same thing
                // `TranslationRuntime::call` does, so the guest starts with the
                // host's frame in X30 and its own `ret` names it.
                let mut registers = [0; GUEST_REGISTERS];
                registers[30] = crate::HOST_FRAME;
                registers
            },
            sp: memory.stack_pointer(),
            flags: 0,
            thread_pointer: 0,
            exception: 0,
            exception_pc: 0,
            fault_address: 0,
            fault_address_valid: 0,
            fault: 0,
            steps: crate::MAX_EXECUTION_STEPS as u64,
            memory: &mut memory,
            ..GuestContext::entered_at(0)
        };
        let entry: extern "C" fn(u64, u64, u64, u64, u64, u64, *mut GuestContext) -> u64 = unsafe {
            // SAFETY: the block follows the ABI documented on `translate`.
            std::mem::transmute(executable.as_ptr())
        };

        let value = 0x0123_4567_89ab_cdef;
        let result = entry(0x1000, value, 0, 0, 0, 0, &mut context);

        assert_eq!(result, 0x1000);
        assert_eq!(context.registers[2], value);
        assert_eq!(memory.read_u64(0x1008), Ok(value));
        assert_eq!(context.fault, 0);
    }

    #[test]
    fn preserves_guest_registers_across_memory_helper_calls() {
        let function: [u32; 3] = [0xf900_0401, 0xf940_0402, 0xd65f_03c0]; // str x1, [x0, #8]; ldr x2, [x0, #8]; ret
        let bytes: Vec<u8> = function
            .iter()
            .flat_map(|word| word.to_le_bytes())
            .collect();
        let block = translate(&bytes, 0).expect("translate");
        let executable = ExecutableCode::from_code(&block).expect("seal translated block");
        let mut memory = GuestMemory::new().expect("guest memory");
        memory.map_zeroed(0x1000, 16).expect("map guest memory");
        let mut context = GuestContext {
            registers: {
                // A direct entry into a block is a host entry, the same thing
                // `TranslationRuntime::call` does, so the guest starts with the
                // host's frame in X30 and its own `ret` names it.
                let mut registers = [0; GUEST_REGISTERS];
                registers[30] = crate::HOST_FRAME;
                registers
            },
            sp: memory.stack_pointer(),
            flags: 0,
            thread_pointer: 0,
            exception: 0,
            exception_pc: 0,
            fault_address: 0,
            fault_address_valid: 0,
            fault: 0,
            steps: crate::MAX_EXECUTION_STEPS as u64,
            memory: &mut memory,
            ..GuestContext::entered_at(0)
        };
        let entry: extern "C" fn(u64, u64, u64, u64, u64, u64, *mut GuestContext) -> u64 = unsafe {
            // SAFETY: the block follows the ABI documented on `translate`.
            std::mem::transmute(executable.as_ptr())
        };

        let value = 0x0123_4567_89ab_cdef;
        let arguments = [0x1000, value, 0x2222, 0x3333, 0x4444, 0x5555];
        let result = entry(
            arguments[0],
            arguments[1],
            arguments[2],
            arguments[3],
            arguments[4],
            arguments[5],
            &mut context,
        );

        assert_eq!(result, arguments[0]);
        assert_eq!(context.registers[0], arguments[0]);
        assert_eq!(context.registers[1], arguments[1]);
        assert_eq!(context.registers[2], value);
        assert_eq!(context.registers[3], arguments[3]);
        assert_eq!(context.registers[4], arguments[4]);
        assert_eq!(context.registers[5], arguments[5]);
        assert_eq!(memory.read_u64(0x1008), Ok(value));
        assert_eq!(context.fault, 0);
    }

    #[test]
    fn rejects_an_instruction_outside_the_subset() {
        // SDIV X0, X0, X1
        let bytes: Vec<u8> = [0x04e0_e3e0u32, 0xd65f_03c0]
            .iter()
            .flat_map(|word| word.to_le_bytes())
            .collect();
        assert!(matches!(
            translate(&bytes, 0),
            Err(TranslationError::UnsupportedInstruction { offset: 0, .. })
        ));
    }

    #[test]
    fn subtracts_when_destination_aliases_the_right_operand() {
        // sub x0, x1, x0; ret: rd == rm, result is X1 - X0.
        let (result, context) = run(&[0xcb00_0020, 0xd65f_03c0], [8, 50, 0, 0, 0, 0]);
        assert_eq!(result, 42);
        assert_eq!(context.registers[0], 42);
        assert_eq!(context.registers[1], 50);
    }

    #[test]
    fn subtracts_when_destination_aliases_the_left_operand() {
        // sub x0, x0, x1; ret: rd == rn, result is X0 - X1.
        let (result, context) = run(&[0xcb01_0000, 0xd65f_03c0], [50, 8, 0, 0, 0, 0]);
        assert_eq!(result, 42);
        assert_eq!(context.registers[0], 42);
        assert_eq!(context.registers[1], 8);
    }

    #[test]
    fn subtracts_when_all_operands_alias() {
        // sub x0, x0, x0; ret: rd == rn == rm.
        let (result, context) = run(&[0xcb00_0000, 0xd65f_03c0], [42, 8, 0, 0, 0, 0]);
        assert_eq!(result, 0);
        assert_eq!(context.registers[0], 0);
        assert_eq!(context.registers[1], 8);
    }

    #[test]
    fn lowers_unconditional_branch_and_skips_unreachable_code() {
        let function = [
            0x1400_0003, // b +12 -> offset 12
            0xd280_0020, // movz x0, #1 (unreachable)
            0xd65f_03c0, // ret (unreachable)
            0xd280_0540, // movz x0, #42
            0xd65f_03c0, // ret
        ];
        let (result, context) = run(&function, [0; 6]);
        assert_eq!(result, 42);
        assert_eq!(context.registers[0], 42);
    }

    #[test]
    fn lowers_branch_condition_on_materialized_nzcv() {
        let function = [
            0xeb01_001f, // cmp x0, x1
            0x5400_0060, // b.eq +12 -> offset 16
            0xd280_0000, // movz x0, #0
            0xd65f_03c0, // ret
            0xd280_0020, // movz x0, #1
            0xd65f_03c0, // ret
        ];
        let (equal_result, equal_context) = run(&function, [5, 5, 0, 0, 0, 0]);
        assert_eq!(equal_result, 1);
        assert_eq!(equal_context.flags, u64::from(NZCV_Z | NZCV_C));

        let (unequal_result, unequal_context) = run(&function, [5, 6, 0, 0, 0, 0]);
        assert_eq!(unequal_result, 0);
        assert_eq!(unequal_context.flags, u64::from(NZCV_N));
    }

    #[test]
    fn lowers_every_supported_condition_and_materializes_nzcv() {
        let cases = [
            (arm64::Condition::Eq, 0u32, 5u64, 5u64, true),
            (arm64::Condition::Ne, 1, 5, 5, false),
            (arm64::Condition::Cs, 2, 1, 2, false),
            (arm64::Condition::Cc, 3, 1, 2, true),
            (arm64::Condition::Lt, 11, (-2i64) as u64, 1, true),
            (arm64::Condition::Le, 13, 3, 3, true),
            (arm64::Condition::Gt, 12, 3, 1, true),
            (arm64::Condition::Ge, 10, (-2i64) as u64, 1, false),
        ];
        for (condition, code, left, right, expected) in cases {
            let branch = 0x5400_0060 | code; // b.cond +12 -> offset 16
            let function = [
                0xeb01_001f, // cmp x0, x1
                branch,
                0xd280_0000, // movz x0, #0
                0xd65f_03c0, // ret
                0xd280_0020, // movz x0, #1
                0xd65f_03c0, // ret
            ];
            let (result, context) = run(&function, [left, right, 0, 0, 0, 0]);
            assert_eq!(
                result,
                u64::from(expected),
                "{condition:?} for {left:#x} vs {right:#x}"
            );
            assert_eq!(context.flags & !0xff, 0);
        }

        // CMP #5 updates flags: 5 - 5 sets Z and C.
        let (_, context) = run(
            &[
                0xf100_141f, // cmp x0, #5
                0xd65f_03c0, // ret
            ],
            [5, 0, 0, 0, 0, 0],
        );
        assert_eq!(context.flags, u64::from(NZCV_Z | NZCV_C));
    }

    #[test]
    fn materializes_negative_and_overflow_flags() {
        // cmp x0, x1 with x0 = 1, x1 = 2: N=1, C=0, Z=0, V=0.
        let (_, context) = run(&[0xeb01_001f, 0xd65f_03c0], [1, 2, 0, 0, 0, 0]);
        assert_eq!(context.flags, u64::from(NZCV_N));

        // cmp x0, x1 with x0 = i64::MIN, x1 = 1: N=0, Z=0, C=1, V=1.
        let (_, context) = run(
            &[0xeb01_001f, 0xd65f_03c0],
            [i64::MIN as u64, 1, 0, 0, 0, 0],
        );
        assert_eq!(context.flags, u64::from(NZCV_C | NZCV_V));
    }

    #[test]
    fn lowers_cbz_and_cbnz() {
        for (word, test_zero) in [(0xb400_0060u32, true), (0xb500_0060u32, false)] {
            let function = [
                word,        // cbz/cbnz x0, +12 -> offset 12
                0xd280_0020, // movz x0, #1
                0xd65f_03c0, // ret
                0xd280_0540, // movz x0, #42
                0xd65f_03c0, // ret
            ];
            let (zero_result, _) = run(&function, [0, 0, 0, 0, 0, 0]);
            let (nonzero_result, _) = run(&function, [5, 0, 0, 0, 0, 0]);
            let (taken_result, fallthrough_result) = if test_zero {
                (zero_result, nonzero_result)
            } else {
                (nonzero_result, zero_result)
            };
            assert_eq!(taken_result, 42);
            assert_eq!(fallthrough_result, 1);
        }
    }

    #[test]
    fn lowers_tbz_and_tbnz() {
        for (word, test_set) in [(0x3618_0060u32, false), (0x3718_0060u32, true)] {
            let function = [
                word,        // tbz/tbnz x0, #3, +12 -> offset 12
                0xd280_0020, // movz x0, #1
                0xd65f_03c0, // ret
                0xd280_0540, // movz x0, #42
                0xd65f_03c0, // ret
            ];
            let (bit_clear, _) = run(&function, [0, 0, 0, 0, 0, 0]);
            let (bit_set, _) = run(&function, [8, 0, 0, 0, 0, 0]);
            let (taken, fallthrough) = if test_set {
                (bit_set, bit_clear)
            } else {
                (bit_clear, bit_set)
            };
            assert_eq!(taken, 42);
            assert_eq!(fallthrough, 1);
        }

        // High bit position selects bit 31 of the encoding as well.
        let function = [
            0xb740_0060, // tbnz x0, #40, +12
            0xd280_0020, // movz x0, #1
            0xd65f_03c0, // ret
            0xd280_0540, // movz x0, #42
            0xd65f_03c0, // ret
        ];
        assert_eq!(run(&function, [1u64 << 40, 0, 0, 0, 0, 0]).0, 42);
        assert_eq!(run(&function, [1u64 << 39, 0, 0, 0, 0, 0]).0, 1);
    }

    #[test]
    fn lowers_branch_link_and_return() {
        let function = [
            0x9400_0003, // bl +12 -> offset 12
            0x9280_001e, // movn x30, #0 -> the host frame
            0xd65f_03c0, // ret -> returns to host
            0xd280_0540, // movz x0, #42
            0xd65f_03c0, // ret -> returns to offset 4
        ];
        let (result, context) = run(&function, [0; 6]);
        assert_eq!(result, 42);
        assert_eq!(context.registers[0], 42);
        assert_eq!(
            context.registers[30],
            crate::HOST_FRAME,
            "the body named the host frame, and the block hands it back unchanged"
        );
    }

    #[test]
    fn lowers_load_store_pair_with_pre_and_post_index_sp() {
        let function = [
            0xa9bf_07e0, // stp x0, x1, [sp, #-16]!
            0xa8c1_0fe2, // ldp x2, x3, [sp], #16
            0x8b03_0040, // add x0, x2, x3
            0xd65f_03c0, // ret
        ];
        let (result, context) = run(&function, [20, 22, 0, 0, 0, 0]);
        assert_eq!(result, 42);
        assert_eq!(context.registers[2], 20);
        assert_eq!(context.registers[3], 22);
    }

    #[test]
    fn refuses_branches_outside_the_function_body() {
        assert_eq!(
            translate_words(&[0x1400_0040, 0xd65f_03c0]), // b +256; ret
            Err(TranslationError::InvalidBranchTarget { target: 256 })
        );
        assert_eq!(
            translate_words(&[0x17ff_fffe, 0xd65f_03c0]), // b -8; ret
            Err(TranslationError::InvalidBranchTarget { target: -8 })
        );
        // A branch at the last word to one byte past the body.
        assert_eq!(
            translate_words(&[0xd65f_03c0, 0x1400_0001]), // ret; b +4
            Err(TranslationError::InvalidBranchTarget { target: 8 })
        );
    }

    /// A PLT-shaped stub: `adrp` names a page, `add` names the slot in it, `ldr`
    /// loads what the loader bound there, and `br` goes through the register.
    const PLT_STUB: [u32; 5] = [
        0xd000_0010,
        0x9100_6210,
        0xf940_0211,
        0xd61f_0220,
        0xd65f_03c0,
    ];

    fn stub_instructions() -> Vec<Arm64Instruction> {
        PLT_STUB
            .iter()
            .enumerate()
            .map(|(index, word)| arm64::decode(*word, index * 4).expect("stub decodes"))
            .collect()
    }

    #[test]
    fn resolves_a_plt_stub_through_its_got_slot() {
        let instructions = stub_instructions();
        let mut map = CodeMap::new();
        map.insert_slot(0x3018, 0x8000);
        assert_eq!(
            indirect_targets(&instructions, 0x1000, Some(&map)),
            Ok(std::collections::BTreeMap::from([(3, 0x8000)]))
        );
    }

    #[test]
    fn refuses_a_zero_got_slot_by_name() {
        let instructions = stub_instructions();
        let mut map = CodeMap::new();
        map.insert_slot(0x3018, 0);
        assert_eq!(
            indirect_targets(&instructions, 0x1000, Some(&map)),
            Err(TranslationError::UnresolvedCallTarget { slot: 0x3018 })
        );
    }

    #[test]
    fn refuses_a_slot_the_map_never_recorded() {
        let instructions = stub_instructions();
        let map = CodeMap::new();
        assert_eq!(
            indirect_targets(&instructions, 0x1000, Some(&map)),
            Err(TranslationError::UnresolvedCallTarget { slot: 0x3018 })
        );
    }

    #[test]
    fn leaves_a_branch_through_a_register_that_is_not_a_slot_unresolved() {
        let instructions = stub_instructions();
        let map = CodeMap::new();
        // `br x0`: nothing put a slot in x0.
        let instructions = vec![
            arm64::decode(0xd61f_0000, 0).expect("br x0"),
            instructions[4],
        ];
        // A `BR` that cannot be proven is dispatched, not refused: the lowering
        // ends the block by handing the register to the dispatcher, and the
        // dispatcher's entry rule is what makes that safe. A `BLR` still needs a
        // return address it can name, so it is still refused - which the next
        // test pins.
        assert_eq!(
            indirect_targets(&instructions, 0x1000, Some(&map)),
            Ok(std::collections::BTreeMap::new())
        );
    }

    #[test]
    fn a_branch_that_is_a_join_is_dispatched_rather_than_resolved_from_the_fall_through() {
        // The reviewer's probe. Two paths reach the `br` at 0x1018: the `b` at
        // 0x100c, which loaded x17 from the slot at 0x3018, and the fall-through
        // from 0x1010, which loaded it from 0x3000. The program branches to
        // 0x1030. A linear scan resolves from whichever load precedes the branch
        // in address order and jumps to 0x1040: a valid in-image target, no
        // refusal, no fault, the wrong function.
        let mut map = CodeMap::new();
        map.insert(
            0x1000,
            [
                0xd000_0010u32, // adrp x16, #0x3000
                0x9100_6210,    // add  x16, x16, #0x18
                0xf940_0211,    // ldr  x17, [x16]      -> 0x1030
                0x1400_0003,    // b    0x1018
                0xd000_0010,    // adrp x16, #0x3000
                0xf940_0211,    // ldr  x17, [x16]      -> 0x1040
                0xd61f_0220,    // br   x17
            ]
            .iter()
            .flat_map(|word| word.to_le_bytes())
            .collect(),
        )
        .expect("the body");
        map.insert(
            0x1030,
            [0xd280_0020u32, 0xd65f_03c0]
                .iter()
                .flat_map(|w| w.to_le_bytes())
                .collect(),
        )
        .expect("callee one");
        map.insert(
            0x1040,
            [0xd280_0040u32, 0xd65f_03c0]
                .iter()
                .flat_map(|w| w.to_le_bytes())
                .collect(),
        )
        .expect("callee two");
        map.insert_slot(0x3018, 0x1030);
        map.insert_slot(0x3000, 0x1040);

        // The on-demand path, which is where the reviewer found it: the unit is
        // the entry body, the `b` at 0x100c is a branch inside it, and the `br`
        // at 0x1018 is reached both by that branch and by the fall-through.
        //
        // A `br` that cannot be proven is dispatched, not refused: the block
        // ends by handing the register to the dispatcher, and the dispatcher's
        // entry rule is what makes that safe. What must not happen is the
        // analysis resolving it from the path that does not run, so the unit
        // translates and the branch stays unresolved.
        assert!(
            translate_from_map_on_demand(&map, 0x1000, 0, Options::default()).is_ok(),
            "the unit translates, with the branch dispatched rather than resolved"
        );
        assert_eq!(
            indirect_targets(
                &[
                    arm64::decode(0xd503_201f, 0).expect("nop"),
                    arm64::decode(0xd61f_0220, 0x18).expect("br x17"),
                ],
                0x1018,
                Some(&map)
            ),
            Ok(std::collections::BTreeMap::new()),
            "a join is not resolved from the fall-through path"
        );
    }

    #[test]
    fn a_resolved_target_the_unit_does_not_emit_is_refused_at_translation() {
        // The slot resolves to an address inside the body that is not a block
        // leader. A fixup to it cannot be patched, so the alternative is a
        // run-time backend failure; it is refused here instead.
        // On the on-demand path the unit is the entry body alone, so a slot that
        // resolves inside that body is emitted as a fixup rather than dispatched.
        // If the address is not one the unit emits, the fixup cannot be patched
        // and the failure would surface at run time as a backend failure.
        let mut map = plt_map(Some(0x1004));
        assert_eq!(
            translate_from_map_on_demand(&map, 0x1000, 0, Options::default()),
            Err(TranslationError::InvalidBranchTarget { target: 0x1004 }),
            "an address the unit does not emit is refused at translation time"
        );
        map.insert_slot(0x3018, 0x1010);
        assert!(
            translate_from_map_on_demand(&map, 0x1000, 0, Options::default()).is_ok(),
            "the same stub with a target the unit does emit still lowers"
        );
    }

    #[test]
    fn rejects_indirect_branches_and_calls() {
        assert_eq!(
            translate_words(&[0xd61f_0000, 0xd65f_03c0]), // br x0; ret
            Err(TranslationError::IndirectCall {
                mnemonic: "BR",
                register: 0,
                offset: 0,
            })
        );
        assert_eq!(
            translate_words(&[0xd63f_0020, 0xd65f_03c0]), // blr x1; ret
            Err(TranslationError::IndirectCall {
                mnemonic: "BLR",
                register: 1,
                offset: 0,
            })
        );
        // The refusal has to name the mnemonic and the register: a reader of the
        // error is looking at a body this engine cannot lower and needs to know
        // which instruction and which register to follow.
        let rendered = translate_words(&[0xd63f_0020, 0xd65f_03c0])
            .unwrap_err()
            .to_string();
        assert!(rendered.contains("BLR"), "{rendered}");
        assert!(rendered.contains("X1"), "{rendered}");
    }
}

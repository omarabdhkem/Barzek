//! Typed translation errors for decoding, validation, and backend dispatch.

use thiserror::Error;

/// Errors produced while translating or executing ARM64 code.
#[derive(Clone, Debug, Error, PartialEq, Eq)]
pub enum TranslationError {
    /// The guest raised an exception with an instruction.
    ///
    /// The engine does not answer the request; it surfaces it, so the caller
    /// decides what a supervisor call means. The kind and the immediate are the
    /// instruction's own operands.
    #[error("guest raised {kind:?} #{immediate}")]
    GuestException {
        /// Which exception instruction was executed.
        kind: crate::arm64::ExceptionKind,
        /// The 16-bit immediate the instruction carried.
        immediate: u16,
    },
    /// The decoder does not know this word: the engine cannot read it.
    ///
    /// This is the decoder's refusal and only the decoder's. A word the decoder
    /// accepted and the translator cannot emit is [`Self::NotLowered`], and the
    /// two are separate variants on purpose: they send a reader to different
    /// files, and a message that cannot tell them apart costs a morning.
    #[error("unsupported ARM64 instruction 0x{word:08x} at code offset {offset}")]
    UnsupportedInstruction {
        /// The raw 32-bit instruction word that was not accepted.
        word: u32,
        /// Byte offset of the instruction within the input.
        offset: usize,
    },
    /// The decoder read this word and the translator has no lowering for it.
    ///
    /// Distinct from [`Self::UnsupportedInstruction`] because it is a different
    /// problem with a different next step: the word is understood, the engine
    /// simply cannot emit it yet. The refusal names the word, where it sits, and
    /// which side refused it.
    #[error(
        "ARM64 instruction 0x{word:08x} at code offset {offset} decodes, but this translator has no lowering for it"
    )]
    NotLowered {
        /// The raw 32-bit instruction word the translator would not emit.
        word: u32,
        /// Byte offset of the instruction within the input.
        offset: usize,
    },
    /// The decoder read this word and the reference interpreter does not
    /// execute it.
    ///
    /// The third refusal, next to the decoder's and the translator's. It exists
    /// because a reader who is told "unsupported instruction" about a word the
    /// decoder accepts is sent to the decoder, which is the wrong file: the word
    /// is understood, and the interpreter - not the decoder, not the translator -
    /// is the side that stopped. Both of the instructions that reach it today
    /// have a lowering, so the translated path runs them and the interpreter
    /// does not, and a refusal that cannot say which side refused hides that
    /// difference.
    #[error(
        "ARM64 instruction 0x{word:08x} at code offset {offset} decodes, but the reference interpreter does not execute it"
    )]
    NotExecuted {
        /// The raw 32-bit instruction word the interpreter would not execute.
        word: u32,
        /// Byte offset of the instruction within the input.
        offset: usize,
    },
    /// The instruction is supported, but uses a register outside the
    /// documented subset.
    #[error("unsupported ARM64 register X{register} at code offset {offset}")]
    UnsupportedRegister {
        /// The register number (`0..=31`, where 31 means XZR/SP by encoding).
        register: u8,
        /// Byte offset of the instruction within the input.
        offset: usize,
    },
    /// The input ends in the middle of an instruction.
    #[error("truncated ARM64 instruction at code offset {offset}: {remaining} trailing byte(s)")]
    TruncatedInstruction {
        /// Byte offset where the truncated instruction begins.
        offset: usize,
        /// Number of trailing bytes that could not form a full instruction.
        remaining: usize,
    },
    /// The input was empty.
    #[error("ARM64 input is empty")]
    EmptyInput,
    /// A call or branch whose target is not an address this unit can enter:
    /// outside every body it holds, or misaligned.
    ///
    /// The message names what the engine knows - no body here - rather than
    /// calling the target invalid, which reads as "the program is malformed"
    /// when the truth is "the map has nothing at this address". The address is
    /// in the message because it is the thing a reader acts on.
    #[error("call or branch to 0x{target:x}, which this unit has no body for")]
    InvalidBranchTarget {
        /// Resolved target address in bytes.
        target: i64,
    },
    /// A direct call or branch whose target no region of the code map covers.
    ///
    /// The contract refuses this by name rather than executing it: the address
    /// is known to be outside the map at translation time, so it is a value the
    /// caller can act on, not a panic and not a jump.
    ///
    /// The sentence says the **map** and not the loader on purpose. A loader can
    /// have placed every segment of an image exactly where the file asked and
    /// still leave an address uncovered here, because the map is built from the
    /// bodies the image names - its symbols and its unwind tables - and an image
    /// that names none has no regions. Saying "outside every mapped region of the
    /// image" sent a reader to the loader, which was innocent, and cost a round
    /// trip to tell a mapping bug from a discovery gap. Those are different
    /// defects with different fixes: this one is discovery.
    #[error("call or branch to {target:#x}, which no region of the code map covers")]
    CallTargetOutsideImage {
        /// The address the call or branch names.
        target: u64,
    },

    /// A call or branch to an address inside a region that no body starts at.
    ///
    /// The address is inside the image and is not a place execution may enter:
    /// the map names bodies, and a body starts at the address a region begins
    /// at or at an instruction a call returns to. A computed branch can land
    /// anywhere, so this is refused by name. It is deliberately not a memory
    /// fault: nothing read the address, and saying that it did is a wrong
    /// answer about what went wrong.
    #[error(
        "call or branch to {target:#x}, which is inside a mapped region but is not where a body starts"
    )]
    NoBodyAtAddress {
        /// The address the call or branch names.
        target: u64,
    },
    /// A return whose `X30` names no instruction any call in the unit returns to.
    ///
    /// `X30 == HOST_FRAME` is the outermost return and is not this case.
    /// Anything else that resolves to no call site is a named refusal rather
    /// than a fallthrough, a silent exit to the host or a jump to zero.
    #[error("return to {target:#x}, which is not the instruction after any call in the unit")]
    UnresolvedReturnTarget {
        /// The address `X30` held.
        target: u64,
    },
    /// A branch or call through a register, which the engine cannot resolve.
    #[error(
        "indirect call `{mnemonic}` through X{register} at code offset {offset}: the engine cannot resolve a register target"
    )]
    IndirectCall {
        /// Mnemonic of the instruction (`BR` or `BLR`).
        mnemonic: &'static str,
        /// Register the branch goes through.
        register: u8,
        /// Byte offset of the instruction within the input.
        offset: usize,
    },
    /// A call through a GOT slot that the loader left zero.
    #[error(
        "indirect call through the GOT slot at 0x{slot:x}, which holds no address: the loader did not bind it, and lazy binding is refused rather than emulated"
    )]
    UnresolvedCallTarget {
        /// Address of the slot, as the caller can look it up.
        slot: u64,
    },
    /// A branch through a register whose value is outside the body being executed.
    #[error(
        "indirect call `{mnemonic}` through X{register} to 0x{target:x}, which is outside the body being executed"
    )]
    IndirectCallOutsideBody {
        /// Mnemonic of the instruction (`BR` or `BLR`).
        mnemonic: &'static str,
        /// Register the branch goes through.
        register: u8,
        /// Address the register held.
        target: u64,
    },
    /// The reference executor exhausted the caller-provided instruction budget.
    #[error("ARM64 execution exceeded max_steps={max_steps}")]
    StepBudgetExceeded {
        /// Maximum number of instructions the executor was allowed to run.
        max_steps: usize,
    },
    /// A guest load/store fell outside every mapped virtual-memory region.
    #[error("guest memory access out of bounds at 0x{address:x} for {width} byte(s)")]
    MemoryOutOfBounds {
        /// Guest virtual address of the access.
        address: u64,
        /// Access width in bytes.
        width: usize,
    },
    /// A virtual memory region has an invalid or overflowing range.
    #[error("invalid guest memory region at 0x{base:x} with size {size}")]
    InvalidMemoryRegion {
        /// Base guest virtual address of the region.
        base: u64,
        /// Region size in bytes.
        size: usize,
    },
    /// A caller-supplied stack pointer cannot be used for guest entry.
    #[error("invalid guest stack pointer 0x{address:x}: {reason}")]
    InvalidStackPointer {
        /// Guest virtual address the caller asked for.
        address: u64,
        /// Why the address cannot be used as the entry stack pointer.
        reason: &'static str,
    },
    /// Two guest virtual-memory regions overlap.
    #[error("guest memory regions overlap at 0x{address:x}")]
    OverlappingMemoryRegion {
        /// Guest virtual address where the overlap was detected.
        address: u64,
    },
    /// No translation backend could be loaded.
    #[error("translation backend unavailable: {reason}")]
    BackendUnavailable {
        /// Human-readable reason the backend could not be used.
        reason: String,
    },
    /// An external backend rejected the request.
    #[error("translation backend rejected the request with status {status}")]
    BackendRejected {
        /// Non-zero adapter status code.
        status: i32,
    },
    /// An external backend misbehaved or returned an invalid result.
    #[error("translation backend failure: {reason}")]
    BackendFailure {
        /// Human-readable failure detail.
        reason: String,
    },
}

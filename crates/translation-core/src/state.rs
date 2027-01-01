//! The guest state the engine hands between its parts.
//!
//! Everything here is part of a boundary: [`GuestContext`] is the block ABI the
//! translated code reads on entry and writes on return, and [`Nzcv`] and
//! [`GuestState`] are what the reference interpreter carries between steps. The
//! fault codes travel with the context because they are the values its `fault`
//! field takes.
//!
//! The frame the lowering emits is a different thing and stays with the
//! lowering: `SP_OFFSET`, `NZCV_OFFSET`, `CONTEXT_SLOT` and `register_offset`
//! describe bytes the emitted code addresses, not guest state a caller sees.

use crate::memory::GuestMemory;

/// Guest general-purpose registers, `X0..=X30`.
pub const GUEST_REGISTERS: usize = 31;

/// Fault code the block stores when it runs out of guest steps.
///
/// The block charges every executed instruction against
/// [`MAX_EXECUTION_STEPS`](crate::MAX_EXECUTION_STEPS) and leaves through the
/// same fault epilogue a memory fault uses, so the caller reports exhaustion
/// the way the interpreter does instead of running forever.
pub const STEP_BUDGET_FAULT: u64 = 2;

/// Fault code the block stores for a faulting guest access or branch target.
///
/// One code covers both because they are the same refusal to the guest: an
/// address it may not use. `STEP_BUDGET_FAULT` is 2 and the call-target fault
/// [`crate::CALL_TARGET_FAULT`] is 3.
pub const GUEST_MEMORY_FAULT: u64 = 1;

/// Fault code for an exception the guest raised with an instruction.
///
/// The block does not answer the request; it surfaces it and leaves, with the
/// immediate in [`GuestContext::exception`] and the register file as it stood.
/// The engine's caller decides what the request means.
pub const EXCEPTION_FAULT: u64 = 4;

/// Fault code for `BRK #imm`, a breakpoint the guest raised.
pub const BREAKPOINT_FAULT: u64 = 5;

/// Fault code for `HLT #imm`, a halt the guest raised.
pub const HALT_FAULT: u64 = 6;

/// Fault code for a `udf`, the permanently-undefined encoding.
///
/// Its own code rather than [`EXCEPTION_FAULT`], for the same reason `brk` and
/// `hlt` have theirs: a host maps these to different things, and a body that
/// carried alignment padding should be distinguishable from a guest that asked
/// the host for something.
pub const UNDEFINED_FAULT: u64 = 7;

/// Guest state the translated block reads on entry and writes on return.
///
/// The layout is part of the block ABI: the entry sequence takes the guest
/// stack pointer and flags from here, and the return sequence copies the whole
/// register file back into it.
#[repr(C)]
pub struct GuestContext {
    /// Guest `X0..=X30` on entry and on return.
    pub registers: [u64; GUEST_REGISTERS],
    /// Guest stack pointer.
    pub sp: u64,
    /// Guest condition flags in the low byte: `N=bit 3`, `Z=bit 2`, `C=bit 1`,
    /// `V=bit 0`. The remaining bits are written as zero on return.
    pub flags: u64,
    /// Non-zero once the block has to leave early: `1` for a guest memory or
    /// branch-target fault, [`STEP_BUDGET_FAULT`] for an exhausted step budget.
    pub fault: u64,
    /// Guest memory the block reads and writes through.
    pub memory: *mut GuestMemory,
    /// Guest steps the whole call chain may still execute.
    ///
    /// One budget for the chain, not one per entry: a block loads this on entry
    /// and writes the remainder back on exit, so a callee continues the
    /// allowance its caller had left instead of getting a fresh one. That is
    /// what makes a recursion which returns but never ends terminate, and it is
    /// the only bound on such a chain besides the guest stack guard.
    pub steps: u64,
    /// This guest thread's thread pointer, as `TPIDR_EL0` reads it.
    ///
    /// One value per guest thread, held here rather than in a host register, so
    /// two threads with two contexts have two pointers and a call boundary
    /// cannot lose it. The engine sets it when it starts a guest thread; guest
    /// code reads it and cannot move it. `R_AARCH64_TLS_TPREL64` is computed
    /// against this same value, so a fixture that reads the register and a
    /// relocation that writes an offset agree by construction.
    pub thread_pointer: u64,
    /// The immediate of the exception instruction that ended the block, when
    /// [`EXCEPTION_FAULT`], [`BREAKPOINT_FAULT`] or [`HALT_FAULT`] is set.
    /// Zero otherwise.
    pub exception: u64,
    /// The guest address of the exception instruction itself, when
    /// [`EXCEPTION_FAULT`], [`BREAKPOINT_FAULT`] or [`HALT_FAULT`] is set.
    ///
    /// Zero otherwise, and zero is a real address, so a host reads it only
    /// beside a fault code. An image with many `svc #0` sites has no way to say
    /// which one trapped from the immediate alone; this is the instruction that
    /// did, and a host that resumes past it adds four.
    pub exception_pc: u64,
    /// The guest address a fault happened at, when
    /// [`fault_address_valid`](Self::fault_address_valid) is 1.
    ///
    /// Zero when the fault carried no address, and zero is not the same as
    /// "faulted at address zero": the valid flag is what distinguishes them, so
    /// a caller that reads the address without checking it can be wrong in a way
    /// nobody sees.
    pub fault_address: u64,
    /// 1 when the fault that ended the block recorded an address.
    ///
    /// Which faults record one, and why the rest cannot:
    ///
    /// - a guest memory access reports the address it touched, and the memory
    ///   helpers record it before they report the fault, so it is the address
    ///   the guest used rather than one reconstructed afterwards;
    /// - the dispatcher reports the address a block handed back when that
    ///   address is outside every mapped region or inside one but at no body
    ///   start: a call, a tail call, a resolved indirect branch and a return all
    ///   arrive here, and the address is the one the guest branched to;
    /// - the entry guard does not, and neither does the fault stub a body falls
    ///   into when it runs off its end. Nothing has executed that names an
    ///   address in the first case, and in the second the guest ran off the end
    ///   of its own body rather than branching anywhere. An address here would
    ///   be one the engine made up, which is worse than none.
    ///
    /// A `br` or `blr` whose target the translation resolved is a jump it emits
    /// itself and never reaches the dispatcher. One that nothing resolved does:
    /// the block hands the register to the entry rule above, which is why a call
    /// through a null pointer is refused there, with the address the register
    /// held, rather than at translation. That is also why the address-less cases
    /// are the guards and not the branches a reader is most likely to be
    /// chasing.
    pub fault_address_valid: u64,
    /// The guest address this block was entered at.
    ///
    /// Every address the block emits is this value plus a compile-time offset:
    /// the target of an `adr` or `adrp`, the callee a call hands to the
    /// dispatcher, the return address a call writes into `X30`, the instruction
    /// `pc` recorded beside an exception, the fault site a body falls into, and
    /// the return addresses the unit's dispatch compares against. The translator
    /// knows only the offset, which is what lets one translation be entered at
    /// any address: the entry sets this field and the emitted code reads it.
    ///
    /// The value a block reads is the address it was entered at. For a unit that
    /// is the unit's entry, not the address of the body the site is in.
    ///
    /// Crate-visible rather than public: outside this crate the only ways to
    /// set it are [`GuestContext::entered_at`] and [`GuestContext::dispatched`],
    /// so a construction that has not thought about the address does not
    /// compile. Inside, the dispatcher is the one writer.
    pub(crate) pc: u64,
    /// The guest address of the instruction that faulted, when one did.
    ///
    /// Recorded by the block at each memory access as the block's entry plus
    /// the instruction's offset, so it stays position independent. It is the
    /// last field on purpose: the bridge stubs write `fault_address_valid` and
    /// `pc` at fixed offsets, and a field added in front of them moves both.
    pub fault_pc: u64,
    /// 1 when the block that last handed control back did so with a `ret`, and
    /// 0 when it did so with a branch or a call.
    ///
    /// The dispatcher ends a chain on a hand-back that names the root's own
    /// return address, and it reads this beside that address. The zero that says
    /// "the outermost `ret` returned to the host" is also an address a `blr` or
    /// `br` can name - a call through a null function pointer is exactly that -
    /// and from the value alone the two are the same number. With this flag the
    /// end of a chain is something the block says rather than something a zero
    /// implies, so a branch to an address no body starts at faults whether the
    /// address is zero or not.
    ///
    /// Written on every exit through the epilogue, so it describes the
    /// hand-back the dispatcher is holding and not an earlier one.
    pub returned: u64,
}

impl GuestContext {
    /// Where `pc` sits in the context, for the bridge stub that writes it.
    ///
    /// `pc` is private so that every construction says where the block is
    /// entered; the stub builds the context in machine code and needs the
    /// offset, and this is the offset rather than a second copy of the number.
    pub const PC_OFFSET: usize = std::mem::offset_of!(Self, pc);

    /// A context for a block this site enters itself, at `address`.
    ///
    /// The block computes every address it emits from the address it was entered
    /// at, so a context that names a different one runs a plausible wrong
    /// program: `pc` is private and there is no default, which is what makes
    /// every construction say which of the two cases it is.
    pub fn entered_at(address: u64) -> Self {
        Self {
            registers: [0; GUEST_REGISTERS],
            sp: 0,
            flags: 0,
            fault: 0,
            memory: std::ptr::null_mut(),
            steps: 0,
            thread_pointer: 0,
            exception: 0,
            exception_pc: 0,
            fault_address: 0,
            fault_pc: 0,
            fault_address_valid: 0,
            returned: 0,
            pc: address,
        }
    }

    /// A context the runtime dispatches into.
    ///
    /// [`run_chain`](crate::TranslationRuntime) assigns `pc` from the address it
    /// enters the block at, before the block runs, so nothing here can name one
    /// and a value written here would be dead. The name is the statement: this
    /// context is filled by the dispatcher, not by the caller.
    pub fn dispatched() -> Self {
        Self::entered_at(0)
    }
}

/// Architecturally visible ARM64 condition flags (`N`, `Z`, `C`, `V`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Nzcv {
    /// Negative flag (`N`): the last flag-setting result had bit 63 set.
    pub n: bool,
    /// Zero flag (`Z`): the last flag-setting result was zero.
    pub z: bool,
    /// Carry flag (`C`): unsigned carry/no-borrow from the last comparison.
    pub c: bool,
    /// Overflow flag (`V`): signed overflow from the last comparison.
    pub v: bool,
}

/// A guest state a reference execution starts from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GuestState {
    /// Guest `X0..=X30`.
    pub registers: [u64; 31],
    /// Guest stack pointer.
    pub sp: u64,
    /// Guest condition flags.
    pub flags: Nzcv,
}

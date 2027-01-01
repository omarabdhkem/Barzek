//! Bounds-checked guest virtual memory for the reference ARM64 executor.

use crate::TranslationError;

const DEFAULT_STACK_SIZE: usize = 64 * 1024;
const MAX_REGION_COUNT: usize = 64;
const MAX_REGION_SIZE: usize = 16 * 1024 * 1024;
const STACK_TOP: u64 = 0x7fff_0000_0000;

#[derive(Debug, Clone, PartialEq, Eq)]
struct Region {
    base: u64,
    bytes: Vec<u8>,
}

impl Region {
    /// One past the last address the region covers.
    fn end(&self) -> u64 {
        self.base + self.bytes.len() as u64
    }
}

/// A set of guest-addressed byte regions. Guest addresses are integer offsets;
/// no guest value is converted into or dereferenced as a host pointer.
/// How many stack-pointer writes the ring keeps.
pub(crate) const SP_WRITE_RING: usize = 32;

/// How many writes to the watched guest register the ring keeps.
pub(crate) const REGISTER_WRITE_RING: usize = 32;

/// The guest's memory, its vector register file, and the state a block reads
/// through the context: the exclusive monitor and the stack-pointer ring.
#[derive(Debug, Clone)]
pub struct GuestMemory {
    regions: Vec<Region>,
    stack_pointer: u64,
    /// The guest's thirty-two 128-bit vector registers.
    ///
    /// They live here rather than in `GuestContext` because the context is a
    /// struct every host constructs literally and every block mirrors in its
    /// frame: adding half a kilobyte to it would break every construction site
    /// and grow every block's frame for state most blocks never touch. The
    /// sandbox is already per-thread, already reachable from the context through
    /// the pointer a block loads for every memory access, and already where the
    /// guest's mutable state that is not a general register lives.
    pub(crate) vector_registers: [[u8; 16]; 32],
    // Host helper entry points used by translated memory accesses. They live
    // in the per-process sandbox rather than in cached translated code, so a
    // translated block stays process-independent.
    pub(crate) read_memory_bridge: usize,
    pub(crate) write_memory_bridge: usize,
    // Width-specific entry points for byte, halfword, and word accesses.
    pub(crate) read_memory_bridge8: usize,
    pub(crate) read_memory_bridge16: usize,
    pub(crate) read_memory_bridge32: usize,
    pub(crate) write_memory_bridge8: usize,
    pub(crate) write_memory_bridge16: usize,
    pub(crate) write_memory_bridge32: usize,
    // The sixteen-byte pair, which passes the address of a frame scratch rather
    // than a value: a register holds eight bytes and a guest element can be
    // sixteen.
    pub(crate) read_memory_bridge16b: usize,
    pub(crate) write_memory_bridge16b: usize,
    /// The unsigned saturating shift, called once per instruction rather than
    /// emitted lane by lane: see `translator::vector_unsigned_shift_helper`.
    pub(crate) vector_shift_bridge: usize,
    /// The address of the scalar conversion helper, for the sandbox to call.
    pub(crate) fp_convert_bridge: usize,
    /// `ADDP`, `UMINP` and `ORN`, called once per instruction: see
    /// `translator::vector_pairwise_helper`.
    pub(crate) vector_pairwise_bridge: usize,
    /// `LDADD` and its ordered forms: see `translator::atomic_load_add_helper`.
    pub(crate) atomic_bridge: usize,
    // The exclusive pair. Two entry points rather than one per width: the width
    // travels in a frame slot, because the monitor is about the address and
    // eight width-specific stubs would be eight copies of the same three
    // instructions.
    pub(crate) read_exclusive_bridge: usize,
    pub(crate) write_exclusive_bridge: usize,
    /// The entry point that records a write to the guest's stack pointer.
    pub(crate) record_sp_write_bridge: usize,
    /// The last stack-pointer writes, newest last.
    ///
    /// A fixed ring, no allocation: a frame that moves by the wrong amount
    /// shows up here as the instruction that moved it and the value it moved
    /// to, which a sample at a unit boundary cannot see.
    sp_writes: [(u64, u64); SP_WRITE_RING],
    sp_write_next: usize,
    sp_write_len: usize,
    /// Whether the ring records at all. Off, the record is one branch.
    sp_writes_enabled: bool,
    /// The entry point that records a write to the watched guest register.
    pub(crate) record_register_write_bridge: usize,
    /// The last writes to the watched guest register, newest last.
    ///
    /// Which register is watched is a choice made when the blocks are
    /// translated, so a run that watches nothing carries no record and this
    /// ring stays empty. A host asks a register a question a frame dump cannot
    /// answer: which instruction left this value in it.
    register_writes: [(u64, u64); REGISTER_WRITE_RING],
    register_write_next: usize,
    register_write_len: usize,
    /// The address a load-exclusive most recently took the guest's monitor on.
    ///
    /// One guest thread has one monitor, so one slot is the whole of it. A store
    /// to that address clears it, and a store-exclusive succeeds only while it
    /// is still held there.
    monitor: Option<u64>,
}

/// Two sandboxes are equal when their guest state is equal.
///
/// The stack-pointer ring is deliberately not part of this: it is a diagnostic
/// the lowering writes and the interpreter does not, so comparing it would
/// compare instrumentation rather than what the guest can observe. Everything a
/// guest can read - the regions, the stack pointer, the vector file and the
/// exclusive monitor - is compared.
impl PartialEq for GuestMemory {
    fn eq(&self, other: &Self) -> bool {
        self.regions == other.regions
            && self.stack_pointer == other.stack_pointer
            && self.vector_registers == other.vector_registers
            && self.monitor == other.monitor
    }
}

impl Eq for GuestMemory {}

impl GuestMemory {
    /// Create a sandbox with a zeroed 64 KiB stack.
    pub fn new() -> Result<Self, TranslationError> {
        Self::with_stack(DEFAULT_STACK_SIZE)
    }

    /// Create a sandbox with a zeroed stack of `stack_size` bytes.
    pub fn with_stack(stack_size: usize) -> Result<Self, TranslationError> {
        let stack_base = STACK_TOP.checked_sub(stack_size as u64).ok_or(
            TranslationError::InvalidMemoryRegion {
                base: STACK_TOP,
                size: stack_size,
            },
        )?;
        let (read_memory_bridge, write_memory_bridge) =
            crate::translator::memory_bridge_addresses();
        let (
            [
                read_memory_bridge8,
                read_memory_bridge16,
                read_memory_bridge32,
            ],
            [
                write_memory_bridge8,
                write_memory_bridge16,
                write_memory_bridge32,
            ],
        ) = crate::translator::sized_memory_bridge_addresses();
        let (read_memory_bridge16b, write_memory_bridge16b) =
            crate::translator::sixteen_byte_bridge_addresses();
        let (read_exclusive_bridge, write_exclusive_bridge) =
            crate::translator::exclusive_bridge_addresses();
        let record_sp_write_bridge = crate::translator::record_sp_write_bridge_address();
        let record_register_write_bridge =
            crate::translator::record_register_write_bridge_address();
        let mut memory = Self {
            regions: Vec::new(),
            stack_pointer: STACK_TOP,
            vector_registers: [[0u8; 16]; 32],
            read_memory_bridge,
            write_memory_bridge,
            read_memory_bridge8,
            read_memory_bridge16,
            read_memory_bridge32,
            write_memory_bridge8,
            write_memory_bridge16,
            write_memory_bridge32,
            read_memory_bridge16b,
            write_memory_bridge16b,
            vector_shift_bridge: crate::translator::vector_shift_bridge_address(),
            fp_convert_bridge: crate::translator::fp_convert_bridge_address(),
            vector_pairwise_bridge: crate::translator::vector_pairwise_bridge_address(),
            atomic_bridge: crate::translator::atomic_load_add_bridge_address(),
            read_exclusive_bridge,
            write_exclusive_bridge,
            record_sp_write_bridge,
            sp_writes: [(0, 0); SP_WRITE_RING],
            sp_write_next: 0,
            sp_write_len: 0,
            sp_writes_enabled: true,
            record_register_write_bridge,
            register_writes: [(0, 0); REGISTER_WRITE_RING],
            register_write_next: 0,
            register_write_len: 0,
            monitor: None,
        };
        memory.map_region(stack_base, vec![0; stack_size])?;
        Ok(memory)
    }

    /// Add a zero-initialized guest memory region.
    pub fn map_zeroed(&mut self, base: u64, size: usize) -> Result<(), TranslationError> {
        self.map_region(base, vec![0; size])
    }

    /// Add a guest memory region initialized with `bytes`.
    pub fn map_region(&mut self, base: u64, bytes: Vec<u8>) -> Result<(), TranslationError> {
        let size = bytes.len();
        let end = base.checked_add(size as u64);
        if size == 0
            || size > MAX_REGION_SIZE
            || self.regions.len() >= MAX_REGION_COUNT
            || end.is_none()
        {
            return Err(TranslationError::InvalidMemoryRegion { base, size });
        }
        let end = end.expect("validated above");
        for region in &self.regions {
            let region_end = region.base + region.bytes.len() as u64;
            if base < region_end && region.base < end {
                return Err(TranslationError::OverlappingMemoryRegion {
                    address: base.max(region.base),
                });
            }
        }
        self.regions.push(Region { base, bytes });
        self.regions.sort_unstable_by_key(|region| region.base);
        Ok(())
    }

    /// Remove a range from the guest's address space.
    ///
    /// The range becomes a hole rather than a copy of zeros: a later access to
    /// it faults, which is the whole point. A guest that frees a buffer and
    /// keeps using it has to fail here the way it would fail on a kernel, or
    /// the engine hides exactly the class of bug `munmap` exists to expose.
    ///
    /// A partial unmap leaves the rest of the mapping in place: the region is
    /// split around the hole, not shortened. The range must be fully mapped -
    /// the syscall's own rule is that a range containing an unmapped page fails
    /// rather than succeeding halfway - so a gap inside the range is refused.
    pub fn unmap(&mut self, base: u64, size: usize) -> Result<(), TranslationError> {
        let invalid = TranslationError::InvalidMemoryRegion { base, size };
        if size == 0 {
            return Err(invalid);
        }
        let end = base
            .checked_add(size as u64)
            .ok_or(TranslationError::InvalidMemoryRegion { base, size })?;
        // Every byte of the range has to belong to a region, and the regions
        // have to cover it without a hole of their own.
        let mut cursor = base;
        while cursor < end {
            let Some(region) = self
                .regions
                .iter()
                .find(|region| region.base <= cursor && cursor < region.end())
            else {
                return Err(invalid);
            };
            cursor = region.end().min(end);
        }
        let mut rebuilt: Vec<Region> = Vec::with_capacity(self.regions.len() + 1);
        for region in std::mem::take(&mut self.regions) {
            let region_end = region.end();
            if region_end <= base || region.base >= end {
                rebuilt.push(region);
                continue;
            }
            if region.base < base {
                let head = (base - region.base) as usize;
                rebuilt.push(Region {
                    base: region.base,
                    bytes: region.bytes[..head].to_vec(),
                });
            }
            if region_end > end {
                let tail = (end - region.base) as usize;
                rebuilt.push(Region {
                    base: end,
                    bytes: region.bytes[tail..].to_vec(),
                });
            }
        }
        if rebuilt.len() > MAX_REGION_COUNT {
            return Err(invalid);
        }
        self.regions = rebuilt;
        self.regions.sort_unstable_by_key(|region| region.base);
        Ok(())
    }

    /// Initial ARM64 SP, aligned to 16 bytes.
    pub fn stack_pointer(&self) -> u64 {
        self.stack_pointer
    }

    /// Set the SP the guest starts from, for a caller that has already laid
    /// out its own stack frame.
    ///
    /// A caller that never calls this gets the default unchanged: the top of
    /// the zeroed stack. A value has to be 16-byte aligned, as the ABI
    /// requires at a function entry, and inside a mapped region, so the first
    /// push cannot land in unmapped guest memory.
    pub fn set_stack_pointer(&mut self, sp: u64) -> Result<(), TranslationError> {
        if !sp.is_multiple_of(16) {
            return Err(TranslationError::InvalidStackPointer {
                address: sp,
                reason: "not 16-byte aligned",
            });
        }
        let mapped = self
            .regions
            .iter()
            .any(|region| sp >= region.base && sp <= region.base + region.bytes.len() as u64);
        if !mapped {
            return Err(TranslationError::InvalidStackPointer {
                address: sp,
                reason: "outside every mapped region",
            });
        }
        self.stack_pointer = sp;
        Ok(())
    }

    /// Read-only view of the mapped regions as `(base, bytes)` pairs, for
    /// tooling that needs the exact initial guest image.
    pub fn regions(&self) -> impl Iterator<Item = (u64, &[u8])> {
        self.regions
            .iter()
            .map(|region| (region.base, region.bytes.as_slice()))
    }

    /// One guest vector register, as its sixteen bytes.
    pub fn vector_register(&self, index: usize) -> [u8; 16] {
        self.vector_registers[index]
    }

    /// Write one guest vector register.
    pub fn set_vector_register(&mut self, index: usize, value: [u8; 16]) {
        self.vector_registers[index] = value;
    }

    /// Read one little-endian 64-bit guest value.
    pub fn read_u64(&self, address: u64) -> Result<u64, TranslationError> {
        let (region, offset) = self.resolve(address, 8)?;
        let bytes: [u8; 8] = self.regions[region].bytes[offset..offset + 8]
            .try_into()
            .expect("range was checked");
        Ok(u64::from_le_bytes(bytes))
    }

    /// Write one little-endian 64-bit guest value.
    pub fn write_u64(&mut self, address: u64, value: u64) -> Result<(), TranslationError> {
        // Every store funnels through here or `write_width`, and either one to
        // the monitored address ends the exclusive window.
        if self.monitor == Some(address) {
            self.monitor = None;
        }
        let (region, offset) = self.resolve(address, 8)?;
        self.regions[region].bytes[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
        Ok(())
    }

    /// Read a little-endian guest value of `width` bytes, zero-extended.
    pub fn read_width(&self, address: u64, width: u64) -> Result<u64, TranslationError> {
        if !matches!(width, 1 | 2 | 4 | 8) {
            return Err(TranslationError::MemoryOutOfBounds {
                address,
                width: width as usize,
            });
        }
        let (region, offset) = self.resolve(address, width as usize)?;
        let mut bytes = [0u8; 8];
        let end = offset + width as usize;
        bytes[..width as usize].copy_from_slice(&self.regions[region].bytes[offset..end]);
        Ok(u64::from_le_bytes(bytes))
    }

    /// Record that the instruction at `pc` moved the guest's stack pointer to
    /// `sp`.
    pub(crate) fn record_sp_write(&mut self, pc: u64, sp: u64) {
        if !self.sp_writes_enabled {
            return;
        }
        self.sp_writes[self.sp_write_next] = (pc, sp);
        self.sp_write_next = (self.sp_write_next + 1) % SP_WRITE_RING;
        self.sp_write_len = (self.sp_write_len + 1).min(SP_WRITE_RING);
    }

    /// Turn the stack-pointer ring on or off. It is on by default: a host
    /// chasing a frame bug should not have to remember to enable it.
    pub fn set_stack_pointer_recording(&mut self, enabled: bool) {
        self.sp_writes_enabled = enabled;
        if !enabled {
            self.sp_write_next = 0;
            self.sp_write_len = 0;
        }
    }

    /// The stack-pointer writes recorded so far, oldest first.
    ///
    /// A host prints this on a fault or a refusal: the newest entry is the
    /// instruction that left the pointer where the faulting access found it.
    pub fn stack_pointer_history(&self) -> Vec<(u64, u64)> {
        let start = (self.sp_write_next + SP_WRITE_RING - self.sp_write_len) % SP_WRITE_RING;
        (0..self.sp_write_len)
            .map(|index| self.sp_writes[(start + index) % SP_WRITE_RING])
            .collect()
    }

    /// Record that the instruction at `pc` left `value` in the watched register.
    pub(crate) fn record_register_write(&mut self, pc: u64, value: u64) {
        self.register_writes[self.register_write_next] = (pc, value);
        self.register_write_next = (self.register_write_next + 1) % REGISTER_WRITE_RING;
        self.register_write_len = (self.register_write_len + 1).min(REGISTER_WRITE_RING);
    }

    /// The writes to the watched register recorded so far, oldest first.
    pub fn register_history(&self) -> Vec<(u64, u64)> {
        let start = (self.register_write_next + REGISTER_WRITE_RING - self.register_write_len)
            % REGISTER_WRITE_RING;
        (0..self.register_write_len)
            .map(|index| self.register_writes[(start + index) % REGISTER_WRITE_RING])
            .collect()
    }

    /// Forget the writes recorded so far, so a second run starts clean.
    pub fn clear_register_history(&mut self) {
        self.register_write_next = 0;
        self.register_write_len = 0;
    }

    /// Load `width` bytes and take the guest's exclusive monitor on the address.
    pub(crate) fn read_exclusive(
        &mut self,
        address: u64,
        width: u64,
    ) -> Result<u64, TranslationError> {
        let value = self.read_width(address, width)?;
        self.monitor = Some(address);
        Ok(value)
    }

    /// Store `width` bytes if the monitor is still on `address`.
    ///
    /// Zero means the store landed, one means it did not. The monitor is cleared
    /// either way, which is what the architecture says a store-exclusive does
    /// with it.
    pub(crate) fn write_exclusive(
        &mut self,
        address: u64,
        width: u64,
        value: u64,
    ) -> Result<u64, TranslationError> {
        let held = self.monitor == Some(address);
        self.monitor = None;
        if !held {
            return Ok(1);
        }
        self.write_width(address, width, value)?;
        Ok(0)
    }

    /// Write the low `width` bytes of `value` as a little-endian guest value.
    pub fn write_width(
        &mut self,
        address: u64,
        width: u64,
        value: u64,
    ) -> Result<(), TranslationError> {
        // Any store to the monitored address ends the exclusive window, which
        // is what makes a store between a load-exclusive and a store-exclusive
        // fail the second.
        if self.monitor == Some(address) {
            self.monitor = None;
        }
        if !matches!(width, 1 | 2 | 4 | 8) {
            return Err(TranslationError::MemoryOutOfBounds {
                address,
                width: width as usize,
            });
        }
        let (region, offset) = self.resolve(address, width as usize)?;
        let bytes = value.to_le_bytes();
        let end = offset + width as usize;
        self.regions[region].bytes[offset..end].copy_from_slice(&bytes[..width as usize]);
        Ok(())
    }

    fn resolve(&self, address: u64, width: usize) -> Result<(usize, usize), TranslationError> {
        let end = address.checked_add(width as u64);
        for (index, region) in self.regions.iter().enumerate() {
            let region_end = region.base + region.bytes.len() as u64;
            if address >= region.base && end.is_some_and(|end| end <= region_end) {
                return Ok((index, (address - region.base) as usize));
            }
        }
        Err(TranslationError::MemoryOutOfBounds { address, width })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_vector_registers_start_zeroed_and_are_per_sandbox() {
        let mut memory = GuestMemory::new().expect("guest memory");
        assert_eq!(memory.vector_register(0), [0u8; 16], "they start zeroed");
        memory.set_vector_register(0, [0xab; 16]);
        assert_eq!(memory.vector_register(0), [0xab; 16]);
        assert_eq!(
            memory.vector_register(1),
            [0u8; 16],
            "writing one leaves the others alone"
        );
        let other = GuestMemory::new().expect("guest memory");
        assert_eq!(
            other.vector_register(0),
            [0u8; 16],
            "and a second sandbox has its own"
        );
    }

    #[test]
    fn a_caller_can_set_the_entry_stack_pointer_and_the_default_is_unchanged() {
        let mut memory = GuestMemory::new().expect("guest memory");
        assert_eq!(
            memory.stack_pointer(),
            STACK_TOP,
            "the default stays the top of the stack"
        );
        memory
            .set_stack_pointer(STACK_TOP - 0x100)
            .expect("an aligned address inside the stack is usable");
        assert_eq!(memory.stack_pointer(), STACK_TOP - 0x100);
    }

    #[test]
    fn a_stack_pointer_the_guest_could_not_use_is_refused() {
        let mut memory = GuestMemory::new().expect("guest memory");
        // Misaligned: the ABI requires 16-byte alignment at an entry.
        let misaligned = memory.set_stack_pointer(STACK_TOP - 0x108);
        assert!(
            matches!(
                misaligned,
                Err(TranslationError::InvalidStackPointer { .. })
            ),
            "a misaligned entry SP must be refused, got {misaligned:?}"
        );
        // Unmapped: below the stack and inside no region.
        let unmapped = memory.set_stack_pointer(0x1000);
        assert!(
            matches!(unmapped, Err(TranslationError::InvalidStackPointer { .. })),
            "an unmapped entry SP must be refused, got {unmapped:?}"
        );
        assert_eq!(
            memory.stack_pointer(),
            STACK_TOP,
            "a refused value leaves the default in place"
        );
    }

    #[test]
    fn memory_regions_are_bounds_checked_and_little_endian() {
        let mut memory = GuestMemory::new().unwrap();
        memory.map_region(0x1000, vec![0; 8]).unwrap();
        memory.write_u64(0x1000, 0x0123_4567_89ab_cdef).unwrap();
        assert_eq!(memory.read_u64(0x1000), Ok(0x0123_4567_89ab_cdef));
        assert!(matches!(
            memory.read_u64(0x1001),
            Err(TranslationError::MemoryOutOfBounds { .. })
        ));
    }

    #[test]
    fn an_unmapped_range_becomes_a_hole_and_the_rest_stays_mapped() {
        // The point of an unmap is that the removed range faults and the kept
        // range does not: a model that zeroes the range instead would let a
        // guest read a freed buffer and see nothing wrong.
        let mut memory = GuestMemory::new().expect("memory");
        memory.map_zeroed(0x4000, 0x100).expect("a region");
        memory
            .write_u64(0x4000, 0x1111_2222_3333_4444)
            .expect("write the head");
        memory
            .write_u64(0x4080, 0x5555_6666_7777_8888)
            .expect("write the tail");
        memory.unmap(0x4040, 0x40).expect("unmap the middle");
        assert_eq!(
            memory.read_u64(0x4000).expect("the head is still mapped"),
            0x1111_2222_3333_4444
        );
        assert_eq!(
            memory.read_u64(0x4080).expect("the tail is still mapped"),
            0x5555_6666_7777_8888
        );
        assert!(
            memory.read_u64(0x4040).is_err(),
            "the removed range must fault on a read"
        );
        assert!(
            memory.write_u64(0x4040, 1).is_err(),
            "the removed range must fault on a write"
        );
        // The last byte of the hole and the first byte after it, so the
        // boundary is the one the caller asked for and not one byte off.
        assert!(
            memory.read_u64(0x4078).is_err(),
            "the last byte of the hole"
        );
        assert!(memory.read_u64(0x4080).is_ok(), "the first byte after it");
    }

    #[test]
    fn an_unmap_can_span_two_adjacent_regions_and_a_gap_is_refused() {
        let mut memory = GuestMemory::new().expect("memory");
        memory.map_zeroed(0x4000, 0x40).expect("the first region");
        memory.map_zeroed(0x4040, 0x40).expect("the second region");
        memory
            .unmap(0x4020, 0x40)
            .expect("a range covering both regions' shared edge");
        assert!(memory.read_u64(0x4010).is_ok(), "the first region's head");
        assert!(memory.read_u64(0x4030).is_err(), "the hole");
        assert!(memory.read_u64(0x4060).is_ok(), "the second region's tail");

        // A range with an unmapped page inside it fails rather than removing
        // the half it can: the syscall answers the same way.
        let mut memory = GuestMemory::new().expect("memory");
        memory.map_zeroed(0x4000, 0x40).expect("the first region");
        memory.map_zeroed(0x4080, 0x40).expect("the second region");
        assert!(
            memory.unmap(0x4000, 0x80).is_err(),
            "a gap inside the range is refused"
        );
        assert!(
            memory.read_u64(0x4000).is_ok(),
            "a refused unmap leaves the memory as it was"
        );
        assert!(memory.unmap(0x4000, 0).is_err(), "a zero length is refused");
        assert!(
            memory.unmap(0x8000, 8).is_err(),
            "a range outside every region is refused"
        );
    }

    #[test]
    fn rejects_overlapping_regions_and_address_overflow() {
        let mut memory = GuestMemory::new().unwrap();
        memory.map_region(0x1000, vec![0; 8]).unwrap();
        assert!(matches!(
            memory.map_region(0x1004, vec![0; 8]),
            Err(TranslationError::OverlappingMemoryRegion { .. })
        ));
        assert!(matches!(
            memory.map_region(u64::MAX - 2, vec![0; 8]),
            Err(TranslationError::InvalidMemoryRegion { .. })
        ));
    }
}

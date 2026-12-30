//! Bodies the run discovered, beside the ones the image declared.
//!
//! A code map is built from what an image says about itself - its symbols and
//! its unwind tables. A musl static binary says almost nothing: `busybox.static`
//! carries twenty FDE ranges in `0x2e8` bytes of table, and a 6.1K program built
//! against the same libc carries one. A sweep of the executable segment from the
//! entry point does not close that gap either - it found 72 bodies, 0.26% of the
//! segment, because everything else in a musl static program is behind a pointer.
//!
//! So a body is discovered where the guest actually goes: when it branches or
//! calls to an address no declared body covers, the words there are code whether
//! or not anything named them. This module is that table and the rules for
//! filling it. It is deliberately **not** part of [`CodeMap`]: a reader who takes
//! a map and counts its bodies must get the image's answer, not a number that
//! depends on what ran.
//!
//! See `docs/LAZY-DISCOVERY.md` for the design and the measurement behind it.

use std::collections::BTreeMap;

use crate::arm64::{Arm64Instruction, decode};
use crate::code_map::CodeMap;
use crate::memory::GuestMemory;

/// Where a body came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Provenance {
    /// A symbol or an FDE named this address: the image says it is a body.
    Declared,
    /// The guest branched here and nothing named it. `capped` says the decode
    /// stopped at the length limit rather than at a terminator, which means the
    /// body has no valid end and running past it must fault.
    Discovered {
        /// The decode reached the word limit without a terminator.
        capped: bool,
    },
}

/// How many words a discovered body may run to.
///
/// Generous for a basic-block chain and finite. A body that reaches it has no
/// valid end, and [`Provenance::Discovered`] says so, because a body that ran to
/// the cap is evidence that the target was not a body start at all.
pub const DISCOVERY_WORD_CAP: usize = 4096;

/// A body the run found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiscoveredBody {
    /// The words, as they were in guest memory when the body was discovered.
    pub bytes: Vec<u8>,
    /// Whether the decode stopped at the cap rather than at a terminator.
    pub capped: bool,
}

impl DiscoveredBody {
    /// The provenance of this body.
    pub fn provenance(&self) -> Provenance {
        Provenance::Discovered {
            capped: self.capped,
        }
    }
}

/// Why a target did not become a discovered body.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiscoveryRefusal {
    /// The target is not inside any region the guest was given. Discovery reads
    /// what the guest has; it does not invent memory.
    OutsideEveryRegion,
    /// The target is inside a region that a declared body already covers, and
    /// the image says that address is not a body start. The run cannot overrule
    /// the image.
    InsideADeclaredBody,
    /// The first word at the target is not an instruction, so the target was not
    /// code. Nothing is created: an empty body would be a map entry claiming a
    /// data address is code, which is worse than the refusal it replaced.
    FirstWordIsNotAnInstruction,
}

impl std::fmt::Display for DiscoveryRefusal {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::OutsideEveryRegion => {
                write!(
                    formatter,
                    "no region the guest was given covers this address"
                )
            }
            Self::InsideADeclaredBody => write!(
                formatter,
                "the image covers this address and does not start a body here"
            ),
            Self::FirstWordIsNotAnInstruction => {
                write!(
                    formatter,
                    "the first word at this address is not an instruction"
                )
            }
        }
    }
}

impl std::error::Error for DiscoveryRefusal {}

/// The bodies a run discovered, keyed by the address they start at.
///
/// Held beside a [`CodeMap`] rather than inside it. Every address names at most
/// one body across the two tables, and a declaration always beats a discovery.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct DiscoveredBodies {
    bodies: BTreeMap<u64, DiscoveredBody>,
}

impl DiscoveredBodies {
    /// An empty table.
    pub fn new() -> Self {
        Self::default()
    }

    /// The discovered body starting at `address`, if there is one.
    pub fn get(&self, address: u64) -> Option<&DiscoveredBody> {
        self.bodies.get(&address)
    }

    /// The addresses this table holds, in order.
    pub fn addresses(&self) -> impl Iterator<Item = u64> + '_ {
        self.bodies.keys().copied()
    }

    /// How many bodies the run discovered.
    pub fn len(&self) -> usize {
        self.bodies.len()
    }

    /// Whether the run discovered nothing.
    pub fn is_empty(&self) -> bool {
        self.bodies.is_empty()
    }

    /// Drop every discovered body whose bytes overlap `[start, end)`.
    ///
    /// This is where invalidation goes: a guest write to code has to drop the
    /// discovered bodies it covers as well as the declared ones, and the
    /// discovered ones are the harder half because nothing outside the run knows
    /// they exist. The range is the one the guest wrote, in guest addresses.
    pub fn drop_overlapping(&mut self, start: u64, end: u64) {
        self.bodies
            .retain(|address, body| address + body.bytes.len() as u64 <= start || *address >= end);
    }

    /// Discover the body a branch to `target` enters, if there is one.
    ///
    /// Idempotent: a target already in the table returns what is there. A target
    /// inside a declared body is a refusal, not a second entry - the image says
    /// that address is not a body start and the run cannot overrule it. A body
    /// ends at whichever of these comes first: a terminator, an address that is
    /// already a body start in either table, a word the decoder refuses, or
    /// [`DISCOVERY_WORD_CAP`].
    pub fn discover(
        &mut self,
        declared: &CodeMap,
        memory: &GuestMemory,
        target: u64,
    ) -> Result<&DiscoveredBody, DiscoveryRefusal> {
        if self.bodies.contains_key(&target) {
            return Ok(self.bodies.get(&target).expect("just checked"));
        }
        if declared.body_at(target).is_some() {
            return Err(DiscoveryRefusal::InsideADeclaredBody);
        }
        if declared.contains(target) {
            // Inside a declared region and not at its start: the image covers the
            // address and says no body begins here.
            return Err(DiscoveryRefusal::InsideADeclaredBody);
        }

        let mut words: Vec<u8> = Vec::new();
        let mut address = target;
        let mut capped = false;
        loop {
            if words.len() / 4 == DISCOVERY_WORD_CAP {
                capped = true;
                break;
            }
            let Ok(word) = memory.read_width(address, 4) else {
                if words.is_empty() {
                    // Nothing readable at the target itself: the guest was never
                    // given this address.
                    return Err(DiscoveryRefusal::OutsideEveryRegion);
                }
                // Ran past the end of the region the guest was given. The body
                // ends at the last word that was readable.
                break;
            };
            let word = word as u32;
            let Ok(instruction) = decode(word, words.len()) else {
                if words.is_empty() {
                    return Err(DiscoveryRefusal::FirstWordIsNotAnInstruction);
                }
                break;
            };
            words.extend_from_slice(&word.to_le_bytes());
            address += 4;
            // An address that is already a body start is the end of this body:
            // the decode has overrun into another one.
            if declared.body_at(address).is_some() || self.bodies.contains_key(&address) {
                break;
            }
            if ends_the_body(instruction) {
                break;
            }
        }

        if words.is_empty() {
            return Err(DiscoveryRefusal::FirstWordIsNotAnInstruction);
        }
        self.bodies.insert(
            target,
            DiscoveredBody {
                bytes: words,
                capped,
            },
        );
        Ok(self.bodies.get(&target).expect("just inserted"))
    }
}

/// Whether an instruction ends the body it is in.
fn ends_the_body(instruction: Arm64Instruction) -> bool {
    matches!(
        instruction,
        Arm64Instruction::Return
            | Arm64Instruction::Branch { .. }
            | Arm64Instruction::BranchRegister { .. }
            | Arm64Instruction::BranchLinkRegister { .. }
            | Arm64Instruction::Exception { .. }
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const RET: u32 = 0xd65f_03c0;
    const NOP: u32 = 0xd503_201f;
    const MOV_W0_ZERO: u32 = 0x5280_0000;
    /// `b .+8`: leaves the body.
    const BRANCH_FORWARD: u32 = 0x1400_0002;
    /// A word the decoder refuses.
    const NOT_AN_INSTRUCTION: u32 = 0x0420_e3e7;

    fn bytes(words: &[u32]) -> Vec<u8> {
        words.iter().flat_map(|word| word.to_le_bytes()).collect()
    }

    /// Guest memory with one region at `base` holding `words`.
    fn memory_with(base: u64, words: &[u32]) -> GuestMemory {
        let mut memory = GuestMemory::new().expect("guest memory");
        memory
            .map_region(base, bytes(words))
            .expect("mapping the region");
        memory
    }

    fn declared(bodies: &[(u64, &[u32])]) -> CodeMap {
        let mut map = CodeMap::new();
        for (address, words) in bodies {
            map.insert(*address, bytes(words)).expect("declared body");
        }
        map
    }

    #[test]
    fn a_branch_target_in_no_declared_body_becomes_a_body_that_ends_at_its_return() {
        let memory = memory_with(0x1000, &[MOV_W0_ZERO, NOP, RET, NOP]);
        let map = declared(&[]);
        let mut discovered = DiscoveredBodies::new();

        let body = discovered
            .discover(&map, &memory, 0x1000)
            .expect("the target is code");
        assert_eq!(
            body.bytes,
            bytes(&[MOV_W0_ZERO, NOP, RET]),
            "the body runs to the return and no further"
        );
        assert_eq!(body.provenance(), Provenance::Discovered { capped: false });
    }

    #[test]
    fn discovering_the_same_target_twice_is_one_body() {
        let memory = memory_with(0x1000, &[MOV_W0_ZERO, RET]);
        let map = declared(&[]);
        let mut discovered = DiscoveredBodies::new();

        let first = discovered
            .discover(&map, &memory, 0x1000)
            .expect("code")
            .clone();
        let second = discovered.discover(&map, &memory, 0x1000).expect("code");
        assert_eq!(&first, second, "the same target is the same body");
        assert_eq!(discovered.len(), 1);
    }

    #[test]
    fn a_target_whose_first_word_is_not_an_instruction_creates_nothing() {
        let memory = memory_with(0x1000, &[NOT_AN_INSTRUCTION, RET]);
        let map = declared(&[]);
        let mut discovered = DiscoveredBodies::new();

        assert_eq!(
            discovered.discover(&map, &memory, 0x1000),
            Err(DiscoveryRefusal::FirstWordIsNotAnInstruction),
            "the target was not code"
        );
        assert!(
            discovered.is_empty(),
            "nothing is created for a target that is not code"
        );
    }

    #[test]
    fn a_target_inside_a_declared_body_stays_a_refusal() {
        let memory = memory_with(0x1000, &[MOV_W0_ZERO, NOP, RET]);
        let map = declared(&[(0x1000, &[MOV_W0_ZERO, NOP, RET])]);
        let mut discovered = DiscoveredBodies::new();

        assert_eq!(
            discovered.discover(&map, &memory, 0x1004),
            Err(DiscoveryRefusal::InsideADeclaredBody),
            "the image says no body starts here"
        );
        assert!(discovered.is_empty());
    }

    #[test]
    fn a_target_outside_every_region_is_a_refusal() {
        let memory = memory_with(0x1000, &[RET]);
        let map = declared(&[]);
        let mut discovered = DiscoveredBodies::new();

        assert_eq!(
            discovered.discover(&map, &memory, 0x9000),
            Err(DiscoveryRefusal::OutsideEveryRegion),
            "discovery reads what the guest has; it does not invent memory"
        );
    }

    #[test]
    fn a_body_ends_where_another_body_already_starts() {
        // The declared body starts at 0x1008, so a discovery from 0x1000 stops
        // there rather than running through it.
        let memory = memory_with(0x1000, &[MOV_W0_ZERO, NOP, RET, NOP, RET]);
        let map = declared(&[(0x1008, &[NOP, RET])]);
        let mut discovered = DiscoveredBodies::new();

        let body = discovered.discover(&map, &memory, 0x1000).expect("code");
        assert_eq!(
            body.bytes,
            bytes(&[MOV_W0_ZERO, NOP]),
            "the decode stopped at the declared body's start"
        );
    }

    #[test]
    fn a_body_with_no_terminator_runs_to_the_cap_and_says_so() {
        // Two thousand NOPs, then nothing that ends a body: the cap is what stops
        // it, and the body is marked capped because it has no valid end.
        let words: Vec<u32> = std::iter::repeat_n(NOP, DISCOVERY_WORD_CAP + 8).collect();
        let memory = memory_with(0x1000, &words);
        let map = declared(&[]);
        let mut discovered = DiscoveredBodies::new();

        let body = discovered.discover(&map, &memory, 0x1000).expect("code");
        assert_eq!(
            body.bytes.len() / 4,
            DISCOVERY_WORD_CAP,
            "the body stops at the cap"
        );
        assert_eq!(
            body.provenance(),
            Provenance::Discovered { capped: true },
            "a body that reached the cap has no valid end and says so"
        );
    }

    #[test]
    fn a_branch_leaves_the_body_and_ends_it() {
        let memory = memory_with(0x1000, &[BRANCH_FORWARD, MOV_W0_ZERO, RET]);
        let map = declared(&[]);
        let mut discovered = DiscoveredBodies::new();

        let body = discovered.discover(&map, &memory, 0x1000).expect("code");
        assert_eq!(
            body.bytes,
            bytes(&[BRANCH_FORWARD]),
            "an unconditional branch ends the body"
        );
    }

    #[test]
    fn a_drop_by_guest_range_removes_the_bodies_it_covers() {
        let memory = memory_with(0x1000, &[MOV_W0_ZERO, RET, MOV_W0_ZERO, RET]);
        let map = declared(&[]);
        let mut discovered = DiscoveredBodies::new();
        discovered.discover(&map, &memory, 0x1000).expect("code");
        discovered.discover(&map, &memory, 0x1008).expect("code");
        assert_eq!(discovered.len(), 2);

        // 0x1000 covers 0x1000..0x1008, so a write at 0x1004 is inside it: both
        // go, because a body half-overwritten is not the body that was measured.
        discovered.drop_overlapping(0x1004, 0x100c);
        assert!(
            discovered.is_empty(),
            "a write inside both bodies drops both, including the one it only clipped"
        );

        discovered.discover(&map, &memory, 0x1000).expect("code");
        discovered.discover(&map, &memory, 0x1008).expect("code");
        // 0x1008..0x1010 is exactly the second body, and 0x1000 ends at 0x1008.
        discovered.drop_overlapping(0x1008, 0x1010);
        assert_eq!(
            discovered.addresses().collect::<Vec<_>>(),
            vec![0x1000],
            "a write that starts where the first body ends does not touch it"
        );
    }
}

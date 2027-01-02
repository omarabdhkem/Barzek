//! A map from an address to the code that lives there.
//!
//! Translation takes one of these instead of a single byte slice, because a
//! direct call or branch may leave the body being translated and name an address
//! elsewhere in the loaded image. Without a map the only answers available are
//! "inside this body" and "not inside this body", and those are not the same
//! question as "inside the image" and "outside it": the contract refuses a call
//! to an address outside the image by name, and it must be able to tell that
//! case from a call to an address the image contains but which no body starts
//! at.
//!
//! A map holds regions. A region is code that starts at an address: one per
//! loaded object's executable range, or one per function, depending on what the
//! caller can vouch for. The map itself does not care which, and answers three
//! questions about them: whether a body starts here, whether an address is
//! covered by any region, and which region covers an address and at what offset.

use std::collections::BTreeMap;
use std::fmt;

/// Why a region could not be added to a [`CodeMap`].
///
/// Both of these are construction mistakes rather than guest behaviour: a map
/// that holds two answers for one address cannot say which body a call enters,
/// and a region with no bytes names no code at all.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CodeMapError {
    /// The region overlaps one already in the map.
    OverlappingRegion {
        /// Start address of the region that was refused.
        address: u64,
    },
    /// The region holds no bytes.
    EmptyRegion {
        /// Start address of the region that was refused.
        address: u64,
    },
}

impl fmt::Display for CodeMapError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::OverlappingRegion { address } => write!(
                formatter,
                "the region at {address:#x} overlaps a region already in the code map"
            ),
            Self::EmptyRegion { address } => {
                write!(formatter, "the region at {address:#x} holds no code")
            }
        }
    }
}

impl std::error::Error for CodeMapError {}

/// Code keyed by the address it starts at.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CodeMap {
    regions: BTreeMap<u64, Vec<u8>>,
    /// Addresses the loader bound, and the value it wrote there.
    ///
    /// A PLT stub reaches an imported function by loading its GOT slot and
    /// branching through the register. The translator cannot read guest memory,
    /// so the loader records what it wrote: a slot that is here resolves to a
    /// known address, and a slot the stub names that is *not* here is refused by
    /// name rather than guessed at.
    slots: BTreeMap<u64, u64>,
}

impl CodeMap {
    /// Create an empty map.
    pub fn new() -> Self {
        Self::default()
    }

    /// Add a region of code starting at `address`.
    ///
    /// Refuses a region that is empty or that overlaps one already present, so
    /// that every address in the map names at most one body.
    pub fn insert(&mut self, address: u64, code: Vec<u8>) -> Result<(), CodeMapError> {
        if code.is_empty() {
            return Err(CodeMapError::EmptyRegion { address });
        }
        let end = address.saturating_add(code.len() as u64);
        if self.overlaps(address, end) {
            return Err(CodeMapError::OverlappingRegion { address });
        }
        self.regions.insert(address, code);
        Ok(())
    }

    /// The bytes of the body that starts exactly at `address`, if one does.
    pub fn body_at(&self, address: u64) -> Option<&[u8]> {
        self.regions.get(&address).map(Vec::as_slice)
    }

    /// The addresses the map holds bodies at, in order.
    pub fn addresses(&self) -> impl Iterator<Item = u64> + '_ {
        self.regions.keys().copied()
    }

    /// The body addresses inside `[start, end)`, in order.
    ///
    /// A body's extent is bounded by the next body start in the same region. Answering
    /// that by walking every address the map holds costs the whole map per body: at
    /// forty thousand bodies it measured 39 ms mean per translation on `busybox ls /`.
    /// This asks the tree for the window instead.
    pub fn addresses_in(&self, start: u64, end: u64) -> impl Iterator<Item = u64> + '_ {
        self.regions.range(start..end).map(|(&address, _)| address)
    }

    /// Whether any region covers `address`.
    ///
    /// This is the question the out-of-image refusal asks. It is not the same as
    /// [`body_at`](Self::body_at) answering `Some`: an address in the middle of a
    /// region is inside the image and is not a body.
    pub fn contains(&self, address: u64) -> bool {
        self.region_of(address).is_some()
    }

    /// Record what the loader wrote into a GOT slot.
    ///
    /// A PLT stub reaches an imported function by loading a slot and branching
    /// through the register. The slot lives in guest memory the translator does
    /// not read, so the loader records here what it wrote, and the translator
    /// resolves the call against that record instead of guessing.
    pub fn insert_slot(&mut self, address: u64, value: u64) {
        self.slots.insert(address, value);
    }

    /// The value the loader wrote into a slot, if it recorded one.
    ///
    /// `None` means the map does not know this address as a slot at all, which
    /// is a different answer from a slot recorded as zero: zero is a slot the
    /// loader left unbound, and it is refused as such.
    pub fn slot_value(&self, address: u64) -> Option<u64> {
        self.slots.get(&address).copied()
    }

    /// The region covering `address`, with the offset of the address inside it.
    pub fn region_of(&self, address: u64) -> Option<(u64, usize)> {
        let (&start, code) = self.regions.range(..=address).next_back()?;
        let offset = address - start;
        if offset < code.len() as u64 {
            Some((start, offset as usize))
        } else {
            None
        }
    }

    /// The next region start strictly after `address`.
    ///
    /// A body inserted at an address has to stop before the next body the map
    /// already holds, or the insert overlaps it and is refused - which is what a
    /// discovery walking a stub towards the text that follows it runs into.
    pub fn next_start_after(&self, address: u64) -> Option<u64> {
        self.regions
            .range((
                std::ops::Bound::Excluded(address),
                std::ops::Bound::Unbounded,
            ))
            .next()
            .map(|(&start, _)| start)
    }

    /// Take the region that starts at `address` out of the map.
    ///
    /// Used by a split: a discovered body inside a region the map already holds
    /// cuts that region into the part before the body and the part after it, and
    /// the original cannot stay once either piece is inserted.
    pub(crate) fn remove_region(&mut self, address: u64) -> Option<Vec<u8>> {
        self.regions.remove(&address)
    }

    /// Whether two regions would overlap.
    fn overlaps(&self, start: u64, end: u64) -> bool {
        let before = self
            .regions
            .range(..start)
            .next_back()
            .is_some_and(|(&other_start, code)| {
                other_start.saturating_add(code.len() as u64) > start
            });
        if before {
            return true;
        }
        self.regions
            .range(start..end)
            .next()
            .is_some_and(|(&other_start, _)| other_start < end)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map() -> CodeMap {
        let mut map = CodeMap::new();
        map.insert(0x1000, vec![0xaa; 8]).expect("first region");
        map.insert(0x2000, vec![0xbb; 4]).expect("second region");
        map
    }

    #[test]
    fn a_body_is_found_by_the_address_it_starts_at() {
        let map = map();
        assert_eq!(map.body_at(0x1000), Some(&[0xaa; 8][..]));
        assert_eq!(
            map.body_at(0x1004),
            None,
            "the middle of a body is not a body"
        );
        assert_eq!(map.addresses().collect::<Vec<_>>(), vec![0x1000, 0x2000]);
    }

    #[test]
    fn inside_the_image_is_not_the_same_question_as_a_body_starting_there() {
        let map = map();
        assert!(
            map.contains(0x1004),
            "the middle of a region is in the image"
        );
        assert_eq!(map.region_of(0x1004), Some((0x1000, 4)));
        assert!(
            !map.contains(0x1008),
            "the byte past a region is outside it"
        );
        assert!(
            !map.contains(0x1800),
            "an address between regions is outside"
        );
        assert!(
            !map.contains(0x2004),
            "the end of the last region is outside"
        );
    }

    #[test]
    fn a_region_that_overlaps_or_holds_nothing_is_refused() {
        let mut map = map();
        assert_eq!(
            map.insert(0x1004, vec![0xcc; 4]),
            Err(CodeMapError::OverlappingRegion { address: 0x1004 })
        );
        assert_eq!(
            map.insert(0x0ffc, vec![0xcc; 8]),
            Err(CodeMapError::OverlappingRegion { address: 0x0ffc })
        );
        assert_eq!(
            map.insert(0x3000, Vec::new()),
            Err(CodeMapError::EmptyRegion { address: 0x3000 })
        );
        assert_eq!(
            CodeMapError::EmptyRegion { address: 0x3000 }.to_string(),
            "the region at 0x3000 holds no code"
        );
    }

    #[test]
    fn adjacent_regions_are_allowed_and_the_boundary_belongs_to_the_later_one() {
        let mut map = CodeMap::new();
        map.insert(0x1000, vec![0xaa; 4]).expect("first");
        map.insert(0x1004, vec![0xbb; 4]).expect("adjacent");
        assert_eq!(map.region_of(0x1004), Some((0x1004, 0)));
        assert_eq!(map.region_of(0x1003), Some((0x1000, 3)));
    }
}

#[cfg(test)]
mod body_extent {
    use super::CodeMap;

    fn map_of_bodies() -> CodeMap {
        let mut map = CodeMap::new();
        map.insert(0x1000, vec![0u8; 0x40]).expect("first body");
        map.insert(0x1040, vec![0u8; 0x40]).expect("second body");
        map.insert(0x1080, vec![0u8; 0x80]).expect("third body");
        map.insert(0x2000, vec![0u8; 0x100])
            .expect("another region");
        map
    }

    /// A body's extent is bounded by the next body start *in the same region*, and no
    /// address in this map sits inside another region: `insert` refuses an overlap. So
    /// the window walk answers with nothing, and the whole-map walk it replaced could
    /// never have found anything either. That is why replacing one with the other is a
    /// speed change and not a behaviour change.
    #[test]
    fn no_address_lies_inside_another_region() {
        let map = map_of_bodies();
        for address in map.addresses() {
            let (start, offset) = map.region_of(address).expect("a body starts here");
            assert_eq!(
                start, address,
                "a map address is a region start, not an interior"
            );
            assert_eq!(offset, 0);
        }
        let mut map = map_of_bodies();
        assert!(
            map.insert(0x1010, vec![0u8; 4]).is_err(),
            "an address inside a region is refused, so it can never appear in `addresses`"
        );
    }

    #[test]
    fn the_window_between_a_body_and_its_regions_end_is_empty() {
        let map = map_of_bodies();
        for address in map.addresses() {
            let (region_start, _) = map.region_of(address).expect("a body");
            let region_len = map.body_at(region_start).expect("the region").len() as u64;
            let inside: Vec<u64> = map
                .addresses_in(address.saturating_add(1), region_start + region_len)
                .collect();
            assert!(
                inside.is_empty(),
                "no other body starts inside a region, found {inside:x?} after {address:#x}"
            );
        }
    }
}

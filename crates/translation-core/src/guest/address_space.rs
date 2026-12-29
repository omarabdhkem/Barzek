//! The guest address space a library is loaded into.
//!
//! A guest address has to be an address in the guest's own space rather than a
//! host pointer, for two reasons that both show up the moment there are two
//! libraries. A translation must not change because the host's allocator moved a
//! buffer, and two libraries must not be able to occupy the same bytes. Each
//! load therefore reserves a window here, and the image is mapped at that window
//! in guest memory, so the address the guest sees is one this engine handed out.
//!
//! The space starts at [`RESERVED_BASE`], clear of the stack region
//! `GuestMemory::new` maps just below `0x7fff_0000_0000` and clear of the low
//! addresses an object's own text uses. Windows come out in reservation order,
//! which is deterministic within one process: enough for the tests and for the
//! command-line tool, and deliberately the smallest thing that works. An explicit
//! address-space object, so two callers in one process can hold separate spaces,
//! is a later step rather than this one.

use std::sync::atomic::{AtomicU64, Ordering};

/// Where the guest's libraries start: 4 GiB, well clear of the stack region.
pub const RESERVED_BASE: u64 = 0x0000_0001_0000_0000;

/// The window one library is given, and the alignment reservations round up to.
pub const WINDOW: u64 = 0x0000_0000_1000_0000;

/// One past the last address this space hands out.
pub const RESERVED_LIMIT: u64 = 0x0000_0010_0000_0000;

static NEXT: AtomicU64 = AtomicU64::new(RESERVED_BASE);

/// Reserve a window of at least `span` bytes and return its base.
///
/// `None` when the space is exhausted, which the loader reports rather than
/// wrapping into an address another library already holds.
pub fn reserve(span: u64) -> Option<u64> {
    let size = span.max(1).div_ceil(WINDOW) * WINDOW;
    loop {
        let current = NEXT.load(Ordering::Relaxed);
        let next = current.checked_add(size)?;
        if next > RESERVED_LIMIT {
            return None;
        }
        if NEXT
            .compare_exchange(current, next, Ordering::Relaxed, Ordering::Relaxed)
            .is_ok()
        {
            return Some(current);
        }
    }
}

/// Whether `address` is one this space hands out.
pub fn contains(address: u64) -> bool {
    (RESERVED_BASE..RESERVED_LIMIT).contains(&address)
}

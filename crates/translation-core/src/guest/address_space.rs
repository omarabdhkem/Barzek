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

use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

/// Where the guest's libraries start: 4 GiB, well clear of the stack region.
pub const RESERVED_BASE: u64 = 0x0000_0001_0000_0000;

/// The window one library is given, and the alignment reservations round up to.
pub const WINDOW: u64 = 0x0000_0000_1000_0000;

/// One past the last address this space hands out.
pub const RESERVED_LIMIT: u64 = 0x0000_0010_0000_0000;

static NEXT: AtomicU64 = AtomicU64::new(RESERVED_BASE);

/// Windows that have been returned, largest-first reuse. A library that is
/// unloaded gives its window back; without that, a process that loads and unloads
/// in a loop - which is what a phone's runtime does, and what the lifecycle
/// stress test does 256 times - would exhaust the space by doing nothing wrong.
static FREE: Mutex<Vec<(u64, u64)>> = Mutex::new(Vec::new());

/// Reserve a window of at least `span` bytes and return its base.
///
/// `None` when the space is exhausted, which the loader reports rather than
/// wrapping into an address another library already holds.
pub fn reserve(span: u64) -> Option<Reservation> {
    let size = span.max(1).div_ceil(WINDOW) * WINDOW;
    // A returned window of the right size is used before the bump pointer moves.
    if let Ok(mut free) = FREE.lock() {
        if let Some(index) = free.iter().position(|&(_, held)| held >= size) {
            let (base, held) = free[index];
            if held == size {
                free.remove(index);
            } else {
                free[index] = (base + size, held - size);
            }
            return Some(Reservation { base, size });
        }
    }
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
            return Some(Reservation {
                base: current,
                size,
            });
        }
    }
}

/// One library's window in the guest address space.
///
/// Returns itself when dropped, which is when the object is unloaded. A
/// translation cached at that address belongs to the object that held it, and
/// serving it to a later object at the same address is what step 4 of the repair
/// plan is about: the code has to read the address it is running at rather than
/// the one it was compiled at.
#[derive(Debug)]
pub struct Reservation {
    base: u64,
    size: u64,
}

impl Reservation {
    /// The window's first address.
    pub fn base(&self) -> u64 {
        self.base
    }
}

impl Drop for Reservation {
    fn drop(&mut self) {
        if let Ok(mut free) = FREE.lock() {
            free.push((self.base, self.size));
        }
    }
}

/// Whether `address` is one this space hands out.
pub fn contains(address: u64) -> bool {
    (RESERVED_BASE..RESERVED_LIMIT).contains(&address)
}

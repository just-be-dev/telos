//! Heap traffic of a run: a global allocator that counts the allocations made while
//! counting is on, the bytes they asked for and the most bytes live at once.
//!
//! The counters are process-wide atomics updated with relaxed ordering; the
//! benchmark runs on one thread, and between runs nothing allocates on the
//! runtime's behalf. Counting is off for timed runs, so they pay one predictable
//! branch per allocation and nothing else.

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};

/// The system allocator, counted while [`Counting`] is on.
pub(crate) struct Counted;

static ON: AtomicBool = AtomicBool::new(false);
static ALLOCS: AtomicU64 = AtomicU64::new(0);
static BYTES: AtomicU64 = AtomicU64::new(0);
static LIVE: AtomicU64 = AtomicU64::new(0);
static PEAK: AtomicU64 = AtomicU64::new(0);

#[inline]
fn grew(size: usize) {
    let size = size as u64;
    ALLOCS.fetch_add(1, Relaxed);
    BYTES.fetch_add(size, Relaxed);
    let live = LIVE.fetch_add(size, Relaxed) + size;
    PEAK.fetch_max(live, Relaxed);
}

#[inline]
fn shrank(size: usize) {
    // A block allocated before counting began may be freed during it: saturate.
    let _ = LIVE.fetch_update(Relaxed, Relaxed, |l| Some(l.saturating_sub(size as u64)));
}

// SAFETY: every method forwards to `System` with the same arguments and returns its
// result unchanged; the counters do not allocate.
#[allow(unsafe_code)]
unsafe impl GlobalAlloc for Counted {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if ON.load(Relaxed) {
            grew(layout.size());
        }
        // SAFETY: the caller's contract for `GlobalAlloc::alloc`, passed on.
        unsafe { System.alloc(layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        if ON.load(Relaxed) {
            grew(layout.size());
        }
        // SAFETY: as for `alloc`.
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        if ON.load(Relaxed) {
            shrank(layout.size());
        }
        // SAFETY: as for `alloc`: `ptr` came from `System` with `layout`.
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        if ON.load(Relaxed) {
            shrank(layout.size());
            grew(new_size);
        }
        // SAFETY: as for `alloc`.
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

/// What a counted stretch allocated.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Traffic {
    /// Allocations (a `realloc` counts as one).
    pub(crate) allocs: u64,
    /// Bytes requested by them.
    pub(crate) bytes: u64,
    /// The most bytes live at once, counting only blocks allocated while counting.
    pub(crate) peak: u64,
}

/// Count the allocations of `f`.
pub(crate) fn count<T>(f: impl FnOnce() -> T) -> (T, Traffic) {
    ALLOCS.store(0, Relaxed);
    BYTES.store(0, Relaxed);
    LIVE.store(0, Relaxed);
    PEAK.store(0, Relaxed);
    ON.store(true, Relaxed);
    let out = f();
    ON.store(false, Relaxed);
    let traffic = Traffic {
        allocs: ALLOCS.load(Relaxed),
        bytes: BYTES.load(Relaxed),
        peak: PEAK.load(Relaxed),
    };
    (out, traffic)
}

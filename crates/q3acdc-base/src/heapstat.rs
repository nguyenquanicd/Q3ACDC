//! Live-heap counter for memory work (`--features heapstat` on `q3acdc-app`).
//! RSS only shows the process-wide peak; this counter shows the peak of each
//! phase. Off by default: the allocator is only registered by that feature.

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};

static LIVE: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);
static ON: AtomicBool = AtomicBool::new(false);

/// The system allocator, counting live bytes.
pub struct Counting;

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        let p = unsafe { System.alloc(l) };
        if !p.is_null() {
            add(l.size());
        }
        p
    }
    unsafe fn alloc_zeroed(&self, l: Layout) -> *mut u8 {
        let p = unsafe { System.alloc_zeroed(l) };
        if !p.is_null() {
            add(l.size());
        }
        p
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        unsafe { System.dealloc(p, l) };
        LIVE.fetch_sub(l.size(), Relaxed);
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, n: usize) -> *mut u8 {
        let q = unsafe { System.realloc(p, l, n) };
        if !q.is_null() {
            LIVE.fetch_sub(l.size(), Relaxed);
            add(n);
        }
        q
    }
}

#[inline]
fn add(n: usize) {
    ON.store(true, Relaxed);
    let v = LIVE.fetch_add(n, Relaxed) + n;
    PEAK.fetch_max(v, Relaxed);
}

/// (live bytes, peak since the last call), or None when the counting
/// allocator is not registered. Resets the peak to the live value.
pub fn take() -> Option<(usize, usize)> {
    if !ON.load(Relaxed) {
        return None;
    }
    let live = LIVE.load(Relaxed);
    let peak = PEAK.swap(live, Relaxed);
    Some((live, peak.max(live)))
}

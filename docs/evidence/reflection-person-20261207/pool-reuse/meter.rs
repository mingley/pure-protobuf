use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};

struct Meter;
static ACTIVE: AtomicBool = AtomicBool::new(false);
static REQUESTS: AtomicU64 = AtomicU64::new(0);
static REQUESTED: AtomicU64 = AtomicU64::new(0);
static RETURNED: AtomicU64 = AtomicU64::new(0);

fn record(allocated: usize, released: usize, request: bool) {
    if ACTIVE.load(Relaxed) {
        if request {
            REQUESTS.fetch_add(1, Relaxed);
        }
        REQUESTED.fetch_add(allocated as u64, Relaxed);
        RETURNED.fetch_add(released as u64, Relaxed);
    }
}

// Batches below are single-threaded. Follow the successful System request's
// layout; realloc returns its old layout as well as requesting the new one.
unsafe impl GlobalAlloc for Meter {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let ptr = unsafe { System.alloc(layout) };
        if !ptr.is_null() {
            record(layout.size(), 0, true);
        }
        ptr
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        let ptr = unsafe { System.alloc_zeroed(layout) };
        if !ptr.is_null() {
            record(layout.size(), 0, true);
        }
        ptr
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        record(0, layout.size(), false);
        unsafe { System.dealloc(ptr, layout) }
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        let next = unsafe { System.realloc(ptr, layout, size) };
        if !next.is_null() {
            record(size, layout.size(), true);
        }
        next
    }
}
#[global_allocator]
static METER: Meter = Meter;

pub fn batch(run: impl FnOnce()) -> (u64, u64, u64) {
    for counter in [&REQUESTS, &REQUESTED, &RETURNED] {
        counter.store(0, Relaxed);
    }
    ACTIVE.store(true, Relaxed);
    run();
    ACTIVE.store(false, Relaxed);
    (
        REQUESTS.load(Relaxed),
        REQUESTED.load(Relaxed),
        RETURNED.load(Relaxed),
    )
}

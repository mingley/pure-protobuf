use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};

struct Meter;
#[global_allocator]
static METER: Meter = Meter;
static ACTIVE: AtomicBool = AtomicBool::new(false);
static REQUESTS: AtomicU64 = AtomicU64::new(0);
static BYTES: AtomicU64 = AtomicU64::new(0);
static FREES: AtomicU64 = AtomicU64::new(0);

fn record(size: usize) {
    if ACTIVE.load(Relaxed) {
        REQUESTS.fetch_add(1, Relaxed);
        BYTES.fetch_add(size as u64, Relaxed);
    }
}

unsafe impl GlobalAlloc for Meter {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        record(layout.size());
        unsafe { System.alloc(layout) }
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        record(layout.size());
        unsafe { System.alloc_zeroed(layout) }
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        record(new_size);
        unsafe { System.realloc(ptr, layout, new_size) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        if ACTIVE.load(Relaxed) { FREES.fetch_add(1, Relaxed); }
        unsafe { System.dealloc(ptr, layout) }
    }
}

pub fn count(operation: impl FnOnce()) -> [u64; 3] {
    for counter in [&REQUESTS, &BYTES, &FREES] {
        counter.store(0, Relaxed);
    }
    ACTIVE.store(true, Relaxed);
    operation();
    ACTIVE.store(false, Relaxed);
    [REQUESTS.load(Relaxed), BYTES.load(Relaxed), FREES.load(Relaxed)]
}

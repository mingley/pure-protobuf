use protobuf::{Clear, Parse, Serialize};
use std::alloc::{GlobalAlloc, Layout, System};
use std::hint::black_box;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};

#[allow(nonstandard_style, unused)]
mod generated {
    include!("packed.u.pb.rs");
}
use generated::*;

#[cfg(not(all(target_os = "linux", target_env = "gnu")))]
compile_error!("This measurement uses glibc malloc_usable_size");

struct Meter;
#[global_allocator]
static METER: Meter = Meter;
static ACTIVE: AtomicBool = AtomicBool::new(false);
static REQUESTS: AtomicUsize = AtomicUsize::new(0);
static ALLOCATED: AtomicUsize = AtomicUsize::new(0);
static LIVE: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);
static USABLE: AtomicUsize = AtomicUsize::new(0);

unsafe extern "C" {
    fn malloc_usable_size(ptr: *mut u8) -> usize;
}

fn add(ptr: *mut u8, size: usize) {
    if ACTIVE.load(Relaxed) && !ptr.is_null() {
        REQUESTS.fetch_add(1, Relaxed);
        ALLOCATED.fetch_add(size, Relaxed);
        PEAK.fetch_max(LIVE.fetch_add(size, Relaxed) + size, Relaxed);
        // SAFETY: the meter only receives successful live glibc System allocations.
        USABLE.fetch_add(unsafe { malloc_usable_size(ptr) }, Relaxed);
    }
}

fn remove(ptr: *mut u8, size: usize) {
    if ACTIVE.load(Relaxed) {
        LIVE.fetch_sub(size, Relaxed);
        // SAFETY: this call happens immediately before freeing a live System allocation.
        USABLE.fetch_sub(unsafe { malloc_usable_size(ptr) }, Relaxed);
    }
}

// SAFETY: all operations forward the original arguments to the System allocator.
// Measurement uses only atomic counters, never a recursive allocation.
unsafe impl GlobalAlloc for Meter {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        // SAFETY: caller supplied the allocation layout.
        let ptr = unsafe { System.alloc(layout) };
        add(ptr, layout.size());
        ptr
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        // SAFETY: caller supplied the allocation layout.
        let ptr = unsafe { System.alloc_zeroed(layout) };
        add(ptr, layout.size());
        ptr
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        remove(ptr, layout.size());
        // SAFETY: caller supplied the live allocation and replacement size.
        let next = unsafe { System.realloc(ptr, layout, size) };
        if next.is_null() {
            add(ptr, layout.size());
        } else {
            add(next, size);
        }
        next
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        remove(ptr, layout.size());
        // SAFETY: caller supplied the live allocation and original layout.
        unsafe { System.dealloc(ptr, layout) }
    }
}

fn measure(make: impl FnOnce() -> Batch) {
    for counter in [&REQUESTS, &ALLOCATED, &LIVE, &USABLE, &PEAK] {
        counter.store(0, Relaxed);
    }
    ACTIVE.store(true, Relaxed);
    let mut message = black_box(make());
    let requests = REQUESTS.load(Relaxed);
    let bytes = ALLOCATED.load(Relaxed);
    let live = LIVE.load(Relaxed);
    let peak = PEAK.load(Relaxed);
    let usable = USABLE.load(Relaxed);
    message.clear();
    black_box(&message);
    let cleared = LIVE.load(Relaxed);
    let after = USABLE.load(Relaxed);
    drop(message);
    ACTIVE.store(false, Relaxed);
    assert_eq!(LIVE.load(Relaxed), 0);
    assert_eq!(USABLE.load(Relaxed), 0);
    println!("{requests} {bytes} {live} {usable} {cleared} {after} {peak}");
}
fn main() {
    let data = std::fs::read(std::env::args().nth(1).unwrap()).unwrap();
    let original = Batch::parse(&data).unwrap();
    assert_eq!(original.serialize().unwrap(), data);
    let copy = original.clone();
    assert_eq!(copy.serialize().unwrap(), data);
    drop(copy);
    measure(|| Batch::parse(&data).unwrap());
    measure(|| original.clone());
}

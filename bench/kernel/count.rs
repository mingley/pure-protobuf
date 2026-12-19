//! Standalone allocation build. Counts requested bytes, including reallocations.
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

static CALLS: AtomicU64 = AtomicU64::new(0);
static BYTES: AtomicU64 = AtomicU64::new(0);
static RELEASED: AtomicU64 = AtomicU64::new(0);

#[global_allocator]
static ALLOCATOR: Count = Count;

struct Count;

fn record(size: usize, old: usize, result: *mut u8) -> *mut u8 {
    CALLS.fetch_add(1, Relaxed);
    BYTES.fetch_add(size as u64, Relaxed);
    // A failed request leaves any existing allocation intact.
    RELEASED.fetch_add(if result.is_null() { size } else { old } as u64, Relaxed);
    result
}

// SAFETY: the counters never allocate. Every pointer and layout is passed
// unchanged to the corresponding operation of the same system allocator.
unsafe impl GlobalAlloc for Count {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        record(layout.size(), 0, unsafe { System.alloc(layout) })
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        record(layout.size(), 0, unsafe { System.alloc_zeroed(layout) })
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        record(size, layout.size(), unsafe {
            System.realloc(ptr, layout, size)
        })
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        RELEASED.fetch_add(layout.size() as u64, Relaxed);
        unsafe { System.dealloc(ptr, layout) }
    }
}

// The standalone allocation processes are single threaded. Snapshot only
// between operations, when no allocation or free can overlap the two loads.
#[cfg(all(feature = "records", feature = "native"))]
#[allow(dead_code, reason = "only the mixed record driver holds a batch")]
pub fn live_bytes() -> i64 {
    BYTES.load(Relaxed) as i64 - RELEASED.load(Relaxed) as i64
}

#[cfg(all(test, feature = "records", feature = "native"))]
#[test]
fn growth_replaces_the_previous_request() {
    let start = live_bytes();
    let mut values = std::hint::black_box(Vec::<u64>::with_capacity(8));
    assert_eq!(live_bytes() - start, 64);
    values.reserve_exact(23);
    assert_eq!(live_bytes() - start, values.capacity() as i64 * 8);
    drop(values);
    assert_eq!(live_bytes(), start);
}

pub fn report(batch: impl FnOnce()) {
    let before = (CALLS.load(Relaxed), BYTES.load(Relaxed));
    batch();
    let calls = CALLS.load(Relaxed) - before.0;
    let bytes = BYTES.load(Relaxed) - before.1;
    println!("{calls} {bytes}");
}

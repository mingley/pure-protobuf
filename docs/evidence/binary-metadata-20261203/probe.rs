use pbrs_grpc::Metadata;
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

struct Counter;

static CALLS: AtomicUsize = AtomicUsize::new(0);
static BYTES: AtomicUsize = AtomicUsize::new(0);
#[global_allocator]
static COUNTER: Counter = Counter;

// Each operation forwards its original layout and pointer to System.
unsafe impl GlobalAlloc for Counter {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        CALLS.fetch_add(1, Relaxed);
        BYTES.fetch_add(layout.size(), Relaxed);
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }
}

fn main() {
    for size in [0, 16, 256, 4096] {
        let mut metadata = Metadata::new();
        let value = vec![3; size];
        metadata.set_bin("x-data-bin", &value).unwrap();
        let starting_calls = CALLS.load(Relaxed);
        let starting_bytes = BYTES.load(Relaxed);
        for _ in 0..1000 {
            metadata
                .set_bin("x-data-bin", std::hint::black_box(&value))
                .unwrap();
            std::hint::black_box(&metadata);
        }
        let count = CALLS.load(Relaxed) - starting_calls;
        let bytes = BYTES.load(Relaxed) - starting_bytes;
        println!("{size} bytes: {count} allocations, {bytes} requested bytes / 1000 replacements");
    }
}

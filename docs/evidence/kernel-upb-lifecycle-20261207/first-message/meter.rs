use super::{run, STAGES};
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
static ON: AtomicBool = AtomicBool::new(false);
static REQ: AtomicU64 = AtomicU64::new(0);
static BYTES: AtomicU64 = AtomicU64::new(0);
static FREES: AtomicU64 = AtomicU64::new(0);
struct Count;
fn request(size: usize) {
    if ON.load(Relaxed) { REQ.fetch_add(1, Relaxed); BYTES.fetch_add(size as u64, Relaxed); }
}
unsafe impl GlobalAlloc for Count {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 { request(layout.size()); System.alloc(layout) }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 { request(layout.size()); System.alloc_zeroed(layout) }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new: usize) -> *mut u8 {
        request(new); System.realloc(ptr, layout, new)
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        if ON.load(Relaxed) { FREES.fetch_add(1, Relaxed); }
        System.dealloc(ptr, layout)
    }
}
#[global_allocator] static ALLOC: Count = Count;
#[link(name = "meter",kind = "static")] extern "C" { fn start_meter(); fn finish_meter(out: *mut u64); }
pub fn measure() {
    println!("stage,implementation,iterations,requests,requested_bytes,free_calls");
    for stage in 0..STAGES.len() { for rust in [true, false] { run(stage, rust, 256); } }
    for n in [256, 512] {
        for (stage, name) in STAGES.iter().enumerate() {
            for rust in [true, false] {
                let mut counts = [0_u64; 3];
                if rust {
                    for value in [&REQ, &BYTES, &FREES] { value.store(0, Relaxed); }
                    ON.store(true, Relaxed);
                } else { unsafe { start_meter(); } }
                run(stage, rust, n);
                if rust {
                    ON.store(false, Relaxed);
                    counts = [REQ.load(Relaxed), BYTES.load(Relaxed), FREES.load(Relaxed)];
                } else { unsafe { finish_meter(counts.as_mut_ptr()); } }
                println!("{},{},{n},{},{},{}", name, if rust {"rust"} else {"c"}, counts[0], counts[1], counts[2]);
            }
        }
    }
}

use super::{Inputs, CASES};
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
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 { request(layout.size()); unsafe { System.alloc(layout) } }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 { request(layout.size()); unsafe { System.alloc_zeroed(layout) } }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new: usize) -> *mut u8 {
        request(new); unsafe { System.realloc(ptr, layout, new) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        if ON.load(Relaxed) { FREES.fetch_add(1, Relaxed); }
        unsafe { System.dealloc(ptr, layout) }
    }
}
#[global_allocator] static ALLOC: Count = Count;
pub fn measure(input: &Inputs) {
    println!("stage,peer,iterations,requests,requested_bytes,frees");
    for n in [256,512] {
        for (i, name) in CASES.iter().enumerate() {
            for (peer, native) in [("native",true),("peer",false)] {
                input.batch(i,native,128);
                for value in [&REQ,&BYTES,&FREES] { value.store(0,Relaxed); }
                ON.store(true,Relaxed); input.batch(i,native,n); ON.store(false,Relaxed);
                println!("{name},{peer},{n},{},{},{}",REQ.load(Relaxed),BYTES.load(Relaxed),FREES.load(Relaxed));
            }
        }
    }
}

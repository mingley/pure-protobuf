
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicBool,AtomicU64,Ordering::Relaxed};
static ON:AtomicBool=AtomicBool::new(false);
static REQ:AtomicU64=AtomicU64::new(0);
static BYTES:AtomicU64=AtomicU64::new(0);
static FREES:AtomicU64=AtomicU64::new(0);
struct Count;
fn request(n:usize){if ON.load(Relaxed){REQ.fetch_add(1,Relaxed);BYTES.fetch_add(n as u64,Relaxed);}}
unsafe impl GlobalAlloc for Count {
 unsafe fn alloc(&self,l:Layout)->*mut u8{request(l.size());System.alloc(l)}
 unsafe fn alloc_zeroed(&self,l:Layout)->*mut u8{request(l.size());System.alloc_zeroed(l)}
 unsafe fn realloc(&self,p:*mut u8,l:Layout,n:usize)->*mut u8{request(n);System.realloc(p,l,n)}
 unsafe fn dealloc(&self,p:*mut u8,l:Layout){if ON.load(Relaxed){FREES.fetch_add(1,Relaxed);}System.dealloc(p,l)}
}
#[global_allocator] static ALLOC:Count=Count;
#[link(name="meter",kind="static")] extern "C" {fn start_meter();fn finish_meter(out:*mut u64);}
fn main(){
 let desc=include_bytes!("../../mini.txt");
 unsafe{initialize_c(desc.as_ptr(),desc.len())};
 for stage in 0..6{ check_stage(stage); for rust in [true,false]{run(stage,rust,256);} }
 println!("stage,implementation,iterations,requests,requested_bytes,free_calls");
 for n in [256usize,512]{for stage in 0..6{for rust in [true,false]{
  let mut counts=[0u64;3];
  if rust {REQ.store(0,Relaxed); BYTES.store(0,Relaxed); FREES.store(0,Relaxed); ON.store(true,Relaxed);} else {unsafe{start_meter()}}
  run(stage,rust,n);
  if rust {ON.store(false,Relaxed);counts=[REQ.load(Relaxed),BYTES.load(Relaxed),FREES.load(Relaxed)]} else {unsafe{finish_meter(counts.as_mut_ptr())}};
  println!("{},{},{},{},{},{}",NAMES[stage],if rust{"pbrs"}else{"upb"},n,counts[0],counts[1],counts[2]);
 }}}
 unsafe{finish_c()};
}

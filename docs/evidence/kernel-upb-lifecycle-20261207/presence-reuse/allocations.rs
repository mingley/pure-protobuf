use protobuf::__internal::{Private, runtime::{Arena, UpbGetMessagePtr}};
use protobuf::Parse;
use std::alloc::{GlobalAlloc, Layout, System};
use std::hint::black_box;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};

#[allow(nonstandard_style, unused)]
mod cases {
    mod generated { include!("../cases.rs"); }
    pub use generated::*;
}

struct Recorder;
static ACTIVE: AtomicBool = AtomicBool::new(false);
static COUNT: AtomicUsize = AtomicUsize::new(0);
static ADDR: [AtomicUsize; 12] = [const { AtomicUsize::new(0) }; 12];
static BYTES: [AtomicUsize; 12] = [const { AtomicUsize::new(0) }; 12];
fn record(ptr: *mut u8, bytes: usize) {
    if ACTIVE.load(Relaxed) && !ptr.is_null() {
        let i = COUNT.fetch_add(1, Relaxed);
        if i < ADDR.len() {
            ADDR[i].store(ptr as usize, Relaxed);
            BYTES[i].store(bytes, Relaxed);
        }
    }
}
unsafe impl GlobalAlloc for Recorder {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        let p=unsafe{System.alloc(l)}; record(p,l.size());p
    }
    unsafe fn alloc_zeroed(&self, l: Layout) -> *mut u8 {
        let p=unsafe{System.alloc_zeroed(l)};record(p,l.size());p
    }
    unsafe fn realloc(&self, ptr:*mut u8,l:Layout,n:usize)->*mut u8{
        let p=unsafe{System.realloc(ptr,l,n)};record(p,n);p
    }
    unsafe fn dealloc(&self, ptr:*mut u8,l:Layout){unsafe{System.dealloc(ptr,l)}}
}
#[global_allocator] static ALLOC:Recorder=Recorder;

fn start(){COUNT.store(0,Relaxed);ACTIVE.store(true,Relaxed);}
fn stop(){ACTIVE.store(false,Relaxed);}
fn main(){
    let wire=include_bytes!("../../wire.bin");
    drop(cases::Scalars::new());
    std::thread::spawn(move ||{
        start();let arena=black_box(Arena::new());stop();
        assert_eq!(COUNT.load(Relaxed),1);let arena_bytes=BYTES[0].load(Relaxed);
        drop(arena);
        for sample in 0..3{
            start();let owned=cases::Scalars::parse(black_box(wire)).unwrap();stop();
            let ptr=owned.get_ptr(Private).raw();
            // SAFETY: the owned message lives throughout this immutable inspection.
            let raw=unsafe{ptr.as_ref()};
            let root=ptr.as_ptr() as usize;
            for i in 0..COUNT.load(Relaxed){
                let base=ADDR[i].load(Relaxed);let bytes=BYTES[i].load(Relaxed);
                let tag=if base==raw.slots.as_ptr() as usize{"slot vector"}
                    else if base==raw.has.as_ptr() as usize{"presence vector"}
                    else if (base..base+bytes).contains(&root){"message node"}
                    else if bytes==arena_bytes{"arena Rc allocation"}
                    else{panic!("unexpected allocation")};
                println!("{sample},{i},{tag},{bytes}");
            }
            assert_eq!(owned.id(),7);
            assert_eq!(raw.has.as_slice(),[true;6]);
            drop(owned);
        }
    }).join().unwrap();
}

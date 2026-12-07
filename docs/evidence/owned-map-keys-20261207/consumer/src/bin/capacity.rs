use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};

#[allow(dead_code, unused, nonstandard_style, clippy::all)]
mod native {
    include!(concat!(env!("GEN_NATIVE"), "/codec_cases.rs"));
}
#[allow(dead_code, unused, nonstandard_style, clippy::all)]
mod ordered {
    include!(concat!(env!("GEN_TREE"), "/codec_cases.rs"));
}

struct Watched;
static POINTER: AtomicUsize = AtomicUsize::new(0);
static FREED: AtomicUsize = AtomicUsize::new(0);

unsafe impl GlobalAlloc for Watched {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        if ptr as usize == POINTER.load(Ordering::Relaxed) {
            FREED.store(layout.size(), Ordering::Relaxed);
        }
        unsafe { System.dealloc(ptr, layout) };
    }
}

#[global_allocator]
static ALLOCATOR: Watched = Watched;

macro_rules! check {
    ($module:ident, $capacity:expr) => {{
        let mut key = String::with_capacity($capacity);
        key.extend(std::iter::repeat_n('x', 96));
        let len = key.len();
        let capacity = key.capacity();
        let pointer = key.as_ptr() as usize;
        FREED.store(0, Ordering::Relaxed);
        POINTER.store(pointer, Ordering::Relaxed);
        let mut message = $module::Headers::new();
        message.h_mut().insert(key, "value");
        let stored = message.h().keys().next().unwrap().as_bytes().as_ptr() as usize;
        assert_eq!(stored, pointer);
        assert_eq!(FREED.load(Ordering::Relaxed), 0);
        drop(message);
        let freed = FREED.load(Ordering::Relaxed);
        POINTER.store(0, Ordering::Relaxed);
        assert_eq!(freed, capacity);
        println!(
            "{} len={len} capacity={capacity} freed_on_drop={freed}",
            stringify!($module)
        );
    }};
}

fn main() {
    for width in [7usize, 96, 32768] {
        let mut key = format!("h{:06}", 0);
        key.extend(std::iter::repeat_n('k', width.saturating_sub(key.len())));
        let owned = key.clone();
        assert_eq!((owned.len(), owned.capacity()), (width, width));
        println!(
            "timed_input len={} capacity={}",
            owned.len(),
            owned.capacity()
        );
    }
    for capacity in [96, 4096] {
        check!(native, capacity);
        check!(ordered, capacity);
    }
}

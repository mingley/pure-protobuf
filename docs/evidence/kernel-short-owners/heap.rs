//! Trace one lifetime separately from the uninstrumented CPU comparison.
use super::{Batch, edit};
use protobuf::{Clear, Parse};
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::hint::black_box;

#[cfg(not(all(target_os = "linux", target_env = "gnu")))]
compile_error!("The usable-size measurement requires malloc_usable_size");

#[derive(Clone, Copy, Default)]
struct Stats {
    calls: usize,
    requested: usize,
    live: usize,
    usable: usize,
    peak: usize,
    peak_usable: usize,
}

thread_local! {
    static METER: Cell<Option<Stats>> = const { Cell::new(None) };
}

struct Meter;
#[global_allocator]
static ALLOCATOR: Meter = Meter;

// SAFETY: called only with live pointers from System. Both supported Linux
// allocators implement malloc_usable_size. No formatting or allocation here.
unsafe fn change(ptr: *mut u8, size: usize, add: bool) {
    let _ = METER.try_with(|slot| {
        if let Some(mut stats) = slot.get() {
            // SAFETY: the allocation is still live in both directions.
            let usable = unsafe { libc::malloc_usable_size(ptr.cast()) };
            if add {
                stats.calls += 1;
                stats.requested += size;
                stats.live += size;
                stats.usable += usable;
                stats.peak = stats.peak.max(stats.live);
                stats.peak_usable = stats.peak_usable.max(stats.usable);
            } else {
                stats.live -= size;
                stats.usable -= usable;
            }
            slot.set(Some(stats));
        }
    });
}

// SAFETY: forward all arguments and preserve every allocation's provenance.
// The per-thread, constant-initialized counter has no destructor.
unsafe impl GlobalAlloc for Meter {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        // SAFETY: GlobalAlloc's caller supplies the layout.
        let ptr = unsafe { System.alloc(layout) };
        if !ptr.is_null() {
            // SAFETY: the allocator just returned this live pointer.
            unsafe { change(ptr, layout.size(), true) };
        }
        ptr
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: remove the caller's live allocation before releasing it.
        unsafe {
            change(ptr, layout.size(), false);
            System.dealloc(ptr, layout);
        }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        // Count replacement as a single event. Don't infer allocator-internal
        // transient bytes from the old and new request sizes.
        let before = METER.with(Cell::get);
        // SAFETY: GlobalAlloc's caller supplied this live allocation.
        unsafe { change(ptr, layout.size(), false) };
        let next = unsafe { System.realloc(ptr, layout, size) };
        if next.is_null() {
            METER.with(|slot| slot.set(before));
        } else {
            // SAFETY: a successful realloc owns the new allocation.
            unsafe { change(next, size, true) };
        }
        next
    }
}

pub fn trace(wire: &[u8], replacement: &Batch, stride: usize) {
    // Start with an empty thread-local arena cache. Parsing the validation
    // fixtures on this thread would otherwise supply an unmetered spare.
    let rows = std::thread::scope(|scope| {
        scope
            .spawn(|| {
                METER.with(|s| s.set(Some(Stats::default())));
                let sample = || METER.with(Cell::get).unwrap();
                let mut source = Batch::parse(wire).unwrap();
                let parsed = sample();
                edit(&mut source, replacement, stride);
                let edited = sample();
                let first = black_box(&source).clone();
                let cloned = sample();
                drop(source);
                let released = sample();
                let mut second = black_box(&first).clone();
                let recloned = sample();
                drop(first);
                let alone = sample();
                second.clear();
                black_box(&second);
                let cleared = sample();
                drop(second);
                let dropped = METER.with(Cell::take).unwrap();
                [
                    parsed, edited, cloned, released, recloned, alone, cleared, dropped,
                ]
            })
            .join()
            .unwrap()
    });
    for s in rows {
        println!(
            "{} {} {} {} {} {}",
            s.calls, s.requested, s.live, s.usable, s.peak, s.peak_usable
        );
    }
}

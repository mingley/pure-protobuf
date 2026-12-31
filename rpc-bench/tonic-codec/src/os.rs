//! CPU time, CPU pinning and allocation counts.
use std::sync::atomic::{AtomicU64, Ordering};

#[cfg(feature = "allocation-counts")]
mod counting {
    use super::*;
    use std::alloc::{GlobalAlloc, Layout, System};
    struct Counting;
    #[global_allocator]
    static COUNTING: Counting = Counting;
    // SAFETY: every call forwards its arguments unchanged to `System`.
    unsafe impl GlobalAlloc for Counting {
        unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
            count(layout.size());
            // SAFETY: forwarded unchanged.
            unsafe { System.alloc(layout) }
        }
        unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
            // SAFETY: forwarded unchanged.
            unsafe { System.dealloc(ptr, layout) }
        }
        unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, size: usize) -> *mut u8 {
            count(size);
            // SAFETY: forwarded unchanged.
            unsafe { System.realloc(ptr, layout, size) }
        }
    }
    fn count(bytes: usize) {
        CALLS.fetch_add(1, Ordering::Relaxed);
        BYTES.fetch_add(bytes as u64, Ordering::Relaxed);
    }
}

static CALLS: AtomicU64 = AtomicU64::new(0);
static BYTES: AtomicU64 = AtomicU64::new(0);
pub fn allocations() -> (u64, u64) {
    (CALLS.load(Ordering::Relaxed), BYTES.load(Ordering::Relaxed))
}

/// Nanoseconds that every thread of `pid` has spent on a CPU.
pub fn cpu_nanos(pid: u32) -> u64 {
    std::fs::read_dir(format!("/proc/{pid}/task"))
        .expect("process")
        .filter_map(|entry| {
            let path = entry.ok()?.path().join("schedstat");
            let text = std::fs::read_to_string(path).ok()?;
            text.split_whitespace().next()?.parse::<u64>().ok()
        })
        .sum()
}

/// Restrict this process to `cpus` before it starts any thread.
pub fn pin(cpus: &str) {
    // SAFETY: a zeroed cpu_set_t is an empty set, and the pointer is valid
    // for the size passed with it.
    unsafe {
        let mut set: libc::cpu_set_t = std::mem::zeroed();
        for cpu in cpus.split(',') {
            libc::CPU_SET(cpu.parse().expect("cpu number"), &mut set);
        }
        assert_eq!(
            libc::sched_setaffinity(0, size_of_val(&set), &raw const set),
            0
        );
    }
}

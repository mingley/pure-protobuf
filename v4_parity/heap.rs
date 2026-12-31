//! Counts the live bytes of the whole process, for Rust and C alike.
//!
//! The test binary defines `malloc` and its relatives and passes each call to
//! glibc. Rust's allocator could not see the arenas of Google's C kernel.
use std::ffi::{c_int, c_void};
use std::sync::atomic::{AtomicIsize, Ordering::Relaxed};

static LIVE: AtomicIsize = AtomicIsize::new(0);
static PEAK: AtomicIsize = AtomicIsize::new(0);

unsafe extern "C" {
    fn __libc_malloc(size: usize) -> *mut c_void;
    fn __libc_calloc(count: usize, size: usize) -> *mut c_void;
    fn __libc_realloc(ptr: *mut c_void, size: usize) -> *mut c_void;
    fn __libc_memalign(align: usize, size: usize) -> *mut c_void;
    fn __libc_free(ptr: *mut c_void);
    fn malloc_usable_size(ptr: *mut c_void) -> usize;
}

fn added(ptr: *mut c_void) -> *mut c_void {
    // SAFETY: the pointer came from glibc just now. Null has size zero.
    let size = unsafe { malloc_usable_size(ptr) } as isize;
    PEAK.fetch_max(LIVE.fetch_add(size, Relaxed) + size, Relaxed);
    ptr
}

fn removed(ptr: *mut c_void) {
    // SAFETY: the caller still owns the allocation. Null has size zero.
    LIVE.fetch_sub(unsafe { malloc_usable_size(ptr) } as isize, Relaxed);
}

// SAFETY, for all of these: the arguments and results pass through unchanged.
#[unsafe(no_mangle)]
unsafe extern "C" fn malloc(size: usize) -> *mut c_void {
    added(unsafe { __libc_malloc(size) })
}

#[unsafe(no_mangle)]
unsafe extern "C" fn calloc(count: usize, size: usize) -> *mut c_void {
    added(unsafe { __libc_calloc(count, size) })
}

#[unsafe(no_mangle)]
unsafe extern "C" fn realloc(ptr: *mut c_void, size: usize) -> *mut c_void {
    let old = unsafe { malloc_usable_size(ptr) } as isize;
    let new = unsafe { __libc_realloc(ptr, size) };
    if size == 0 || !new.is_null() {
        LIVE.fetch_sub(old, Relaxed);
    }
    added(new)
}

#[unsafe(no_mangle)]
unsafe extern "C" fn memalign(align: usize, size: usize) -> *mut c_void {
    added(unsafe { __libc_memalign(align, size) })
}

#[unsafe(no_mangle)]
unsafe extern "C" fn aligned_alloc(align: usize, size: usize) -> *mut c_void {
    unsafe { memalign(align, size) }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn posix_memalign(out: *mut *mut c_void, align: usize, size: usize) -> c_int {
    const ENOMEM: c_int = 12;
    let ptr = unsafe { memalign(align, size) };
    if ptr.is_null() {
        return ENOMEM;
    }
    unsafe { *out = ptr };
    0
}

#[unsafe(no_mangle)]
unsafe extern "C" fn free(ptr: *mut c_void) {
    removed(ptr);
    unsafe { __libc_free(ptr) }
}

/// Bytes allocated and not yet freed.
pub fn live() -> isize {
    LIVE.load(Relaxed)
}

/// Run `work` and return its result with the most bytes that it added.
pub fn peak<T>(work: impl FnOnce() -> T) -> (T, isize) {
    let start = live();
    PEAK.store(start, Relaxed);
    let result = work();
    (result, PEAK.load(Relaxed) - start)
}

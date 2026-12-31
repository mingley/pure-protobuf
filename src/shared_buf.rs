//! Immutable bytes behind one pointer and an atomic reference count.
#![allow(
    clippy::panic,
    reason = "a wrong count would free live bytes, and Arc aborts there too"
)]

use alloc::alloc::{alloc, dealloc, handle_alloc_error};
use core::alloc::Layout;
use core::marker::PhantomData;
use core::mem::ManuallyDrop;
use core::ptr::NonNull;
use core::sync::atomic::{AtomicUsize, Ordering, fence};

/// The bytes follow the header. The alignment lets packed fields borrow
/// eight-byte values that start at the first byte.
#[repr(C, align(8))]
struct Header {
    refs: AtomicUsize,
    len: usize,
}

/// `Arc<[u8]>` without weak references.
///
/// The last owner frees the bytes without a locked instruction, which is the
/// whole life of a buffer that is never shared. A run of windows can also
/// [take](Self::share) all of its references at once and give them back
/// [together](Self::release).
pub(crate) struct SharedBuf {
    header: NonNull<Header>,
    owns: PhantomData<Header>,
}

// SAFETY: the bytes never change after construction, and the count is atomic.
// The thread that drops the last reference frees the allocation after it
// synchronizes with every other drop.
unsafe impl Send for SharedBuf {}
// SAFETY: as above. Shared access only reads bytes and changes the count.
unsafe impl Sync for SharedBuf {}

impl SharedBuf {
    /// Far more references than fit in memory. Leave room for every thread
    /// that could pass the check before the count wraps.
    const MAX_REFS: usize = isize::MAX as usize;

    fn layout(len: usize) -> Layout {
        size_of::<Header>()
            .checked_add(len)
            .and_then(|size| Layout::from_size_align(size, align_of::<Header>()).ok())
            .unwrap_or_else(|| panic!("buffer length overflow"))
    }

    pub(crate) fn copy_from(data: &[u8]) -> Self {
        Self::copy_counted(data, 1)
    }

    /// Two references to one copy, without an atomic update for the second.
    pub(crate) fn copy_twice(data: &[u8]) -> (Self, Self) {
        let first = Self::copy_counted(data, 2);
        let second = Self {
            header: first.header,
            owns: PhantomData,
        };
        (first, second)
    }

    /// The caller must create `refs` owners in total.
    fn copy_counted(data: &[u8], refs: usize) -> Self {
        let layout = Self::layout(data.len());
        // SAFETY: the layout includes the header, so its size is not zero.
        let raw = unsafe { alloc(layout) }.cast::<Header>();
        let Some(header) = NonNull::new(raw) else {
            handle_alloc_error(layout);
        };
        // SAFETY: the allocation is new, aligned for Header and holds
        // data.len() more bytes after it.
        unsafe {
            header.write(Header {
                refs: AtomicUsize::new(refs),
                len: data.len(),
            });
            let bytes = header.add(1).cast::<u8>();
            bytes.copy_from_nonoverlapping(NonNull::from(data).cast(), data.len());
        }
        Self {
            header,
            owns: PhantomData,
        }
    }

    #[inline]
    fn refs(&self) -> &AtomicUsize {
        // SAFETY: this reference keeps the header alive and initialized.
        unsafe { &(*self.header.as_ptr()).refs }
    }

    #[inline]
    pub(crate) fn as_slice(&self) -> &[u8] {
        // SAFETY: this reference keeps the allocation alive. `len`
        // initialized bytes follow the header and never change.
        unsafe {
            let len = (*self.header.as_ptr()).len;
            core::slice::from_raw_parts(self.header.add(1).cast::<u8>().as_ptr(), len)
        }
    }

    #[inline]
    pub(crate) fn same(&self, other: &Self) -> bool {
        self.header == other.header
    }

    /// Whether this is the only reference. Another thread can still drop its
    /// reference during the call, so false may be out of date.
    #[inline]
    pub(crate) fn is_unique(&self) -> bool {
        self.refs().load(Ordering::Relaxed) == 1
    }

    /// Take `count` references with one update.
    #[inline]
    pub(crate) fn share(&self, count: usize) -> Shares {
        // Relaxed, as for Arc: this reference already makes the bytes visible.
        if count > Self::MAX_REFS
            || self.refs().fetch_add(count, Ordering::Relaxed) > Self::MAX_REFS
        {
            too_many_refs();
        }
        Shares {
            buf: ManuallyDrop::new(Self {
                header: self.header,
                owns: PhantomData,
            }),
            left: count,
        }
    }

    /// Give back this reference and `others` more that were forgotten.
    ///
    /// # Safety
    ///
    /// The caller must own `others` references to this buffer in addition to
    /// `self`, and must never use or drop them again.
    #[inline]
    pub(crate) unsafe fn release(self, others: usize) {
        let this = ManuallyDrop::new(self);
        // SAFETY: the caller transfers all of these references.
        unsafe { this.give_back(others + 1) };
    }

    /// # Safety
    ///
    /// The caller must own `count` references and give up all of them.
    #[inline]
    unsafe fn give_back(&self, count: usize) {
        // If this owner holds every reference, no other thread can add or
        // remove one. Acquire orders the earlier drops before the free.
        if self.refs().load(Ordering::Acquire) != count {
            if self.refs().fetch_sub(count, Ordering::Release) != count {
                return;
            }
            fence(Ordering::Acquire);
        }
        // SAFETY: no reference remains. The length has not changed since
        // the allocation was made with this layout.
        unsafe {
            let layout = Self::layout((*self.header.as_ptr()).len);
            dealloc(self.header.as_ptr().cast(), layout);
        }
    }
}

#[cold]
#[inline(never)]
extern "C" fn too_many_refs() -> ! {
    // Unwinding out of an extern "C" function aborts.
    panic!("too many references to one buffer")
}

impl Clone for SharedBuf {
    #[inline]
    fn clone(&self) -> Self {
        if self.refs().fetch_add(1, Ordering::Relaxed) > Self::MAX_REFS {
            too_many_refs();
        }
        Self {
            header: self.header,
            owns: PhantomData,
        }
    }
}

impl Drop for SharedBuf {
    #[inline]
    fn drop(&mut self) {
        // SAFETY: this value owns one reference and is going away.
        unsafe { self.give_back(1) };
    }
}

impl core::fmt::Debug for SharedBuf {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        self.as_slice().fmt(f)
    }
}

/// References taken ahead of time. Dropping it returns the unused ones.
pub(crate) struct Shares {
    buf: ManuallyDrop<SharedBuf>,
    left: usize,
}

impl Shares {
    #[inline]
    pub(crate) fn take(&mut self) -> SharedBuf {
        match self.left.checked_sub(1) {
            Some(left) => {
                self.left = left;
                SharedBuf {
                    header: self.buf.header,
                    owns: PhantomData,
                }
            }
            // `left` can be zero only after every share was handed out. The
            // borrow in the caller keeps one of them, or the source, alive.
            None => panic!("no shares left"),
        }
    }
}

impl Drop for Shares {
    #[inline]
    fn drop(&mut self) {
        if self.left != 0 {
            // SAFETY: `left` references were taken and not handed out.
            unsafe { self.buf.give_back(self.left) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bytes_are_aligned_and_survive_every_order_of_drops() {
        for len in [0, 1, 7, 8, 100] {
            let data: Vec<u8> = (0..len).map(|i| i as u8).collect();
            let first = SharedBuf::copy_from(&data);
            assert_eq!(first.as_slice(), data);
            assert_eq!(first.as_slice().as_ptr().align_offset(8), 0);
            let second = first.clone();
            assert!(first.same(&second));
            drop(first);
            assert_eq!(second.as_slice(), data);
        }
    }

    #[test]
    fn shares_move_references_in_bulk() {
        let source = SharedBuf::copy_from(b"shared");
        let mut shares = source.share(4);
        let taken: Vec<_> = (0..3).map(|_| shares.take()).collect();
        assert_eq!(source.refs().load(Ordering::Relaxed), 5);
        drop(shares);
        assert_eq!(source.refs().load(Ordering::Relaxed), 4);
        drop(source);
        let mut taken = taken.into_iter();
        let first = taken.next().unwrap();
        let others = taken.map(core::mem::forget).count();
        assert_eq!(first.as_slice(), b"shared");
        // SAFETY: the two forgotten values owned one reference each.
        unsafe { first.release(others) };
    }

    #[test]
    #[should_panic(expected = "no shares left")]
    fn shares_cannot_be_overdrawn() {
        let source = SharedBuf::copy_from(b"x");
        let mut shares = source.share(1);
        let _only = shares.take();
        let _ = shares.take();
    }

    #[test]
    fn threads_drop_their_references_in_any_order() {
        let source = SharedBuf::copy_from(&[7; 64]);
        std::thread::scope(|scope| {
            for _ in 0..4 {
                let mut shares = source.share(8);
                scope.spawn(move || {
                    for _ in 0..8 {
                        assert_eq!(shares.take().as_slice(), [7; 64]);
                    }
                });
            }
            drop(source);
        });
    }
}

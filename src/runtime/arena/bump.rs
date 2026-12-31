//! Chunks for the nodes and field slots of one message tree.
//!
//! Allocation only moves a pointer. Nothing here runs a destructor: the
//! lists in the parent module drop their nodes before the chunks are freed.

use std::alloc::{Layout, alloc, dealloc, handle_alloc_error};
use std::cell::Cell;
use std::mem::{align_of, size_of};
use std::ptr::NonNull;

const ALIGN: usize = 8;
const HEADER: usize = size_of::<Chunk>();
const FIRST: usize = 512 - HEADER;
const LARGEST: usize = 32 * 1024 - HEADER;

struct Chunk {
    next: Option<NonNull<Chunk>>,
    // Usable bytes after this header.
    size: usize,
}

impl Chunk {
    fn layout(size: usize) -> Layout {
        size.checked_add(HEADER)
            .and_then(|n| Layout::from_size_align(n, ALIGN).ok())
            .expect("arena chunk fits in the address space")
    }
}

/// The current chunk is the head of the list. Older and adopted chunks
/// follow it and stay in place until the arena is dropped.
#[derive(Debug)]
pub(super) struct Bump {
    free: Cell<NonNull<u8>>,
    left: Cell<usize>,
    head: Cell<Option<NonNull<Chunk>>>,
    tail: Cell<Option<NonNull<Chunk>>>,
}

impl std::fmt::Debug for Chunk {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Chunk").finish_non_exhaustive()
    }
}

impl Default for Bump {
    fn default() -> Self {
        Self {
            free: Cell::new(NonNull::dangling()),
            left: Cell::new(0),
            head: Cell::new(None),
            tail: Cell::new(None),
        }
    }
}

impl Bump {
    /// Uninitialized room for `n` values. Whoever initializes them must also
    /// drop them, before this storage.
    #[inline]
    pub(super) fn array<T>(&self, n: usize) -> NonNull<T> {
        const { assert!(align_of::<T>() <= ALIGN) };
        let size = size_of::<T>()
            .checked_mul(n)
            .and_then(|size| size.checked_next_multiple_of(ALIGN))
            .expect("arena allocation fits in the address space");
        if size > self.left.get() {
            self.grow(size);
        }
        let start = self.free.get();
        self.left.set(self.left.get() - size);
        // SAFETY: at least `size` bytes remain in the current chunk.
        self.free.set(unsafe { start.add(size) });
        start.cast()
    }

    pub(super) fn expect(&self, bytes: usize) {
        if self.head.get().is_none() {
            self.push(bytes.clamp(FIRST, LARGEST));
        }
    }

    #[cold]
    #[inline(never)]
    fn grow(&self, size: usize) {
        // SAFETY: a linked chunk stays live until this arena releases it.
        let last = self.head.get().map_or(0, |c| unsafe { c.as_ref() }.size);
        self.push(last.saturating_mul(2).clamp(FIRST, LARGEST).max(size));
    }

    fn push(&self, size: usize) {
        let layout = Chunk::layout(size);
        // SAFETY: the layout includes a nonempty header.
        let Some(chunk) = NonNull::new(unsafe { alloc(layout) }.cast::<Chunk>()) else {
            handle_alloc_error(layout)
        };
        let next = self.head.replace(Some(chunk));
        if next.is_none() {
            self.tail.set(Some(chunk));
        }
        // SAFETY: the allocation starts with room for an aligned header,
        // followed by `size` usable bytes.
        unsafe {
            chunk.write(Chunk { next, size });
            self.free.set(chunk.cast::<u8>().add(HEADER));
        }
        self.left.set(size);
    }

    /// Take all chunks from a donor without moving their contents. The
    /// current chunk stays at the front to use its remaining space.
    pub(super) fn adopt(&self, donor: &Self) {
        let (Some(first), Some(last)) = (donor.head.take(), donor.tail.take()) else {
            return;
        };
        let left = donor.left.replace(0);
        let Some(head) = self.head.get() else {
            self.head.set(Some(first));
            self.tail.set(Some(last));
            self.left.set(left);
            self.free.set(donor.free.get());
            return;
        };
        // SAFETY: the lists are disjoint and all of their headers are live.
        // Only these private links change.
        unsafe {
            let next = (*head.as_ptr()).next.replace(first);
            (*last.as_ptr()).next = next;
        }
        if self.tail.get() == Some(head) {
            self.tail.set(Some(last));
        }
    }

    /// Forget all contents. Keep the current chunk if it has at most `keep`
    /// usable bytes.
    #[inline]
    pub(super) fn reset(&mut self, keep: usize) {
        let Some(head) = self.head.get() else {
            return;
        };
        // SAFETY: every list has dropped its nodes. The head stays linked
        // only if it remains allocated.
        unsafe {
            let size = head.as_ref().size;
            if size <= keep {
                Self::release((*head.as_ptr()).next.take());
                self.tail.set(Some(head));
                self.free.set(head.cast::<u8>().add(HEADER));
                self.left.set(size);
            } else {
                Self::release(self.head.take());
                *self = Self::default();
            }
        }
    }

    /// # Safety
    /// No pointer into these chunks may be used again.
    unsafe fn release(mut next: Option<NonNull<Chunk>>) {
        while let Some(chunk) = next {
            // SAFETY: each chunk belongs to one list and was allocated with
            // the layout for its recorded size. Read the link first.
            unsafe {
                next = chunk.as_ref().next;
                dealloc(chunk.as_ptr().cast(), Chunk::layout(chunk.as_ref().size));
            }
        }
    }
}

impl Drop for Bump {
    fn drop(&mut self) {
        // SAFETY: the arena drops its lists before this field.
        unsafe { Self::release(self.head.take()) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEEP: usize = 16 * 1024;

    fn put<T>(bump: &Bump, value: T) -> NonNull<T> {
        let place = bump.array::<T>(1);
        // SAFETY: the fresh allocation is aligned and writable.
        unsafe { place.write(value) };
        place
    }

    fn count(bump: &Bump) -> usize {
        std::iter::successors(bump.head.get(), |c| unsafe { c.as_ref() }.next).count()
    }

    #[test]
    fn adopted_chunks_keep_their_contents_and_the_list_tail() {
        // Cover empty, single and longer lists on both sides, then adopt
        // again to check that the tail was still correct.
        for n in [0, 1, 200] {
            for m in [0, 1, 200] {
                let target = Bump::default();
                let mut values = Vec::new();
                for (seed, count) in [(1u64, n), (2, m), (3, 90)] {
                    let donor = Bump::default();
                    for i in 0..count {
                        let value = seed * 1000 + i;
                        let bump = if seed == 1 { &target } else { &donor };
                        values.push((put(bump, [value; 3]), value));
                    }
                    let before = self::count(&target) + self::count(&donor);
                    target.adopt(&donor);
                    assert_eq!(self::count(&target), before);
                    assert_eq!(self::count(&donor), 0);
                    // The donor is empty but usable.
                    put(&donor, 7u8);
                }
                values.push((put(&target, [9; 3]), 9));
                for (ptr, value) in values {
                    // SAFETY: the target owns every chunk.
                    assert_eq!(unsafe { ptr.read() }, [value; 3]);
                }
            }
        }
    }

    #[test]
    fn a_reset_keeps_one_bounded_chunk() {
        let mut bump = Bump::default();
        for _ in 0..100 {
            put(&bump, [1u64; 4]);
        }
        assert!(count(&bump) > 1);
        bump.reset(KEEP);
        assert_eq!(count(&bump), 1);
        let first = put(&bump, 5u8);
        bump.reset(KEEP);
        assert_eq!(put(&bump, 6u8), first);
        bump.array::<u64>(KEEP);
        bump.reset(KEEP);
        assert_eq!(count(&bump), 0);
        put(&bump, 1u8);
    }
}

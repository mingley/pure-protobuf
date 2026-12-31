//! The slots of one repeated field.
//!
//! An edit through a generated proxy already has exclusive access, and a
//! read through one excludes writers. Both only look at the borrow count.
//! The raw API counts its borrows and panics on a conflict.
use super::FieldKind;
use super::arena::ArenaInner;
use std::cell::UnsafeCell;
use std::mem::ManuallyDrop;
use std::ops::{Deref, DerefMut};
use std::ptr::NonNull;
use std::sync::atomic::{AtomicPtr, AtomicUsize, Ordering};

/// Room for the first slots, which come from the arena if possible.
pub(super) const FIRST: usize = 4;
/// Longer lists put their slots on the heap at once.
const INSIDE: usize = 32;

/// A vector of slots that starts inside its arena and moves to the heap
/// when it outgrows that. Slots own nothing, so neither needs a destructor
/// for them.
#[derive(Debug)]
pub struct Slots {
    ptr: NonNull<FieldKind>,
    len: usize,
    cap: usize,
    home: Home,
}

/// As wide as the other parts, so that no padding gets copied with them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(usize)]
enum Home {
    Arena,
    Heap,
}

impl Default for Slots {
    fn default() -> Self {
        Vec::new().into()
    }
}

impl From<Vec<FieldKind>> for Slots {
    #[inline]
    fn from(items: Vec<FieldKind>) -> Self {
        let mut items = ManuallyDrop::new(items);
        Self {
            // SAFETY: a vector's pointer is never null.
            ptr: unsafe { NonNull::new_unchecked(items.as_mut_ptr()) },
            len: items.len(),
            cap: items.capacity(),
            home: Home::Heap,
        }
    }
}

impl Slots {
    /// Room for `cap` slots inside the arena that will hold this list.
    #[inline]
    pub(super) fn inside(arena: &ArenaInner, cap: usize) -> Self {
        Self {
            ptr: arena.slot_room(cap),
            len: 0,
            cap,
            home: Home::Arena,
        }
    }

    /// Room for one more slot, which [`added`](Self::added) then counts.
    #[inline]
    pub(super) fn next(&mut self) -> NonNull<FieldKind> {
        self.reserve(1);
        // SAFETY: the reservation leaves room after the last slot.
        unsafe { self.ptr.add(self.len) }
    }

    /// # Safety
    /// [`next`](Self::next) must have been written since the last change.
    #[inline]
    pub(super) unsafe fn added(&mut self) {
        self.len += 1;
    }

    /// Move the contents into a vector with room for `more` slots.
    fn take(&mut self, more: usize) -> Vec<FieldKind> {
        let old = std::mem::take(self);
        if old.home == Home::Heap {
            let old = ManuallyDrop::new(old);
            // SAFETY: these parts came from a vector, which `old` no longer
            // frees.
            let mut items = unsafe { Vec::from_raw_parts(old.ptr.as_ptr(), old.len, old.cap) };
            items.reserve(more);
            return items;
        }
        let mut items = Vec::with_capacity((old.len + more).max(2 * old.cap));
        items.extend_from_slice(&old);
        items
    }

    #[inline]
    pub fn as_slice(&self) -> &[FieldKind] {
        self
    }

    pub(super) fn capacity(&self) -> usize {
        self.cap
    }

    #[inline]
    pub fn reserve(&mut self, more: usize) {
        if more > self.cap - self.len {
            self.grow(more);
        }
    }

    #[cold]
    #[inline(never)]
    fn grow(&mut self, more: usize) {
        *self = self.take(more).into();
    }

    #[inline]
    pub fn push(&mut self, item: FieldKind) {
        // SAFETY: this writes the next slot before counting it.
        unsafe {
            self.next().write(item);
            self.added();
        }
    }

    #[inline]
    pub fn clear(&mut self) {
        self.len = 0;
    }
}

impl Extend<FieldKind> for Slots {
    #[inline]
    fn extend<I: IntoIterator<Item = FieldKind>>(&mut self, items: I) {
        // The vector's own loop is faster than one push at a time.
        let items = items.into_iter();
        let mut all = self.take(items.size_hint().0);
        let restore = Restore(self, &mut all);
        restore.1.extend(items);
        restore.finish();
    }
}

/// Puts a vector back even if its iterator unwinds.
struct Restore<'a>(&'a mut Slots, &'a mut Vec<FieldKind>);

impl Restore<'_> {
    fn finish(self) {}
}

impl Drop for Restore<'_> {
    fn drop(&mut self) {
        *self.0 = std::mem::take(self.1).into();
    }
}

impl Deref for Slots {
    type Target = [FieldKind];
    #[inline]
    fn deref(&self) -> &[FieldKind] {
        // SAFETY: the first `len` slots are initialized. The arena or the
        // heap keeps them in place for as long as this value.
        unsafe { std::slice::from_raw_parts(self.ptr.as_ptr(), self.len) }
    }
}

impl DerefMut for Slots {
    #[inline]
    fn deref_mut(&mut self) -> &mut [FieldKind] {
        // SAFETY: as for `deref`, with exclusive access.
        unsafe { std::slice::from_raw_parts_mut(self.ptr.as_ptr(), self.len) }
    }
}

impl Drop for Slots {
    #[inline]
    fn drop(&mut self) {
        if self.home == Home::Heap && self.cap != 0 {
            // SAFETY: these parts came from a vector.
            drop(unsafe { Vec::from_raw_parts(self.ptr.as_ptr(), self.len, self.cap) });
        }
    }
}

const WRITER: usize = usize::MAX;

/// Slots with a count of their raw borrows.
#[derive(Debug)]
pub(super) struct List {
    borrows: AtomicUsize,
    slots: UnsafeCell<Slots>,
}

impl From<Slots> for List {
    #[inline]
    fn from(slots: Slots) -> Self {
        Self {
            borrows: AtomicUsize::new(0),
            slots: UnsafeCell::new(slots),
        }
    }
}

#[cold]
#[inline(never)]
#[expect(
    clippy::panic,
    reason = "retain RefCell's panic on conflicting raw borrows"
)]
fn conflict() -> ! {
    panic!("conflicting collection borrow")
}

impl List {
    pub(super) fn borrow(&self) -> ListRef<'_> {
        let mut readers = self.borrows.load(Ordering::Relaxed);
        loop {
            if readers >= WRITER - 1 {
                conflict();
            }
            match self.borrows.compare_exchange_weak(
                readers,
                readers + 1,
                Ordering::Acquire,
                Ordering::Relaxed,
            ) {
                Ok(_) => break,
                Err(now) => readers = now,
            }
        }
        ListRef(self)
    }

    pub(super) fn borrow_mut(&self) -> ListMut<'_> {
        let taken = self
            .borrows
            .compare_exchange(0, WRITER, Ordering::Acquire, Ordering::Relaxed);
        if taken.is_err() {
            conflict();
        }
        ListMut(self)
    }

    /// The number of slots. No other thread can write, because a list is not
    /// `Sync` and generated readers exclude writers.
    #[inline]
    pub(super) fn len(&self) -> usize {
        // SAFETY: the result is only used to copy the length.
        unsafe { self.shared() }.len()
    }

    /// Read without counting the borrow.
    ///
    /// # Safety
    /// Nobody may write to this list while the result is in use.
    #[inline(always)]
    pub(super) unsafe fn shared(&self) -> &Slots {
        if self.borrows.load(Ordering::Relaxed) == WRITER {
            conflict();
        }
        // SAFETY: guaranteed by the caller.
        unsafe { &*self.slots.get() }
    }

    /// Write without counting the borrow.
    ///
    /// # Safety
    /// Nobody else may use this list or its slots while the result is in use.
    #[inline(always)]
    #[expect(clippy::mut_from_ref, reason = "the caller has exclusive access")]
    pub(super) unsafe fn exclusive(&self) -> &mut Slots {
        if self.borrows.load(Ordering::Relaxed) != 0 {
            conflict();
        }
        // SAFETY: guaranteed by the caller.
        unsafe { &mut *self.slots.get() }
    }

    /// As [`exclusive`](Self::exclusive), with room for one more slot. A
    /// list's first slots go into the arena that `owner` finds.
    ///
    /// # Safety
    /// As for `exclusive`. The owner must be the arena that holds this list.
    #[inline(always)]
    #[expect(clippy::mut_from_ref, reason = "the caller has exclusive access")]
    pub(super) unsafe fn exclusive_room(
        &self,
        owner: impl FnOnce() -> Option<std::rc::Rc<ArenaInner>>,
    ) -> &mut Slots {
        // SAFETY: guaranteed by the caller.
        let slots = unsafe { self.exclusive() };
        if slots.cap == 0 {
            if let Some(owner) = owner() {
                *slots = Slots::inside(&owner, FIRST);
            }
        }
        slots
    }
}

/// A counted shared borrow of a list's slots.
#[derive(Debug)]
pub struct ListRef<'a>(&'a List);

impl Deref for ListRef<'_> {
    type Target = Slots;
    #[inline]
    fn deref(&self) -> &Slots {
        // SAFETY: the count excludes writers until this guard drops.
        unsafe { &*self.0.slots.get() }
    }
}

impl Drop for ListRef<'_> {
    #[inline]
    fn drop(&mut self) {
        self.0.borrows.fetch_sub(1, Ordering::Release);
    }
}

/// A counted exclusive borrow of a list's slots.
#[derive(Debug)]
pub struct ListMut<'a>(&'a List);

impl Deref for ListMut<'_> {
    type Target = Slots;
    #[inline]
    fn deref(&self) -> &Slots {
        // SAFETY: this guard is the only borrow.
        unsafe { &*self.0.slots.get() }
    }
}

impl DerefMut for ListMut<'_> {
    #[inline]
    fn deref_mut(&mut self) -> &mut Slots {
        // SAFETY: this guard is the only borrow.
        unsafe { &mut *self.0.slots.get() }
    }
}

impl Drop for ListMut<'_> {
    #[inline]
    fn drop(&mut self) {
        self.0.borrows.store(0, Ordering::Release);
    }
}

/// The slots of a parsed list, once somebody needs them. Their address is
/// the identity in each `ByteIndex`.
#[derive(Debug, Default)]
pub(super) struct Edits(AtomicPtr<Node>);

#[derive(Debug)]
struct Node {
    list: List,
    heap: bool,
}

impl Edits {
    #[inline(always)]
    pub(super) const fn none() -> Self {
        Self(AtomicPtr::new(std::ptr::null_mut()))
    }

    #[inline]
    pub(super) fn get(&self) -> Option<&List> {
        // SAFETY: a published node stays in place until `self` drops.
        unsafe { self.0.load(Ordering::Acquire).as_ref() }.map(|node| &node.list)
    }

    /// The identity of the published slots.
    #[inline]
    pub(super) fn owner(&self) -> usize {
        self.0.load(Ordering::Acquire).addr()
    }

    /// Publish slots from any reader. Only one of two racing nodes stays.
    #[cold]
    #[inline(never)]
    pub(super) fn publish(&self, fill: impl FnOnce(usize) -> Slots) -> &List {
        let node = Box::into_raw(Box::new(Node {
            list: Slots::default().into(),
            heap: true,
        }));
        let new = Self(AtomicPtr::new(node));
        // SAFETY: nobody else has seen this node.
        unsafe { *(*node).list.slots.get() = fill(node.addr()) };
        let null = std::ptr::null_mut();
        let old = self
            .0
            .compare_exchange(null, node, Ordering::AcqRel, Ordering::Acquire);
        let node = match old {
            Ok(_) => {
                std::mem::forget(new);
                node
            }
            Err(first) => first,
        };
        // SAFETY: a published node stays in place until `self` drops.
        unsafe { &(*node).list }
    }

    /// Publish slots that live in the arena, with room for a few more.
    ///
    /// # Safety
    /// Nobody else may use this list, which must be in the given arena.
    pub(super) unsafe fn publish_inside(
        &self,
        arena: &ArenaInner,
        items: impl ExactSizeIterator<Item = u32>,
    ) -> &List {
        let node = arena.slot_room::<Node>(1);
        let owner = node.addr().get();
        let index = |index| FieldKind::ByteIndex { owner, index };
        let slots = if items.len() <= INSIDE {
            // Most edits of a short run add to it.
            let cap = items.len().next_multiple_of(FIRST) + FIRST;
            let mut slots = Slots::inside(arena, cap);
            for (at, item) in items.enumerate().take(cap) {
                // SAFETY: the room holds `cap` slots.
                unsafe { slots.ptr.add(at).write(index(item)) };
                slots.len = at + 1;
            }
            slots
        } else {
            items.map(index).collect::<Vec<_>>().into()
        };
        // SAFETY: the arena keeps this fresh room until after `self` drops.
        unsafe {
            node.write(Node {
                list: slots.into(),
                heap: false,
            });
            self.0.store(node.as_ptr(), Ordering::Release);
            &(*node.as_ptr()).list
        }
    }
}

impl Drop for Edits {
    #[inline]
    fn drop(&mut self) {
        let node = *self.0.get_mut();
        if node.is_null() {
            return;
        }
        // SAFETY: this is the last use of the node. Its arena, if it lives
        // in one, frees its chunks after dropping its lists.
        unsafe {
            if (*node).heap {
                drop(Box::from_raw(node));
            } else {
                node.drop_in_place();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::Arena;
    use std::panic::{AssertUnwindSafe, catch_unwind};

    fn numbers(slots: &[FieldKind]) -> Vec<u32> {
        let number = |slot: &FieldKind| match *slot {
            FieldKind::U32(n) => n,
            other => panic!("unexpected {other:?}"),
        };
        slots.iter().map(number).collect()
    }

    #[test]
    fn slots_move_from_the_arena_to_the_heap() {
        for extend in [false, true] {
            for first in 0..=FIRST + 1 {
                let arena = Arena::new();
                let owner = arena.storage();
                let list = List::from(Slots::default());
                for n in 0..first as u32 {
                    // SAFETY: this test is the only user of the list.
                    let slots = unsafe { list.exclusive_room(|| Some(owner.clone())) };
                    slots.push(FieldKind::U32(n));
                }
                let heap = first == 0 || first > FIRST;
                assert_eq!(list.borrow().home == Home::Heap, heap);
                let more = (first as u32..40).map(FieldKind::U32);
                if extend {
                    list.borrow_mut().extend(more);
                } else {
                    more.for_each(|slot| list.borrow_mut().push(slot));
                }
                assert_eq!(numbers(&list.borrow()), (0..40).collect::<Vec<_>>());
                list.borrow_mut().clear();
                assert!(list.borrow().is_empty());
            }
        }
    }

    #[test]
    fn an_unwinding_iterator_keeps_what_it_gave() {
        let mut slots = Slots::from(vec![FieldKind::U32(0)]);
        let result = catch_unwind(AssertUnwindSafe(|| {
            slots.extend((1..9).map(|n| {
                assert!(n < 3, "stop");
                FieldKind::U32(n)
            }));
        }));
        assert!(result.is_err());
        assert_eq!(numbers(&slots), [0, 1, 2]);
    }

    #[test]
    fn conflicting_borrows_panic_and_leave_the_list_usable() {
        let list = List::from(Slots::default());
        let fails = |work: &dyn Fn()| catch_unwind(AssertUnwindSafe(work)).is_err();
        let read = (list.borrow(), list.borrow());
        assert!(fails(&|| drop(list.borrow_mut())));
        // SAFETY: the count is checked before the slots are used.
        assert!(fails(&|| unsafe { list.exclusive() }.clear()));
        drop(read);
        let write = list.borrow_mut();
        assert!(fails(&|| drop(list.borrow())));
        assert!(fails(&|| drop(list.borrow_mut())));
        // SAFETY: as above.
        assert!(fails(&|| assert!(unsafe { list.shared() }.is_empty())));
        drop(write);
        list.borrow_mut().push(FieldKind::U32(1));
        assert_eq!(list.borrow().len(), 1);
    }

    #[test]
    fn racing_readers_agree_on_one_set_of_slots() {
        struct Shared(Edits);
        // SAFETY: the threads below only publish and read numbers.
        unsafe impl Sync for Shared {}
        let shared = &Shared(Edits::none());
        let find = move || {
            let shared: &Shared = shared;
            let list = match shared.0.get() {
                Some(list) => list,
                None => shared.0.publish(|_| vec![FieldKind::U32(7)].into()),
            };
            assert_eq!(numbers(&list.borrow()), [7]);
            std::ptr::from_ref(list).addr()
        };
        std::thread::scope(|scope| {
            let threads = [(); 4].map(|()| scope.spawn(find));
            let found = threads.map(|t| t.join().unwrap());
            assert!(found.iter().all(|&at| at == found[0]));
        });
    }
}

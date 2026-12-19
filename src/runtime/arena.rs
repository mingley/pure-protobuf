#![allow(
    clippy::unimplemented,
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "null MiniTable/MessagePtr is a rust_out kernel invariant, not a user Result"
)]

use super::byte_run::ArrayItems;
use super::layout::FieldSlots;
use crate::wire::UnknownFields;
use std::cell::{Cell, OnceCell, RefCell, RefMut, UnsafeCell};
use std::fmt::Debug;
use std::marker::PhantomPinned;
use std::pin::Pin;
use std::ptr::{NonNull, addr_of_mut};
use std::rc::Rc;

use super::{FieldKind, MiniTablePtr, MsgData, RawArrayInner, RawMapInner};

struct MessageNode {
    data: MsgData,
    next: Option<NonNull<MessageNode>>,
}

/// Owns a chain of boxed nodes. A nonempty chain's tail has no successor.
/// Generated message pointers refer only to `data`; links stay private.
#[derive(Debug, Default)]
struct MessageList {
    head: Option<NonNull<MessageNode>>,
    tail: Option<NonNull<MessageNode>>,
}

impl MessageList {
    fn push(&mut self, data: MsgData) -> *mut MsgData {
        let node = Box::new(MessageNode {
            data,
            next: self.head,
        });
        let ptr = NonNull::new(Box::into_raw(node)).expect("Box has a nonnull pointer");
        self.head = Some(ptr);
        if self.tail.is_none() {
            self.tail = Some(ptr);
        }
        // SAFETY: this fresh node is now owned by the list. Its data stays at
        // the same address through list growth and transfer between arenas.
        unsafe { addr_of_mut!((*ptr.as_ptr()).data) }
    }

    fn append(&mut self, other: &mut Self) {
        let Some(head) = other.head.take() else {
            return;
        };
        if let Some(tail) = self.tail {
            // SAFETY: these are disjoint lists. The tail and its private link
            // are live. Write only the link, preserving pointers to its data.
            unsafe { addr_of_mut!((*tail.as_ptr()).next).write(Some(head)) };
        } else {
            self.head = Some(head);
        }
        self.tail = other.tail.take();
    }
}

impl Drop for MessageList {
    fn drop(&mut self) {
        while let Some(ptr) = self.head {
            // SAFETY: each node originated in Box::into_raw and belongs to
            // exactly one list. Read its non-owning successor before dropping
            // this Box. The next iteration reclaims the successor.
            let node = unsafe { Box::from_raw(ptr.as_ptr()) };
            self.head = node.next;
        }
    }
}

// One allocation per array or map. Generated getters
// can keep raw pointers into the payload across list growth and fusion.
// Pinning the private node leaves the public payload types unchanged.
struct StableNode<T> {
    data: T,
    next: Cell<Option<Pin<Box<StableNode<T>>>>>,
    _pin: PhantomPinned,
}

impl<T: Debug> Debug for StableNode<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Formatting a deep arena must not traverse the chain recursively.
        f.debug_struct("StableNode")
            .field("data", &self.data)
            .finish_non_exhaustive()
    }
}

#[derive(Debug)]
struct StableList<T> {
    head: Option<Pin<Box<StableNode<T>>>>,
}

impl<T> Default for StableList<T> {
    fn default() -> Self {
        Self { head: None }
    }
}

impl<T> StableList<T> {
    fn insert(&mut self, data: T) -> &T {
        let node = Box::pin(StableNode {
            data,
            next: Cell::new(self.head.take()),
            _pin: PhantomPinned,
        });
        &self.head.insert(node).data
    }

    fn pop(&mut self) -> Option<Pin<Box<StableNode<T>>>> {
        let node = self.head.take()?;
        self.head = node.next.take();
        Some(node)
    }

    fn transfer(&mut self, donor: &mut Self, mut adopt: impl FnMut(&T)) {
        while let Some(node) = donor.pop() {
            adopt(&node.data);
            node.next.set(self.head.take());
            self.head = Some(node);
        }
    }
}

impl<T> Drop for StableList<T> {
    fn drop(&mut self) {
        // Detach each successor before dropping its predecessor.
        while self.pop().is_some() {}
    }
}

pub(super) const BYTE_BLOCK: usize = 8;
#[cfg(test)]
pub(super) const MIN_BYTE_RUN: usize = 256;
pub(super) static EMPTY_BYTES: Vec<u8> = Vec::new();

#[derive(Debug, Default)]
struct Overflow {
    roots: Vec<Rc<ArenaInner>>,
    msgs: MessageList,
    arrays: StableList<RawArrayInner>,
    maps: StableList<RawMapInner>,
    #[allow(
        clippy::vec_box,
        reason = "FieldKind::Bytes points to stable Vec headers owned across arena fusion"
    )]
    bytes: Vec<Box<Vec<u8>>>,
}

// One in-place child handles a common message or collection field without
// allocating the overflow list. Its address is stable even after fusion.
#[derive(Debug)]
enum Child {
    Message(UnsafeCell<MsgData>),
    Array(RawArrayInner),
    Map(RawMapInner),
}

// The Rc pins the root and its first child. The message pointer must stay
// writable while another field or the overflow list is being initialized.
#[derive(Debug, Default)]
pub struct ArenaInner {
    message: OnceCell<UnsafeCell<MsgData>>,
    child: OnceCell<Child>,
    overflow: RefCell<Option<Box<Overflow>>>,
}

impl ArenaInner {
    fn first_array(&self) -> Option<&RawArrayInner> {
        match self.child.get() {
            Some(Child::Array(array)) => Some(array),
            _ => None,
        }
    }

    fn first_map(&self) -> Option<&RawMapInner> {
        match self.child.get() {
            Some(Child::Map(map)) => Some(map),
            _ => None,
        }
    }

    fn child_owner(&self) -> Option<&Cell<std::rc::Weak<ArenaInner>>> {
        match self.child.get()? {
            Child::Array(array) => Some(&array.owner),
            Child::Map(map) => Some(&map.owner),
            Child::Message(_) => None,
        }
    }

    fn overflow_mut(&self) -> RefMut<'_, Overflow> {
        RefMut::map(self.overflow.borrow_mut(), |slot| {
            slot.get_or_insert_default().as_mut()
        })
    }
}

// Rc operations stay on the thread exclusively allocating or transferring
// this arena. Shared generated views read only published message data.
#[derive(Default)]
pub struct Arena {
    inner: Cell<Option<Rc<ArenaInner>>>,
}

thread_local! {
    // At most one spare allocation per thread. All payload owners have
    // been dropped. The unused storage is not scrubbed.
    static SPARE: Cell<Option<Rc<ArenaInner>>> = const { Cell::new(None) };
}

impl Drop for Arena {
    fn drop(&mut self) {
        let Some(mut owner) = self.inner.take() else {
            return;
        };
        if Rc::strong_count(&owner) == 1 {
            if let Some(link) = owner.child_owner() {
                // Discard the arena's own weak link before testing
                // exclusivity. Never cache a still-observable arena.
                drop(link.take());
            }
            // Retire transferred roots and their private weak links before
            // checking whether anyone can still observe the empty arena.
            drop(owner.overflow.borrow_mut().take());
        }
        let Some(spare) = Rc::get_mut(&mut owner) else {
            return;
        };
        // Replacing each cell drops its contents in place. Taking the old
        // values would first move both arena payloads onto the stack.
        spare.message = OnceCell::new();
        spare.child = OnceCell::new();
        let _ = SPARE.try_with(|slot| slot.set(Some(owner)));
    }
}

impl Debug for Arena {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Arena").finish_non_exhaustive()
    }
}

impl Arena {
    pub fn new() -> Self {
        Self::default()
    }

    // Only the generated owner can retire the whole arena. Keep its root
    // for scalar, string and unknown fields, which clear their own storage.
    pub(super) fn has_child_allocations(&mut self) -> bool {
        self.inner
            .get_mut()
            .as_ref()
            .is_some_and(|root| root.child.get().is_some() || root.overflow.borrow().is_some())
    }

    fn empty_message(mt: MiniTablePtr) -> MsgData {
        // SAFETY: the associated table outlives this message.
        let n = unsafe { mt.0.as_ref() }.map_or(0, |t| t.fields.len());
        MsgData {
            slots: FieldSlots::new(n),
            strs: Default::default(),
            unknown: UnknownFields::default(),
            mt,
        }
    }

    pub(super) fn with_message(mt: MiniTablePtr) -> (Self, *mut MsgData) {
        let owner = SPARE
            .try_with(Cell::take)
            .ok()
            .flatten()
            .unwrap_or_default();
        owner
            .message
            .set(UnsafeCell::new(Self::empty_message(mt)))
            .expect("empty spare");
        let raw = owner.message.get().expect("new root").get();
        (Self::from_owner(owner), raw)
    }

    pub(super) fn from_owner(inner: Rc<ArenaInner>) -> Self {
        Self {
            inner: Cell::new(Some(inner)),
        }
    }

    // Retrieving ownership is only needed during exclusive allocation or
    // transfer. A former donor starts a fresh arena on its next allocation.
    pub(super) fn storage(&self) -> Rc<ArenaInner> {
        let owner = self.inner.take().unwrap_or_default();
        self.inner.set(Some(Rc::clone(&owner)));
        owner
    }

    /// Transfer all current allocations from `other` into this arena.
    /// References into the transferred storage now depend on `self` alone.
    /// Future allocations in `other` remain independent.
    ///
    /// # Safety
    /// The caller must control both arenas and all handles to the donor's
    /// allocations. Stop using the donor message after transfer. Any remaining
    /// pointers must be bound to the destination's lifetime and exclusive
    /// mutation rules. The arenas must not be accessed concurrently.
    ///
    /// ```compile_fail
    /// use pbrs::runtime::Arena;
    /// let source = Arena::new();
    /// Arena::new().fuse(&source);
    /// ```
    pub unsafe fn fuse(&self, other: &Arena) {
        if std::ptr::eq(self, other) {
            return;
        }
        let Some(donor) = other.inner.take() else {
            return;
        };
        let target = self.storage();
        if Rc::ptr_eq(&target, &donor) {
            other.inner.set(Some(donor));
            return;
        }
        let adopt = |array: &RawArrayInner| array.owner.set(Rc::downgrade(&target));
        let mut dest = target.overflow_mut();
        // Flatten transferred owners. No donor remains reachable from the
        // emptied handle and drop never has to walk a recursive chain.
        if let Some(mut source) = donor.overflow.borrow_mut().take() {
            dest.msgs.append(&mut source.msgs);
            dest.bytes.append(&mut source.bytes);
            dest.arrays.transfer(&mut source.arrays, adopt);
            dest.maps.transfer(&mut source.maps, |map| {
                map.owner.set(Rc::downgrade(&target));
            });
            for root in &source.roots {
                if let Some(link) = root.child_owner() {
                    link.set(Rc::downgrade(&target));
                }
            }
            if dest.roots.is_empty() {
                dest.roots = source.roots;
            } else {
                dest.roots.append(&mut source.roots);
            }
        }
        if let Some(link) = donor.child_owner() {
            link.set(Rc::downgrade(&target));
        }
        if donor.message.get().is_some() || donor.child.get().is_some() {
            dest.roots.push(donor)
        }
    }

    pub(crate) fn alloc_msg(&self, mt: MiniTablePtr) -> *mut MsgData {
        let owner = self.storage();
        if owner.message.get().is_none() {
            return owner
                .message
                .get_or_init(|| UnsafeCell::new(Self::empty_message(mt)))
                .get();
        }
        if owner.child.get().is_none() {
            let child = owner
                .child
                .get_or_init(|| Child::Message(UnsafeCell::new(Self::empty_message(mt))));
            if let Child::Message(value) = child {
                return value.get();
            }
        }
        owner.overflow_mut().msgs.push(Self::empty_message(mt))
    }

    pub(crate) fn alloc_array(&self) -> *const RawArrayInner {
        self.alloc_array_with_items(Vec::new())
    }

    #[inline]
    pub(super) fn alloc_array_with_items(&self, items: Vec<FieldKind>) -> *const RawArrayInner {
        self.alloc_array_storage(items.into())
    }

    pub(super) fn alloc_array_storage(&self, items: ArrayItems) -> *const RawArrayInner {
        let owner = self.storage();
        let data = RawArrayInner {
            items,
            strs: RefCell::new(Vec::new()),
            owner: Rc::downgrade(&owner).into(),
        };
        if owner.child.get().is_none() {
            // Derive published pointers from a fresh shared borrow. A pointer
            // from the insertion borrow would be invalidated by a later weak
            // owner update on fusion.
            owner.child.set(Child::Array(data)).expect("fresh array");
            return owner.first_array().expect("installed array");
        }
        owner.overflow_mut().arrays.insert(data)
    }

    pub(crate) fn alloc_map(&self) -> *const RawMapInner {
        self.alloc_map_storage(Vec::new().into())
    }

    pub(super) fn alloc_map_storage(&self, entries: super::map::MapStorage) -> *const RawMapInner {
        let owner = self.storage();
        let data = RawMapInner {
            entries,
            strs: RefCell::new(Vec::new()),
            owner: Rc::downgrade(&owner).into(),
        };
        if owner.child.get().is_none() {
            owner.child.set(Child::Map(data)).expect("fresh map");
            return owner.first_map().expect("installed map");
        }
        owner.overflow_mut().maps.insert(data)
    }

    pub(crate) fn alloc_bytes(&self, bytes: Vec<u8>) -> *const Vec<u8> {
        let owner = self.storage();
        let mut more = owner.overflow_mut();
        more.bytes.push(Box::new(bytes));
        more.bytes
            .last()
            .expect("bytes were just inserted")
            .as_ref() as *const Vec<u8>
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod reuse_tests;

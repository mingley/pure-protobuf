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

// The Rc pins the first message and array. The message pointer must stay
// writable while another field or the overflow list is being initialized.
#[derive(Debug, Default)]
pub struct ArenaInner {
    message: OnceCell<UnsafeCell<MsgData>>,
    array: OnceCell<RawArrayInner>,
    overflow: RefCell<Option<Box<Overflow>>>,
}

impl ArenaInner {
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

impl Debug for Arena {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Arena").finish_non_exhaustive()
    }
}

impl Arena {
    pub fn new() -> Self {
        Self::default()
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
        let owner = Rc::new(ArenaInner {
            message: OnceCell::from(UnsafeCell::new(Self::empty_message(mt))),
            ..ArenaInner::default()
        });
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
                if let Some(array) = root.array.get() {
                    adopt(array);
                }
            }
            if dest.roots.is_empty() {
                dest.roots = source.roots;
            } else {
                dest.roots.append(&mut source.roots);
            }
        }
        if let Some(array) = donor.array.get() {
            adopt(array);
        }
        if donor.message.get().is_some() || donor.array.get().is_some() {
            dest.roots.push(donor)
        }
    }

    pub(crate) fn alloc_msg(&self, mt: MiniTablePtr) -> *mut MsgData {
        let data = Self::empty_message(mt);
        let owner = self.storage();
        if owner.message.get().is_none() {
            owner
                .message
                .set(UnsafeCell::new(data))
                .expect("fresh message");
            return owner.message.get().expect("installed message").get();
        }
        owner.overflow_mut().msgs.push(data)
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
        if owner.array.get().is_none() {
            // Derive published pointers from a fresh shared borrow. A pointer
            // from the insertion borrow would be invalidated by a later weak
            // owner update on fusion.
            owner.array.set(data).expect("fresh array");
            return owner.array.get().expect("installed array");
        }
        owner.overflow_mut().arrays.insert(data)
    }

    pub(crate) fn alloc_map(&self) -> *const RawMapInner {
        let owner = self.storage();
        owner.overflow_mut().maps.insert(RawMapInner {
            entries: Vec::new().into(),
            strs: RefCell::new(Vec::new()),
            owner: Rc::downgrade(&owner).into(),
        })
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
mod tests {
    use super::*;
    use crate::runtime::{RawArrayInner, kernel_array_push};

    #[test]
    fn map_addresses_and_owners_survive_growth_and_fusion() {
        let parent = Arena::new();
        let source = Arena::new();
        let map = source.alloc_map();
        for _ in 0..8 {
            source.alloc_map();
            parent.alloc_map();
        }
        // SAFETY: both arenas are exclusively controlled here. After fusion
        // the original map handle is bound to the live parent.
        unsafe {
            parent.fuse(&source);
            drop(source);
            let map = &*map;
            assert!(Rc::ptr_eq(&map.owner().unwrap(), &parent.storage()));
            map.entries.borrow_mut().push((vec![1], FieldKind::U32(2)));
            assert!(matches!(
                map.entries.borrow().as_slice(),
                [(_, FieldKind::U32(2))]
            ));
        }
    }

    #[test]
    fn repeated_root_and_first_array_stay_pinned_through_fusion() {
        use crate::runtime::{FieldType, MiniField, MiniTable};

        let table = MiniTable {
            fields: vec![MiniField {
                number: 1,
                ty: FieldType::UInt32,
                repeated: true,
                packed: false,
                proto3_singular: false,
                required: false,
                is_map: false,
                sub: MiniTablePtr::dangling(),
                closed_enum: None,
                oneof_group: 0,
            }],
            is_map: false,
            enforce_utf8: true,
        };
        let mt = MiniTablePtr(&table);
        let parent = Arena::new();
        let mut roots = Vec::new();
        for after in [false, true] {
            let source = Arena::new();
            let message = source.alloc_msg(mt);
            let bytes = source.alloc_bytes(vec![1, 2, 3]);
            if after {
                // SAFETY: no handles to the donor will be used independently.
                unsafe { parent.fuse(&source) };
            }
            let owner = if after { &parent } else { &source };
            let array = owner.alloc_array();
            let next = owner.alloc_array();
            assert_ne!(array, next);
            kernel_array_push(array, 17u32, None, None);
            // SAFETY: all roots and arrays are live and exclusively owned.
            unsafe { (&mut (*message).slots)[0] = FieldKind::Repeated(array) };
            if !after {
                // SAFETY: parent retains all donor handles until drop.
                unsafe { parent.fuse(&source) };
            }
            roots.push((message, bytes, array, next));
        }
        for _ in 0..12 {
            parent.alloc_msg(mt);
            parent.alloc_array();
            parent.alloc_bytes(vec![42]);
        }
        let destination = Arena::new();
        // SAFETY: the destination is the sole owner of all retained handles.
        unsafe { destination.fuse(&parent) };
        drop(parent);
        for (message, bytes, array, next) in roots {
            kernel_array_push(array, 18u32, None, None);
            // SAFETY: the destination owns all transferred storage.
            unsafe {
                assert!(matches!((&(*message).slots)[0],FieldKind::Repeated(raw) if raw==array));
                assert_eq!(&*bytes, &[1, 2, 3]);
                assert_eq!((*array).items.len(), 2);
                for item in [array, next] {
                    assert!(
                        (*item)
                            .owner()
                            .is_some_and(|owner| Rc::ptr_eq(&owner, &destination.storage()))
                    );
                }
            }
        }
    }

    #[test]
    fn array_addresses_and_owners_survive_growth_and_fusion() {
        for n in [0, 1, 2, 5] {
            for m in [0, 1, 2, 5] {
                let parent = Arena::new();
                let source = Arena::new();
                let mut raw = Vec::new();
                for (arena, count) in [(&parent, n), (&source, m)] {
                    for _ in 0..count {
                        let array = arena.alloc_array();
                        kernel_array_push(array, 41u32, None, None);
                        raw.push(array);
                    }
                }
                // SAFETY: all array handles stay with parent until its drop.
                unsafe {
                    parent.fuse(&source);
                    parent.fuse(&parent);
                    parent.fuse(&source);
                }
                drop(source);
                let last = parent.alloc_array();
                raw.push(last);
                for &array in &raw {
                    kernel_array_push(array, 42u32, None, None);
                }

                // Ownership order is private. Each header must still be
                // reachable exactly once, with all its original slots.
                let storage = parent.storage();
                let mut check = |array: &RawArrayInner| {
                    let index = raw
                        .iter()
                        .position(|&ptr| std::ptr::eq(array, ptr))
                        .unwrap();
                    let ptr = raw.swap_remove(index);
                    let owner = array.owner().unwrap();
                    assert!(Rc::ptr_eq(&owner, &storage));
                    let values = array.items.borrow();
                    if ptr == last {
                        assert!(matches!(values.as_slice(), [FieldKind::U32(42)]));
                    } else {
                        assert!(matches!(
                            values.as_slice(),
                            [FieldKind::U32(41), FieldKind::U32(42)]
                        ));
                    }
                };
                if let Some(array) = storage.array.get() {
                    check(array);
                }
                if let Some(more) = storage.overflow.borrow_mut().as_mut() {
                    for donor in &more.roots {
                        if let Some(array) = donor.array.get() {
                            check(array);
                        }
                    }
                    while let Some(node) = more.arrays.pop() {
                        check(&node.data);
                    }
                }
                assert!(raw.is_empty());
            }
        }
    }

    #[test]
    fn long_array_chains_transfer_format_and_drop_iteratively() {
        let parent = Arena::new();
        let source = Arena::new();
        let count = if cfg!(miri) { 32 } else { 16_384 };
        let donor = Rc::downgrade(&source.storage());
        for _ in 0..count {
            let _ = source.alloc_array();
        }
        // SAFETY: parent outlives every transferred pointer below.
        unsafe { parent.fuse(&source) };
        assert!(source.inner.take().is_none());
        assert_eq!(donor.weak_count(), 1);
        drop(source);
        let owner = Rc::downgrade(&parent.storage());
        assert_eq!(owner.weak_count(), count + 1);
        assert!(format!("{:?}", parent.storage()).contains("StableNode"));
        drop(parent);
        assert!(owner.upgrade().is_none());
    }
}

#![allow(
    clippy::unimplemented,
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "null MiniTable/MessagePtr is a rust_out kernel invariant, not a user Result"
)]

use super::byte_run::ArrayItems;
use super::layout::{Deferred, FieldSlots};
use super::list::Slots;
use crate::wire::UnknownFields;
use std::cell::{Cell, RefCell, RefMut};
use std::fmt::Debug;
use std::ops::Deref;
use std::ptr::{NonNull, addr_of_mut};
use std::rc::Rc;

mod bump;
mod place;
mod root;
mod spare;
use bump::Bump;
use place::Place;
pub(super) use root::Root;

use super::{FieldKind, MiniTablePtr, MsgData, RawArrayInner, RawMapInner};

struct MessageNode {
    data: MsgData,
    next: Option<NonNull<MessageNode>>,
}

/// Owns the contents of a chain of nodes in arena chunks. The chunks must
/// outlive the list. A nonempty chain's tail has no successor.
/// Generated message pointers refer only to `data`; links stay private.
#[derive(Debug, Default)]
struct MessageList {
    head: Option<NonNull<MessageNode>>,
    tail: Option<NonNull<MessageNode>>,
}

impl MessageList {
    #[inline(always)]
    fn push(&mut self, bump: &Bump, init: impl FnOnce(*mut MsgData)) -> *mut MsgData {
        let ptr = bump.array::<MessageNode>(1);
        // SAFETY: the node has fresh storage of its own. `init` writes all
        // of `data` or unwinds before the node is linked.
        unsafe {
            init(addr_of_mut!((*ptr.as_ptr()).data));
            addr_of_mut!((*ptr.as_ptr()).next).write(self.head);
        }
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
            // SAFETY: each initialized node belongs to exactly one list and
            // its chunk is still live. Advance to the non-owning successor
            // before dropping this node, so no node is ever dropped twice.
            unsafe {
                self.head = (*ptr.as_ptr()).next;
                ptr.drop_in_place();
            }
        }
    }
}

// Arrays and maps live in arena chunks. Generated getters can keep raw
// pointers into the payload across list growth and fusion.
struct StableNode<T> {
    data: T,
    next: Cell<Option<StableRef<T>>>,
}

/// Sole owner of one node's contents. Dropping it runs the payload's
/// destructor. The arena reclaims the memory with the rest of its chunk.
struct StableRef<T>(NonNull<StableNode<T>>);

impl<T> Deref for StableRef<T> {
    type Target = StableNode<T>;

    fn deref(&self) -> &StableNode<T> {
        // SAFETY: the node is initialized, and its chunk outlives the list
        // that holds this reference. Only shared borrows are handed out.
        unsafe { self.0.as_ref() }
    }
}

impl<T> Drop for StableRef<T> {
    fn drop(&mut self) {
        // SAFETY: this unique owner is going away with the node still live.
        unsafe { self.0.drop_in_place() }
    }
}

impl<T: Debug> Debug for StableRef<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Formatting a deep arena must not traverse the chain recursively.
        f.debug_struct("StableNode")
            .field("data", &self.data)
            .finish_non_exhaustive()
    }
}

#[derive(Debug)]
struct StableList<T> {
    head: Option<StableRef<T>>,
}

impl<T> Default for StableList<T> {
    fn default() -> Self {
        Self { head: None }
    }
}

impl<T> StableList<T> {
    #[inline(always)]
    fn insert(&mut self, bump: &Bump, init: impl FnOnce(*mut T)) -> *const T {
        let ptr = bump.array::<StableNode<T>>(1);
        // SAFETY: as for a message node.
        let node = unsafe {
            init(addr_of_mut!((*ptr.as_ptr()).data));
            addr_of_mut!((*ptr.as_ptr()).next).write(Cell::new(self.head.take()));
            StableRef(ptr)
        };
        let node = self.head.insert(node);
        std::ptr::from_ref(&node.data)
    }

    fn pop(&mut self) -> Option<StableRef<T>> {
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

impl Overflow {
    /// Whether any node of these lists lives in the arena's chunks.
    fn has_nodes(&self) -> bool {
        self.msgs.head.is_some() || self.arrays.head.is_some() || self.maps.head.is_some()
    }

    fn is_empty(&self) -> bool {
        self.roots.is_empty()
            && self.msgs.head.is_none()
            && self.arrays.head.is_none()
            && self.maps.head.is_none()
            && self.bytes.is_empty()
    }
}

// The Rc pins the root and its first child of each sort, which handles a
// common message without allocating the overflow list. Their addresses are
// stable even after fusion.
#[derive(Debug, Default)]
pub struct ArenaInner {
    message: Place<MsgData>,
    child: Place<MsgData>,
    array: Place<RawArrayInner>,
    map: Place<RawMapInner>,
    overflow: RefCell<Option<Box<Overflow>>>,
    // Declared last. Every list above drops its nodes before their chunks.
    bump: Bump,
}

impl ArenaInner {
    fn first_array(&self) -> Option<&RawArrayInner> {
        // SAFETY: a full place holds an array, of which only shared borrows
        // are handed out.
        self.array.get().map(|p| unsafe { &*p })
    }

    fn first_map(&self) -> Option<&RawMapInner> {
        // SAFETY: as for an array.
        self.map.get().map(|p| unsafe { &*p })
    }

    /// Uninitialized room that lasts until every list has dropped its nodes.
    #[inline]
    pub(super) fn slot_room<T>(&self, n: usize) -> NonNull<T> {
        self.bump.array(n)
    }

    fn has_children(&self) -> bool {
        self.child.is_full()
            || self.array.is_full()
            || self.map.is_full()
            || self
                .overflow
                .borrow()
                .as_ref()
                .is_some_and(|more| !more.is_empty())
    }

    /// Point the collections stored here at the arena that now owns them.
    fn bind(&self, owner: &Rc<Self>) {
        self.link(|| Rc::downgrade(owner));
    }

    #[inline(always)]
    fn link(&self, owner: impl Fn() -> std::rc::Weak<Self>) {
        if let Some(array) = self.first_array() {
            array.owner.set(owner());
        }
        if let Some(map) = self.first_map() {
            map.owner.set(owner());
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
#[repr(transparent)]
pub struct Arena {
    inner: Cell<Option<Rc<ArenaInner>>>,
}

impl Drop for Arena {
    fn drop(&mut self) {
        let Some(owner) = self.inner.take() else {
            return;
        };
        if Rc::strong_count(&owner) == 1 {
            // Discard the arena's own weak links before testing
            // exclusivity. Never cache a still-observable arena.
            owner.link(std::rc::Weak::new);
            // Retire transferred roots and their private weak links before
            // checking whether anyone can still observe the empty arena.
            // The next user keeps the empty lists.
            if let Some(more) = owner.overflow.borrow_mut().as_deref_mut() {
                if !more.is_empty() {
                    let old = std::mem::take(more);
                    more.roots = spare::recycle(old.roots);
                }
            }
        }
        spare::put(owner);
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

    /// Whether nothing was ever allocated here.
    pub(super) fn is_unused(&self) -> bool {
        let inner = self.inner.take();
        let unused = inner.is_none();
        self.inner.set(inner);
        unused
    }

    /// Whether anything but the root message was allocated here. It clears
    /// its own scalars, strings and unknown fields.
    pub(super) fn has_children(&self) -> bool {
        self.with(|owner| owner.has_children())
    }

    /// Write a message whose slots are built where they will stay.
    ///
    /// # Safety
    /// `to` must have room for a message, and `slots` must write its whole
    /// argument or unwind.
    #[inline(always)]
    unsafe fn write_message(
        to: *mut MsgData,
        mt: MiniTablePtr,
        slots: impl FnOnce(*mut FieldSlots),
    ) {
        // SAFETY: guaranteed by the caller.
        unsafe {
            slots(addr_of_mut!((*to).slots));
            addr_of_mut!((*to).strs).write(Default::default());
            addr_of_mut!((*to).unknown).write(UnknownFields::default());
            addr_of_mut!((*to).mt).write(mt);
        }
    }

    pub(super) fn with_message(mt: MiniTablePtr) -> (Self, *mut MsgData) {
        // SAFETY: the associated table outlives this message.
        let n = unsafe { mt.0.as_ref() }.map_or(0, |t| t.fields.len());
        // SAFETY: this writes all of the slots.
        unsafe { Self::with_root(mt, |to| to.write(FieldSlots::new(n))) }
    }

    /// As above, for a message that is about to be filled in. A setter has
    /// no arena to grow in.
    pub(super) fn with_new_message(mt: MiniTablePtr) -> (Self, *mut MsgData) {
        // SAFETY: the associated table outlives this message.
        let n = unsafe { mt.0.as_ref() }.map_or(0, |t| t.fields.len());
        if n > super::layout::DENSE_FIELDS {
            return Self::with_message(mt);
        }
        let owner = spare::take().unwrap_or_default();
        let slots = |to: *mut FieldSlots| {
            let slots = FieldSlots::in_arena(n, |n| owner.bump.array(n));
            // SAFETY: there is room for the slots.
            unsafe { to.write(slots) }
        };
        // SAFETY: the place has room for a message, and this writes the
        // slots of it.
        let raw = unsafe { owner.message.fill(|to| Self::write_message(to, mt, slots)) };
        (Self::from_owner(owner), raw)
    }

    /// A new arena with a root message.
    ///
    /// # Safety
    /// `slots` must write its whole argument or unwind.
    #[inline(always)]
    pub(super) unsafe fn with_root(
        mt: MiniTablePtr,
        slots: impl FnOnce(*mut FieldSlots),
    ) -> (Self, *mut MsgData) {
        let owner = spare::take().unwrap_or_default();
        // SAFETY: the place has room for a message, and `slots` writes the
        // slots of it.
        let raw = unsafe { owner.message.fill(|to| Self::write_message(to, mt, slots)) };
        (Self::from_owner(owner), raw)
    }

    pub(super) fn from_owner(inner: Rc<ArenaInner>) -> Self {
        Self {
            inner: Cell::new(Some(inner)),
        }
    }

    // Retrieving ownership is only needed during exclusive allocation or
    // transfer. A former donor starts a fresh arena on its next allocation.
    #[inline]
    fn with<R>(&self, work: impl FnOnce(&Rc<ArenaInner>) -> R) -> R {
        // SAFETY: allocation has exclusive control of this arena, and no
        // allocation reenters it. Nothing replaces the owner during `work`.
        // An unwind leaves the owner in place.
        unsafe {
            let slot = &mut *self.inner.as_ptr();
            work(slot.get_or_insert_default())
        }
    }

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
        let mut source = donor.overflow.borrow_mut().take();
        // Flatten transferred owners. No donor remains reachable from the
        // emptied handle and drop never has to walk a recursive chain.
        let lists = source.as_deref_mut().filter(|lists| !lists.is_empty());
        let lists = lists.map(std::mem::take);
        let mut slot = target.overflow.borrow_mut();
        // Either side's empty lists do for the target.
        let dest = slot.get_or_insert_with(|| source.take().unwrap_or_default());
        let mut nodes = false;
        if let Some(mut lists) = lists {
            nodes = lists.has_nodes();
            dest.msgs.append(&mut lists.msgs);
            dest.bytes.append(&mut lists.bytes);
            dest.arrays.transfer(&mut lists.arrays, |array| {
                array.owner.set(Rc::downgrade(&target));
            });
            dest.maps.transfer(&mut lists.maps, |map| {
                map.owner.set(Rc::downgrade(&target));
            });
            for root in &lists.roots {
                root.bind(&target);
            }
            if dest.roots.is_empty() && !lists.roots.is_empty() {
                dest.roots = lists.roots;
            } else {
                dest.roots.append(&mut lists.roots);
            }
        }
        *donor.overflow.borrow_mut() = source;
        donor.bind(&target);
        let pinned = donor.message.is_full() || donor.has_children();
        // The nodes above live in the donor's chunks and are dropped after
        // its root. Everything else in the chunks belongs to values that the
        // donor pins, so they can stay with it.
        if nodes || !pinned {
            target.bump.adopt(&donor.bump);
        }
        if pinned {
            dest.roots.push(donor)
        }
    }

    /// Size the first chunk for a tree of about this many bytes.
    pub(super) fn expect(&self, bytes: usize) {
        self.storage().bump.expect(bytes);
    }

    /// Give a message room for its whole schema in this arena's chunks. A
    /// very wide schema grows with its highest populated field instead.
    pub(super) fn reserve_slots(&self, slots: &mut FieldSlots, fields: usize) {
        slots.reserve_in(fields, |n| self.with(|owner| owner.bump.array(n)));
    }

    pub(crate) fn alloc_msg(&self, mt: MiniTablePtr) -> *mut MsgData {
        self.place_msg(mt, |_, n, to| {
            // SAFETY: there is room for the slots.
            unsafe { to.write(FieldSlots::new(n)) }
        })
    }

    /// A fresh message whose slots are already in place, unless its schema
    /// is large enough that most of them could stay unused.
    pub(super) fn alloc_msg_with_slots(&self, mt: MiniTablePtr) -> *mut MsgData {
        self.place_msg(mt, |bump, n, to| {
            let slots = if n <= super::layout::DENSE_FIELDS {
                FieldSlots::in_arena(n, |n| bump.array(n))
            } else {
                FieldSlots::new(n)
            };
            // SAFETY: there is room for the slots.
            unsafe { to.write(slots) }
        })
    }

    pub(super) fn alloc_deferred(
        &self,
        mt: MiniTablePtr,
        part: impl FnOnce() -> Deferred,
    ) -> *mut MsgData {
        self.place_msg(mt, |_, _, to| {
            // SAFETY: there is room for the slots.
            unsafe { to.write(FieldSlots::Deferred(part())) }
        })
    }

    #[inline(always)]
    fn place_msg(
        &self,
        mt: MiniTablePtr,
        slots: impl FnOnce(&Bump, usize, *mut FieldSlots),
    ) -> *mut MsgData {
        self.with(|owner| {
            // SAFETY: the associated table outlives this message.
            let n = unsafe { mt.0.as_ref() }.map_or(0, |t| t.fields.len());
            let init = |to: *mut MsgData| {
                // SAFETY: the callers below supply room for one message, and
                // every `slots` above writes all of its argument.
                unsafe { Self::write_message(to, mt, |to| slots(&owner.bump, n, to)) }
            };
            // SAFETY: `init` writes a whole message.
            unsafe {
                if !owner.message.is_full() {
                    return owner.message.fill(init);
                }
                if !owner.child.is_full() {
                    return owner.child.fill(init);
                }
            }
            owner.overflow_mut().msgs.push(&owner.bump, init)
        })
    }

    /// The first slots of a list that will be stored here.
    #[inline]
    pub(super) fn list_slots(&self) -> Slots {
        self.with(|owner| Slots::inside(owner, super::list::FIRST))
    }

    /// A list with these few items and room for more.
    #[inline]
    pub(super) fn place_slots(&self, items: &[FieldKind]) -> *const RawArrayInner {
        self.place_array_with(|owner| {
            let room = items.len().max(super::byte_run::FEW) + 2;
            let mut slots = Slots::inside(owner, room);
            items.iter().for_each(|&item| slots.push(item));
            slots.into()
        })
    }

    /// An array for a run that is about to be edited. A short one gets
    /// plain slots with copies of its values.
    #[inline]
    pub(super) fn edit_run(&self, run: &super::ByteRun) -> *const RawArrayInner {
        if run.is_few() {
            self.place_array_with(|owner| {
                let mut slots = Slots::inside(owner, super::byte_run::FEW + 2);
                run.copy_few(&mut slots);
                slots.into()
            })
        } else {
            self.place_array(|| ArrayItems::parsed(run.clone()))
        }
    }

    pub(crate) fn alloc_array(&self) -> *const RawArrayInner {
        self.place_array(ArrayItems::default)
    }

    #[inline]
    pub(super) fn alloc_array_with_items(&self, items: impl Into<Slots>) -> *const RawArrayInner {
        self.alloc_array_storage(items.into().into())
    }

    pub(super) fn alloc_array_storage(&self, items: ArrayItems) -> *const RawArrayInner {
        self.place_array(|| items)
    }

    /// Build an array where it will stay. A struct assembled on the stack
    /// from small writes and then moved with wide loads stalls every time.
    #[inline(always)]
    pub(super) fn place_array(&self, items: impl FnOnce() -> ArrayItems) -> *const RawArrayInner {
        self.place_array_with(|_| items())
    }

    /// As above, for contents that take room from the same arena.
    #[inline(always)]
    fn place_array_with(
        &self,
        items: impl FnOnce(&ArenaInner) -> ArrayItems,
    ) -> *const RawArrayInner {
        self.with(|owner| {
            let init = |to: *mut RawArrayInner| {
                // SAFETY: the caller supplies storage for a whole array.
                unsafe {
                    addr_of_mut!((*to).items).write(items(owner));
                    addr_of_mut!((*to).strs).write(RefCell::default());
                    addr_of_mut!((*to).owner).write(Rc::downgrade(owner).into());
                }
            };
            if owner.array.is_full() {
                return owner.overflow_mut().arrays.insert(&owner.bump, init);
            }
            // SAFETY: `init` writes a whole array.
            unsafe { owner.array.fill(init) }.cast_const()
        })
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
        if !owner.map.is_full() {
            // SAFETY: this writes a whole map.
            return unsafe { owner.map.fill(|to| to.write(data)) }.cast_const();
        }
        owner
            .overflow_mut()
            .maps
            // SAFETY: the list supplies storage for one map.
            .insert(&owner.bump, |to| unsafe { to.write(data) })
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

#![allow(
    clippy::unimplemented,
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "null MiniTable/MessagePtr is a rust_out kernel invariant, not a user Result"
)]

use crate::wire::UnknownFields;
use std::cell::{Cell, RefCell};
use std::fmt::Debug;
use std::marker::PhantomPinned;
use std::pin::Pin;
use std::ptr::{NonNull, addr_of_mut};
use std::rc::Rc;
use std::sync::Arc;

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

// One allocation per array or full block of headers. Generated getters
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

impl<T> StableList<T> {
    fn new() -> Self {
        Self { head: None }
    }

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

// Limit lookahead and stack use. Partial runs use single headers.
pub(super) const BYTE_BLOCK: usize = 8;
// Number of independent headers inspected for reuse in a long run.
pub(super) const BYTE_SAMPLE: u8 = 64;
// A run of this size amortizes a shared owner or a contiguous copy.
pub(super) const MIN_BYTE_RUN: usize = 32 * BYTE_BLOCK;
pub(super) static EMPTY_BYTES: Vec<u8> = Vec::new();

#[inline]
fn copy_block(values: [&[u8]; BYTE_BLOCK]) -> [Vec<u8>; BYTE_BLOCK] {
    // Building the fixed block directly avoids an extra temporary and
    // out-of-line array mapping in optimized builds.
    [
        values[0].to_vec(),
        values[1].to_vec(),
        values[2].to_vec(),
        values[3].to_vec(),
        values[4].to_vec(),
        values[5].to_vec(),
        values[6].to_vec(),
        values[7].to_vec(),
    ]
}

// A decoded array shares only its immutable headers across copies. The
// linked blocks grow without moving pointers already published to slots.
#[derive(Default)]
pub(super) struct ByteRun(Option<Pin<Box<ByteBlock>>>);

struct ByteBlock {
    headers: [Vec<u8>; BYTE_BLOCK],
    previous: Option<Pin<Box<ByteBlock>>>,
    _pin: PhantomPinned,
}

impl ByteRun {
    pub(super) fn push(&mut self, values: [&[u8]; BYTE_BLOCK], items: &mut Vec<FieldKind>) {
        let block = Box::pin(ByteBlock {
            headers: copy_block(values),
            previous: self.0.take(),
            _pin: PhantomPinned,
        });
        let block = self.0.insert(block);
        items.extend(block.headers.iter().map(|v| FieldKind::Bytes(v)));
    }

    pub(super) fn into_owner(self) -> Option<Arc<Self>> {
        self.0.is_some().then(|| Arc::new(self))
    }

    pub(super) fn matches(&self, items: &[FieldKind]) -> bool {
        // Blocks are newest first. Empty values use a static header and
        // need no owner. All other slots must match in order and in full.
        let mut items = items
            .iter()
            .rev()
            .filter(|slot| !matches!(slot, FieldKind::Bytes(p) if std::ptr::eq(*p, &EMPTY_BYTES)));
        let mut block = self.0.as_deref();
        while let Some(current) = block {
            for header in current.headers.iter().rev() {
                if !matches!(items.next(), Some(FieldKind::Bytes(p)) if std::ptr::eq(*p, header)) {
                    return false;
                }
            }
            block = current.previous.as_deref();
        }
        items.next().is_none()
    }
}

impl Drop for ByteRun {
    fn drop(&mut self) {
        while let Some(mut block) = self.0.take() {
            // SAFETY: this uniquely owned list is being destroyed. Move
            // only the owning pin to the previous node, never any pinned
            // allocation or header. Detaching keeps drop stack use constant.
            self.0 = unsafe { block.as_mut().get_unchecked_mut() }
                .previous
                .take();
        }
    }
}

#[derive(Debug)]
enum ByteHeaders {
    Block([Vec<u8>; BYTE_BLOCK]),
    Run(Box<[Vec<u8>]>),
}

impl ByteHeaders {
    fn as_slice(&self) -> &[Vec<u8>] {
        match self {
            Self::Block(v) => v,
            Self::Run(v) => v,
        }
    }
}

#[derive(Debug)]
pub struct ArenaInner {
    msgs: MessageList,
    arrays: StableList<RawArrayInner>,
    byte_blocks: StableList<ByteHeaders>,
    #[expect(
        clippy::vec_box,
        reason = "upb-shaped repeated message slots are Box<Msg>"
    )]
    maps: Vec<Box<RawMapInner>>,
    #[allow(
        clippy::vec_box,
        reason = "FieldKind::Bytes points to stable Vec headers owned across arena fusion"
    )]
    bytes: Vec<Box<Vec<u8>>>,
}

// Generated messages can move between threads because each owns its arena.
// Do not expose an Rc clone that could stay on the sending thread.
#[derive(Debug)]
pub struct Arena {
    pub(crate) inner: Rc<RefCell<ArenaInner>>,
}

impl Default for Arena {
    fn default() -> Self {
        Self::new()
    }
}

impl Arena {
    pub fn new() -> Self {
        Self {
            inner: Rc::new(RefCell::new(ArenaInner {
                msgs: MessageList::default(),
                arrays: StableList::new(),
                byte_blocks: StableList::new(),
                maps: Vec::new(),
                bytes: Vec::new(),
            })),
        }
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
        if Rc::ptr_eq(&self.inner, &other.inner) {
            return;
        }
        let mut o = other.inner.borrow_mut();
        let mut s = self.inner.borrow_mut();
        let map_start = s.maps.len();
        s.msgs.append(&mut o.msgs);
        s.maps.append(&mut o.maps);
        s.bytes.append(&mut o.bytes);
        s.byte_blocks.transfer(&mut o.byte_blocks, |_| {});
        // Raw mutators must resolve the owner after a collection changes arenas.
        s.arrays.transfer(&mut o.arrays, |array| {
            array.owner.set(Rc::downgrade(&self.inner));
        });
        for map in &mut s.maps[map_start..] {
            map.owner = Rc::downgrade(&self.inner);
        }
    }

    pub(crate) fn alloc_msg(&self, mt: MiniTablePtr) -> *mut MsgData {
        let n = unsafe { mt.0.as_ref().map(|t| t.fields.len()).unwrap_or(0) };
        self.inner.borrow_mut().msgs.push(MsgData {
            slots: vec![FieldKind::Empty; n],
            has: vec![false; n],
            strs: Vec::new(),
            unknown: UnknownFields::default(),
            mt,
        })
    }

    pub(crate) fn alloc_array(&self) -> *const RawArrayInner {
        self.alloc_array_with_items(Vec::new())
    }

    #[inline]
    pub(super) fn alloc_array_with_items(&self, items: Vec<FieldKind>) -> *const RawArrayInner {
        self.alloc_array_storage(items, None)
    }

    pub(super) fn alloc_array_storage(
        &self,
        items: Vec<FieldKind>,
        parsed_bytes: Option<Arc<ByteRun>>,
    ) -> *const RawArrayInner {
        self.inner.borrow_mut().arrays.insert(RawArrayInner {
            items: items.into(),
            strs: RefCell::new(Vec::new()),
            parsed_bytes,
            owner: Rc::downgrade(&self.inner).into(),
        })
    }

    pub(super) fn append_byte_block(
        &self,
        values: [&[u8]; BYTE_BLOCK],
        items: &mut Vec<FieldKind>,
    ) {
        let mut owner = self.inner.borrow_mut();
        let block = owner
            .byte_blocks
            .insert(ByteHeaders::Block(copy_block(values)));
        items.extend(block.as_slice().iter().map(|bytes| FieldKind::Bytes(bytes)));
    }

    // Transfer ownership before exposing pointers. Fusion relinks pinned
    // nodes without moving the boxed slice or growing the singles vector.
    pub(super) fn with_byte_run(
        &self,
        values: Box<[Vec<u8>]>,
        publish: impl FnOnce(&[Vec<u8>]) -> Vec<FieldKind>,
    ) -> Vec<FieldKind> {
        let mut owner = self.inner.borrow_mut();
        let run = owner.byte_blocks.insert(ByteHeaders::Run(values));
        publish(run.as_slice())
    }

    pub(crate) fn alloc_map(&self) -> *const RawMapInner {
        let b = Box::new(RawMapInner {
            entries: Vec::new().into(),
            strs: RefCell::new(Vec::new()),
            owner: Rc::downgrade(&self.inner),
        });
        let mut owner = self.inner.borrow_mut();
        owner.maps.push(b);
        owner.maps.last().expect("map was just inserted").as_ref() as *const RawMapInner
    }

    pub(crate) fn alloc_bytes(&self, bytes: Vec<u8>) -> *const Vec<u8> {
        let mut owner = self.inner.borrow_mut();
        owner.bytes.push(Box::new(bytes));
        // Taking the pointer before moving the Box here would invalidate its provenance.
        owner
            .bytes
            .last()
            .expect("bytes were just inserted")
            .as_ref() as *const Vec<u8>
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::kernel_array_push;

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
                let mut inner = parent.inner.borrow_mut();
                while let Some(node) = inner.arrays.pop() {
                    let index = raw
                        .iter()
                        .position(|&ptr| std::ptr::eq(&node.data, ptr))
                        .unwrap();
                    let ptr = raw.swap_remove(index);
                    let owner = node.data.owner().unwrap();
                    assert!(Rc::ptr_eq(&owner, &parent.inner));
                    let values = node.data.items.borrow();
                    if ptr == last {
                        assert!(matches!(values.as_slice(), [FieldKind::U32(42)]));
                    } else {
                        assert!(matches!(
                            values.as_slice(),
                            [FieldKind::U32(41), FieldKind::U32(42)]
                        ));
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
        let donor = Rc::downgrade(&source.inner);
        for _ in 0..count {
            let _ = source.alloc_array();
        }
        // SAFETY: parent outlives every transferred pointer below.
        unsafe { parent.fuse(&source) };
        assert!(source.inner.borrow().arrays.head.is_none());
        assert_eq!(donor.weak_count(), 1);
        drop(source);
        let owner = Rc::downgrade(&parent.inner);
        assert_eq!(owner.weak_count(), count + 1);
        assert!(format!("{parent:?}").contains("StableNode"));
        drop(parent);
        assert!(owner.upgrade().is_none());
    }
}

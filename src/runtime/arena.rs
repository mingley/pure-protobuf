#![allow(
    clippy::unimplemented,
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "null MiniTable/MessagePtr is a rust_out kernel invariant, not a user Result"
)]

use crate::wire::UnknownFields;
use std::cell::RefCell;
use std::fmt::Debug;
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

#[derive(Debug)]
pub struct ArenaInner {
    msgs: MessageList,
    #[expect(
        clippy::vec_box,
        reason = "upb-shaped repeated message slots are Box<Msg>"
    )]
    arrays: Vec<Box<RawArrayInner>>,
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

#[derive(Clone, Debug)]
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
                arrays: Vec::new(),
                maps: Vec::new(),
                bytes: Vec::new(),
            })),
        }
    }

    pub fn fuse(&self, other: &Arena) {
        if Rc::ptr_eq(&self.inner, &other.inner) {
            return;
        }
        let mut o = other.inner.borrow_mut();
        let mut s = self.inner.borrow_mut();
        let array_start = s.arrays.len();
        let map_start = s.maps.len();
        s.msgs.append(&mut o.msgs);
        s.arrays.append(&mut o.arrays);
        s.maps.append(&mut o.maps);
        s.bytes.append(&mut o.bytes);
        // Raw mutators must resolve the owner after a collection changes arenas.
        for array in &mut s.arrays[array_start..] {
            array.owner = Rc::downgrade(&self.inner);
        }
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
        let b = Box::new(RawArrayInner {
            items: RefCell::new(Vec::new()),
            strs: RefCell::new(Vec::new()),
            owner: Rc::downgrade(&self.inner),
        });
        let mut owner = self.inner.borrow_mut();
        owner.arrays.push(b);
        owner
            .arrays
            .last()
            .expect("array was just inserted")
            .as_ref() as *const RawArrayInner
    }

    pub(crate) fn alloc_map(&self) -> *const RawMapInner {
        let b = Box::new(RawMapInner {
            entries: RefCell::new(Vec::new()),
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

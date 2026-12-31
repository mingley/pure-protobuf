use super::*;
use crate::runtime::{MessagePtr, StringOwners};
use std::marker::PhantomData;
use std::sync::Arc;

fn ptr(raw: *mut MsgData) -> MessagePtr<()> {
    MessagePtr {
        raw,
        _phantom: PhantomData,
    }
}

fn payload(raw: *mut MsgData) -> std::sync::Weak<[u8]> {
    let bytes: Arc<[u8]> = Arc::from([7u8; 64]);
    let weak = Arc::downgrade(&bytes);
    ptr(raw).data_mut().strs = StringOwners::One(0, bytes);
    weak
}

#[test]
fn spare_drops_payloads_before_reusing_an_empty_root() {
    SPARE.with(Cell::take);
    let (arena, root) = Arena::with_message(MiniTablePtr::dangling());
    let child = arena.alloc_msg(MiniTablePtr::dangling());
    let root_payload = payload(root);
    let child_payload = payload(child);
    let address = root.addr();
    drop(arena);
    assert!(root_payload.upgrade().is_none());
    assert!(child_payload.upgrade().is_none());

    let (arena, other) = Arena::with_message(MiniTablePtr::dangling());
    assert_eq!(other.addr(), address);
    assert!(ptr(other).data().strs.is_empty());
    assert!(!arena.storage().has_children());
    let _ = arena.alloc_array();
    drop(arena);
    let (arena, third) = Arena::with_message(MiniTablePtr::dangling());
    assert_eq!(third.addr(), address);
    assert!(arena.storage().first_array().is_none());
    let _ = arena.alloc_map();
    drop(arena);
    let (arena, fourth) = Arena::with_message(MiniTablePtr::dangling());
    assert_eq!(fourth.addr(), address);
    assert!(arena.storage().first_map().is_none());
}

#[test]
fn spare_excludes_observable_arenas() {
    SPARE.with(Cell::take);
    let (arena, _) = Arena::with_message(MiniTablePtr::dangling());
    let _ = arena.alloc_array();
    let observer = Rc::downgrade(&arena.storage());
    drop(arena);
    assert!(observer.upgrade().is_none());
    assert!(SPARE.with(Cell::take).is_none());

    let (arena, _) = Arena::with_message(MiniTablePtr::dangling());
    let _ = arena.alloc_array();
    let _ = arena.alloc_map();
    let observer = Rc::downgrade(&arena.storage());
    drop(arena);
    assert!(observer.upgrade().is_none());
    assert!(SPARE.with(Cell::take).is_none());
}

#[test]
fn spare_releases_overflow_before_reusing_the_root() {
    SPARE.with(Cell::take);
    let (arena, root) = Arena::with_message(MiniTablePtr::dangling());
    let address = root.addr();
    let _ = arena.alloc_map();
    assert!(arena.storage().overflow.borrow().is_none());
    let _ = arena.alloc_map();
    assert!(arena.storage().overflow.borrow().is_some());
    let bytes = payload(arena.alloc_msg(MiniTablePtr::dangling()));
    drop(arena);
    assert!(bytes.upgrade().is_none());

    let (arena, fresh) = Arena::with_message(MiniTablePtr::dangling());
    assert_eq!(fresh.addr(), address);
    // Only the empty lists are left.
    let owner = arena.storage();
    assert!(owner.overflow.borrow().as_ref().unwrap().is_empty());
    assert!(!owner.has_children());
    assert!(ptr(fresh).data().strs.is_empty());
}

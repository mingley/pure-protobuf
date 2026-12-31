use super::*;
use crate::runtime::{FieldKind, MessagePtr, StringOwners, kernel_array_push};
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
    spare::clear();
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
    spare::clear();
    let (arena, _) = Arena::with_message(MiniTablePtr::dangling());
    let _ = arena.alloc_array();
    let observer = Rc::downgrade(&arena.storage());
    drop(arena);
    assert!(observer.upgrade().is_none());
    assert_eq!(spare::count(), 0);

    let (arena, _) = Arena::with_message(MiniTablePtr::dangling());
    let _ = arena.alloc_array();
    let _ = arena.alloc_map();
    let observer = Rc::downgrade(&arena.storage());
    drop(arena);
    assert!(observer.upgrade().is_none());
    assert_eq!(spare::count(), 0);
}

#[test]
fn spare_releases_overflow_before_reusing_the_root() {
    spare::clear();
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

#[test]
fn transferred_arenas_are_kept_with_their_chunks() {
    spare::clear();
    let build = || {
        let (parent, _) = Arena::with_message(MiniTablePtr::dangling());
        let list = parent.alloc_array();
        let mut payloads = Vec::new();
        let mut roots = Vec::new();
        for i in 0..12 {
            let (child, root) = Arena::with_message(MiniTablePtr::dangling());
            payloads.push(payload(root));
            // Every third one has nodes that need the parent's lifetime.
            for _ in 0..1 + i % 3 {
                let raw = child.alloc_msg(MiniTablePtr::dangling());
                payloads.push(payload(raw));
                let array = child.alloc_array();
                kernel_array_push(array, i, None, None);
                roots.push((raw, array));
            }
            // SAFETY: the parent retains all handles from here on.
            unsafe { parent.fuse(&child) };
            kernel_array_push(list, i, None, None);
        }
        for (i, &(raw, array)) in roots.iter().enumerate() {
            // SAFETY: the parent is live and exclusively owned here.
            let array = unsafe { &*array };
            assert!(Rc::ptr_eq(&array.owner().unwrap(), &parent.storage()));
            kernel_array_push(array, i as i32, None, None);
            assert_eq!(array.items.len(), 2);
            assert_eq!(ptr(raw).data().strs.len(), 1);
        }
        drop(parent);
        for payload in payloads {
            assert!(payload.upgrade().is_none());
        }
    };
    build();
    // The parent replaces one of the eight children that came first.
    assert_eq!(spare::count(), 8);
    build();
    assert_eq!(spare::count(), 8);
    // Each one is empty and usable.
    for _ in 0..8 {
        let owner = spare::take().unwrap();
        assert!(!owner.message.is_full() && !owner.has_children());
        assert_eq!(Rc::weak_count(&owner), 0);
        owner.slot_room::<u64>(4);
    }
}

#[test]
fn an_observed_child_arena_is_not_kept() {
    spare::clear();
    let (parent, _) = Arena::with_message(MiniTablePtr::dangling());
    let (child, root) = Arena::with_message(MiniTablePtr::dangling());
    let bytes = payload(root);
    let observer = Rc::downgrade(&child.storage());
    // SAFETY: the parent retains the child's root.
    unsafe { parent.fuse(&child) };
    drop(parent);
    assert!(bytes.upgrade().is_none());
    assert!(observer.upgrade().is_none());
    assert_eq!(spare::count(), 1);
}

#[test]
fn slots_from_a_middle_arena_outlive_its_transfer() {
    // An array of the inner arena takes its first slots from the arena that
    // owns it by then, which moves on afterwards.
    for with_root in [false, true] {
        let parent = Arena::new();
        let middle = Arena::new();
        if with_root {
            middle.alloc_msg(MiniTablePtr::dangling());
        }
        let (inner, _) = Arena::with_message(MiniTablePtr::dangling());
        let array = inner.alloc_array();
        // SAFETY: each target retains the array, which only this test uses.
        unsafe { middle.fuse(&inner) };
        kernel_array_push(array, 1i32, None, None);
        // SAFETY: as above.
        unsafe { parent.fuse(&middle) };
        drop((inner, middle));
        (2..40).for_each(|i| kernel_array_push(array, i, None, None));
        // SAFETY: the parent is live.
        let array = unsafe { &*array };
        assert!(Rc::ptr_eq(&array.owner().unwrap(), &parent.storage()));
        for (i, slot) in array.items.borrow().iter().enumerate() {
            assert!(matches!(*slot, FieldKind::I32(n) if n == i as i32 + 1));
        }
        assert_eq!(array.items.len(), 39);
    }
}

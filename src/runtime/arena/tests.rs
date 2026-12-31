use super::*;
use crate::runtime::{FieldKind, RawArrayInner, kernel_array_push};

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

    let table = MiniTable::new(
        vec![MiniField {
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
        false,
        true,
    );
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
            if let Some(array) = storage.first_array() {
                check(array);
            }
            if let Some(more) = storage.overflow.borrow_mut().as_mut() {
                for donor in &more.roots {
                    if let Some(array) = donor.first_array() {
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

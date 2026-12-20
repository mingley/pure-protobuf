#[cfg(test)]
mod page_tests {
    use super::*;
    use crate::ProtoBytes;

    fn parsed(len: usize) -> ArrayItems {
        let wire: Vec<_> = (0..len).flat_map(|i| [10, 1, i as u8]).collect();
        let items = ArrayItems::parsed(ByteRun::fixed(&wire, 2, 3, len));
        items.replace_short(0, ProtoBytes::from(b"")).unwrap();
        items.replace_short(1, ProtoBytes::from(b"\xff")).unwrap();
        items
    }

    fn state(items: &ArrayItems) -> &Edits {
        items.run_view().unwrap().edits.unwrap()
    }

    #[test]
    fn page_boundaries_and_borrows_survive_raw_reordering() {
        let small = parsed(PAGE_LEN - 1);
        assert!(small.replace_short(2, ProtoBytes::from(b"x")).is_err());
        let items = parsed(65);
        assert!(state(&items).pages.get().is_none());
        items.replace_short(31, ProtoBytes::from(b"\xfe")).unwrap();
        let pages = state(&items).pages.get().unwrap();
        assert_eq!(pages.directory.len(), 3);
        assert!(pages.directory[0].get().is_some());
        assert!(pages.directory[1..].iter().all(|p| p.get().is_none()));
        let held = items.run_view().unwrap().get(31).unwrap();
        items.replace_short(32, ProtoBytes::from(b"")).unwrap();
        items.replace_short(64, ProtoBytes::from(b"last")).unwrap();
        for i in [0, 1, 31, 32, 64, 65, usize::MAX] {
            assert!(items.replace_short(i, ProtoBytes::from(b"x")).is_err());
        }
        let run = items.run_view().unwrap();
        assert!(run.canonical(1).is_none());
        assert_eq!(run.get(32), Some(&b""[..]));
        assert_eq!(run.get(64), Some(&b"last"[..]));
        assert_eq!(run.get(65), None);
        assert_eq!(run.get(usize::MAX), None);
        let FieldKind::ByteIndex { owner, index } = items.borrow()[31] else {
            panic!("expected a page index");
        };
        items.borrow_mut().swap(31, 64);
        assert!(std::ptr::eq(held, items.indexed(owner, index).unwrap()));
        let copy = items.clone_with(<[FieldKind]>::to_vec);
        let FieldKind::ByteIndex {
            owner: new,
            index: rebound,
        } = copy.borrow()[64]
        else {
            panic!("expected a rebound page index");
        };
        assert_ne!(new, owner);
        assert_eq!(rebound, index);
        assert!(copy.indexed(owner, index).is_none());
        assert!(copy.indexed(new, u32::MAX).is_none());
        items.clear();
        assert_eq!(held, b"\xfe");
        drop(items);
        assert_eq!(copy.indexed(new, index), Some(&b"\xfe"[..]));
        assert_eq!(copy.indexed(new, 64), Some(&b"last"[..]));
    }

    #[test]
    fn every_generation_stays_frozen_after_its_peers_drop() {
        let items = parsed(PAGE_LEN);
        items.replace_short(3, ProtoBytes::from(b"page")).unwrap();
        let copy = items.clone_with(|_| panic!("expected a run"));
        let child = copy.clone_with(|_| panic!("expected a run"));
        for sibling in [&items, &copy, &child] {
            assert!(Arc::ptr_eq(
                state(&items).pages.get().unwrap(),
                state(sibling).pages.get().unwrap()
            ));
            assert!(sibling.replace_short(4, ProtoBytes::from(b"x")).is_err());
        }
        drop((items, copy));
        assert!(child.replace_short(4, ProtoBytes::from(b"x")).is_err());
        let mut slots = child.for_write(|_| panic!("paged edits should retain indices"));
        slots.swap(3, 4);
        let FieldKind::ByteIndex { owner, index } = slots[4] else {
            panic!("expected a page index");
        };
        assert_eq!(child.indexed(owner, index), Some(&b"page"[..]));
    }

    #[test]
    fn external_owner_unwinds_before_page_creation_or_insertion() {
        use std::panic::{AssertUnwindSafe, catch_unwind};
        struct Owner;
        impl AsRef<[u8]> for Owner {
            fn as_ref(&self) -> &[u8] {
                b"bad"
            }
        }
        impl Drop for Owner {
            fn drop(&mut self) {
                panic!("owner cleanup");
            }
        }

        let items = parsed(65);
        for i in [2, 3, 64] {
            let value = ProtoBytes::from(bytes::Bytes::from_owner(Owner));
            assert!(catch_unwind(AssertUnwindSafe(|| items.replace_short(i, value))).is_err());
            assert_eq!(items.run_view().unwrap().get(i), Some(&[i as u8][..]));
            assert_eq!(state(&items).pages.get().is_none(), i == 2);
            items.replace_short(i, ProtoBytes::from(b"ok")).unwrap();
        }
    }
}

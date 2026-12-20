#[cfg(test)]
mod promotion_tests {
    use super::*;
    use crate::ProtoBytes;
    use crate::runtime::{release_bytes, retain_bytes};
    use std::cell::RefCell;

    fn pending() -> ArrayItems {
        let wire = [10, 1, 0, 10, 1, 1, 10, 1, 2, 10, 1, 3];
        let items = ArrayItems::parsed(ByteRun::fixed(&wire, 2, 3, 4));
        items.replace_short(1, ProtoBytes::from(b"\xff")).unwrap();
        items.replace_short(2, ProtoBytes::from(b"")).unwrap();
        items
    }

    #[test]
    fn writer_retains_two_independent_headers_before_publishing() {
        let items = pending();
        let headers = RefCell::default();
        let before = items.run_view().unwrap().get(1).unwrap();
        let keep = |bytes| retain_bytes(&headers, bytes);
        {
            let mut slots = items.for_write(keep);
            let owners = headers.borrow();
            assert_eq!(owners.len(), 2);
            for i in 1..=2 {
                let FieldKind::Bytes(ptr) = slots[i] else {
                    panic!("expected a retained header");
                };
                assert!(std::ptr::eq(ptr, owners[i - 1].as_ref()));
            }
            assert_eq!(owners[0].as_slice(), before);
            assert!(owners[1].is_empty());
            drop(owners);
            slots[0] = FieldKind::Bytes(keep(vec![9]));
            slots[3] = FieldKind::Bytes(keep(vec![7]));
        }
        let copy = items.clone_with(|_| panic!("dense clone must gather headers"));
        for _ in 0..16 {
            let mut slots = items.for_write(keep);
            let old = std::mem::replace(&mut slots[1], FieldKind::Empty);
            release_bytes(&headers, old);
            slots[1] = FieldKind::Bytes(keep(vec![8]));
            assert_eq!(headers.borrow().len(), 4);
        }
        assert_eq!(before, b"\xff");
        items.clear();
        headers.borrow_mut().clear();
        drop(items);
        let run = copy.untouched().unwrap();
        for (i, want) in [&[9][..], &[0xff], &[], &[7]].into_iter().enumerate() {
            assert_eq!(run.get(i), Some(want));
        }
    }

    #[test]
    fn raw_materialization_never_converts_prior_indices() {
        let items = pending();
        let before = items.run_view().unwrap().get(1).unwrap();
        let FieldKind::ByteIndex { owner, index } = items.borrow()[1] else {
            panic!("expected an index");
        };
        {
            let mut slots = items.for_write(|_| panic!("slots were already published"));
            slots.swap(0, 1);
        }
        assert!(std::ptr::eq(before, items.indexed(owner, index).unwrap()));
        let copy = items.clone_with(<[FieldKind]>::to_vec);
        drop(items);
        let FieldKind::ByteIndex {
            owner: new,
            index: rebound,
        } = copy.borrow()[0]
        else {
            panic!("expected a rebound index");
        };
        assert_ne!(owner, new);
        assert_eq!(index, rebound);
        assert_eq!(copy.indexed(new, rebound), Some(&b"\xff"[..]));
        assert!(copy.indexed(owner, index).is_none());
    }
}

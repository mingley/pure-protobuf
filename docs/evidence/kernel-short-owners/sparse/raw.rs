#[cfg(test)]
mod sparse_tests {
    use super::*;
    use crate::ProtoBytes;
    use std::panic::{AssertUnwindSafe, catch_unwind};

    fn array(n: usize) -> ArrayItems {
        let wire: Vec<_> = (0..n).flat_map(|i| [10, 1, i as u8]).collect();
        ArrayItems::parsed(ByteRun::fixed(&wire, 2, 3, n))
    }

    fn position(items: &ArrayItems, i: usize) -> (usize, u32) {
        let FieldKind::ByteIndex { owner, index } = items.borrow()[i] else {
            panic!("expected a stable byte index");
        };
        (owner, index)
    }

    #[test]
    fn raw_access_preserves_borrowed_bytes_and_rebinds_owner_on_clone() {
        for first in [0, 31, 62] {
            let items = array(64);
            items
                .replace_short(first, ProtoBytes::from(b"\xff"))
                .unwrap();
            items
                .replace_short(first + 1, ProtoBytes::from(b""))
                .unwrap();
            let run = items.run_view().unwrap();
            assert!(run.canonical(1).is_none());
            let changed = run.get(first).unwrap();
            let unchanged = run.get((first + 2) % 64).unwrap();
            let (owner, index) = position(&items, first);
            assert!(items.run_view().is_none());
            assert!(std::ptr::eq(changed, items.indexed(owner, index).unwrap()));
            assert!(std::ptr::eq(
                unchanged,
                items.indexed(owner, (index + 2) % 64).unwrap()
            ));
            assert_eq!(changed, b"\xff");
            assert_eq!(items.indexed(owner, index + 1), Some(&b""[..]));
            assert!(items.indexed(owner, 64).is_none());
            assert!(items.indexed(owner, u32::MAX).is_none());
            items.borrow_mut().swap(first, first + 1);
            let clone = items.clone_with(<[FieldKind]>::to_vec);
            let (other, rebound) = position(&clone, first + 1);
            assert_ne!(owner, other);
            assert_eq!(index, rebound);
            assert!(clone.indexed(owner, index).is_none());
            assert!(items.indexed(other, index).is_none());
            items.clear();
            drop(items);
            assert_eq!(clone.indexed(other, index), Some(&b"\xff"[..]));
            assert_eq!(clone.indexed(other, index + 1), Some(&b""[..]));
        }
    }

    #[test]
    fn panicking_external_owner_cannot_publish_a_partial_edit() {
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

        let items = array(4);
        for i in 0..2 {
            let value = ProtoBytes::from(bytes::Bytes::from_owner(Owner));
            assert!(catch_unwind(AssertUnwindSafe(|| items.replace_short(i, value))).is_err());
            assert_eq!(items.run_view().unwrap().get(i), Some(&[i as u8][..]));
            if i == 0 {
                assert!(items.untouched().is_some());
            } else {
                assert_eq!(items.run_view().unwrap().get(0), Some(&b"ok"[..]));
            }
            items.replace_short(i, ProtoBytes::from(b"ok")).unwrap();
        }
        assert_eq!(items.run_view().unwrap().get(1), Some(&b"ok"[..]));
    }

    #[test]
    fn bounds_and_promotion_are_independent_of_user_indices() {
        let items = array(4);
        let capacity = std::mem::size_of::<InlineBytes>() - 1;
        let bytes = ProtoBytes::from(vec![0xff; capacity]);
        assert!(items.replace_short(4, bytes.clone()).is_err());
        assert!(items.replace_short(usize::MAX, bytes.clone()).is_err());
        assert!(
            items
                .replace_short(1, ProtoBytes::from(vec![0xff; capacity + 1]))
                .is_err()
        );
        assert!(items.replace_short(2, 123_u32).is_err());
        assert!(items.untouched().is_some());
        items.replace_short(1, bytes.clone()).unwrap();
        items.replace_short(2, bytes.clone()).unwrap();
        assert!(items.replace_short(3, bytes.clone()).is_err());
        for i in [1, 2] {
            assert_eq!(items.run_view().unwrap().get(i), Some(bytes.as_bytes()));
        }
        assert_eq!(items.run_view().unwrap().get(3), Some(&[3][..]));
        items.clear();
        assert_eq!(items.len(), 0);
        assert!(items.run_view().is_none());
        assert!(items.borrow().is_empty());
    }

    #[test]
    fn no_array_layout_growth() {
        #[expect(dead_code, reason = "layout of the original private storage enum")]
        enum Previous {
            Plain(SharedSlots<FieldKind>),
            Parsed {
                run: ByteRun,
                edits: OnceLock<Box<SharedSlots<FieldKind>>>,
            },
        }
        assert_eq!(
            std::alloc::Layout::new::<Previous>(),
            std::alloc::Layout::new::<Storage>()
        );
    }
}

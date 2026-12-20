#[cfg(test)]
mod gathered_tests {
    use super::*;
    use crate::ProtoBytes;

    #[test]
    fn gather_only_owned_slots_and_matching_replacements() {
        let wire = [10, 1, 0, 10, 1, 1, 10, 1, 2, 10, 1, 3];
        let items = ArrayItems::parsed(ByteRun::fixed(&wire, 2, 3, 4));
        items.replace_short(0, ProtoBytes::from(b"\xff")).unwrap();
        items.replace_short(1, ProtoBytes::from(b"")).unwrap();
        let Storage::Parsed { edits, .. } = &items.0 else {
            panic!("expected a parsed run");
        };
        let state = edits.get().unwrap();
        let owner = ArrayItems::identity(&state.slots);
        let payload = b"header".to_vec();
        let header = FieldKind::Bytes(&payload);
        items.borrow_mut()[3] = header;
        // An untouched byte index cannot be included in this gather.
        assert!(ArrayItems::gather_headers(&items.borrow(), Some(state)).is_none());
        items.borrow_mut()[2] = header;
        let mut wrong = items.borrow().to_vec();
        wrong[0] = FieldKind::ByteIndex {
            owner: owner ^ 1,
            index: 0,
        };
        assert!(ArrayItems::gather_headers(&wrong, Some(state)).is_none());
        wrong[0] = FieldKind::ByteIndex {
            owner,
            index: u32::MAX,
        };
        assert!(ArrayItems::gather_headers(&wrong, Some(state)).is_none());
        assert!(ArrayItems::from_headers(&items.borrow()).is_none());
        let copy = items.clone_with(|_| panic!("all edited slots should gather"));
        drop(items);
        drop(payload);
        let run = copy.untouched().unwrap();
        assert_eq!(run.get(0), Some(&b"\xff"[..]));
        assert_eq!(run.get(1), Some(&b""[..]));
        assert_eq!(run.get(2), Some(&b"header"[..]));
        assert_eq!(run.get(3), Some(&b"header"[..]));
    }
}

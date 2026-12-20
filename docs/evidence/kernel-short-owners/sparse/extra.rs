fn replace(msg: &mut Batch, fields: &mut Fields, i: usize, bytes: &[u8], label: &str) {
    msg.values_mut().set(i, bytes);
    msg.labels_mut().set(i, label);
    fields.values[i] = bytes.to_owned();
    fields.labels[i] = label.to_owned();
}

#[test]
fn same_slot_replacement_promotion_and_header_reuse() {
    for widths in [vec![8; 8], vec![1, 7, 14, 15, 16, 17, 0, 127, 128]] {
        let mut fields = Fields::generated(&widths, 0);
        let mut msg = Batch::parse(&fields.wire()).unwrap();
        replace(&mut msg, &mut fields, 1, b"", "");
        fields.check(&msg);
        replace(&mut msg, &mut fields, 1, b"\xff\x00", "λ");
        let before = msg.clone();
        let saved = fields.clone();
        fields.check(&msg);
        if let Ok(index) = usize::try_from(0x1_0000_0001_u64) {
            assert!(msg.values().get(index).is_none());
            assert!(msg.labels().get(index).is_none());
        }
        // A third short assignment forces promotion. The retained bytes at
        // 1 must resolve to the latest replacement even after cloning.
        replace(&mut msg, &mut fields, 2, b"\x80", "μ");
        fields.check(&msg);
        let mut next = msg.clone();
        drop(msg);
        fields.check(&next);
        for len in [14, 15, 127, 128, 0, 1] {
            replace(
                &mut next,
                &mut fields,
                1,
                &vec![0xfe; len],
                &"x".repeat(len),
            );
            fields.check(&next);
        }
        next.values_mut().push(b"tail".as_slice());
        next.labels_mut().push("λ");
        fields.values.push(b"tail".to_vec());
        fields.labels.push("λ".to_string());
        fields.check(&next);
        drop(next);
        saved.check(&before);
    }
}

#[test]
fn cloned_sparse_edits_survive_fusion_and_early_promotion() {
    let mut fields = Fields::generated(&[4; 8], 0);
    let mut msg = Batch::parse(&fields.wire()).unwrap();
    replace(&mut msg, &mut fields, 6, b"\xff", "λ");
    let mut parent = Holder::new();
    parent.children_mut().push(Batch::new());
    parent.children_mut().push(msg);
    let mut copy = parent.children().get(1).unwrap().to_owned();
    drop(parent);
    fields.check(&copy);
    replace(&mut copy, &mut fields, 4, &[0xfe; 64], &"a".repeat(64));
    fields.check(&copy);
    let mut donor = copy.clone();
    drop(copy);
    fields.check(&donor);
    let mut target = Batch::new();
    target.take_from(donor.as_mut());
    drop(donor);
    fields.check(&target);
    target.values_mut().clear();
    target.labels_mut().clear();
    assert_eq!(target.serialize().unwrap(), []);
}

#[test]
fn sparse_readers_share_stable_bytes_while_clones_change() {
    let mut fields = Fields::generated(&[1, 0, 4, 2, 7, 11, 3, 12], 0);
    let mut msg = Batch::parse(&fields.wire()).unwrap();
    replace(&mut msg, &mut fields, 5, b"\xff\x00", "μ");
    replace(&mut msg, &mut fields, 6, b"\x80", "λ");
    let original = msg.values().get(5).unwrap();
    std::thread::scope(|scope| {
        scope.spawn(|| {
            let mut copy = msg.clone();
            copy.values_mut().set(5, b"different".as_slice());
            copy.labels_mut().clear();
            assert_eq!(copy.values().get(5).unwrap(), b"different");
            assert_eq!(copy.labels().len(), 0);
        });
        scope.spawn(|| {
            fields.check(&msg);
            assert!(
                msg.values()
                    .iter()
                    .eq(fields.values.iter().map(Vec::as_slice))
            );
            assert!(
                msg.labels()
                    .iter()
                    .map(|s| s.as_bytes())
                    .eq(fields.labels.iter().map(String::as_bytes))
            );
            assert!(std::ptr::eq(original, msg.values().get(5).unwrap()));
        });
        fields.check(&msg);
    });
    fields.check(&msg);
}

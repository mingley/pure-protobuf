#[test]
fn paged_snapshots_survive_fusion_independent_writes_and_remote_drop() {
    let mut fields = Fields::generated(&[8; 65], 0);
    let mut original = Batch::parse(&fields.wire()).unwrap();
    for i in [0, 1, 31, 32, 64] {
        replace(&mut original, &mut fields, i, &[0xff, i as u8], "λ");
    }
    let mut peer = original.clone();
    let mut peer_fields = fields.clone();
    let mut parent = Holder::new();
    parent.children_mut().push(Batch::new());
    parent.children_mut().push(original);
    let nested = parent.children().get(1).unwrap().to_owned();
    let saved = fields.clone();
    let worker = std::thread::spawn(move || {
        {
            let mut children = parent.children_mut();
            let mut child = children.get_mut(1).unwrap();
            for i in [33, 31, 0] {
                child.values_mut().set(i, b"\x80".as_slice());
                child.labels_mut().set(i, "μ");
                fields.values[i] = vec![0x80];
                fields.labels[i] = "μ".to_owned();
            }
        }
        let copy = parent.children().get(1).unwrap().to_owned();
        drop(parent);
        fields.check(&copy);
        copy
    });
    // An unoccupied cell in the same page and an existing edit both
    // require private slots once this page directory has been shared.
    let held = nested.values().get(31).unwrap();
    replace(&mut peer, &mut peer_fields, 33, b"peer", "peer");
    replace(&mut peer, &mut peer_fields, 31, b"", "");
    peer_fields.check(&peer);
    drop(peer);
    let copy = worker.join().unwrap();
    assert_eq!(copy.values().get(33).unwrap(), b"\x80");
    drop(copy);
    assert!(std::ptr::eq(held, nested.values().get(31).unwrap()));
    saved.check(&nested);
}

#[test]
fn paged_variable_runs_promote_on_long_write_append_or_repeat() {
    let widths: Vec<_> = (0..35).map(|i| [0, 1, 7, 15, 128][i % 5]).collect();
    let input = Fields::generated(&widths, 0);
    let mut wire = input.wire();
    for suffix in [&[10, 2, 255][..], &[18, 1, 255], &[10, 128], &[18, 2, 206]] {
        let len = wire.len();
        wire.extend(suffix);
        assert!(Batch::parse(&wire).is_err());
        wire.truncate(len);
    }
    for action in 0..3 {
        let mut fields = input.clone();
        let mut msg = Batch::parse(&wire).unwrap();
        for i in [2, 3, 31, 32, 34] {
            replace(&mut msg, &mut fields, i, &[0xfe, i as u8], "μ");
        }
        fields.check(&msg);
        match action {
            0 => replace(&mut msg, &mut fields, 4, &[0xff; 128], &"é".repeat(64)),
            1 => {
                msg.values_mut().push(b"tail".as_slice());
                msg.labels_mut().push("λ");
                fields.values.push(b"tail".to_vec());
                fields.labels.push("λ".to_owned());
            }
            _ => replace(&mut msg, &mut fields, 32, b"\x80", "λ"),
        }
        let copy = msg.clone();
        msg.values_mut().clear();
        msg.labels_mut().clear();
        assert_eq!(msg.serialize().unwrap(), []);
        drop(msg);
        fields.check(&copy);
    }
}

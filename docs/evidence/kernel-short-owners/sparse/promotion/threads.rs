#[test]
fn remote_drop_after_clustered_or_spread_edits_and_fusion() {
    for indices in [[3, 4, 5], [0, 4, 7]] {
        let mut fields = Fields::generated(&[8; 8], 0);
        let mut msg = Batch::parse(&fields.wire()).unwrap();
        replace(&mut msg, &mut fields, indices[0], b"\xff", "λ");
        replace(&mut msg, &mut fields, indices[1], b"", "");
        let sparse = msg.clone();
        let saved = fields.clone();
        replace(&mut msg, &mut fields, indices[2], b"\x80", "μ");
        let promoted = msg.clone();
        let promoted_fields = fields.clone();
        for i in 0..8 {
            replace(&mut msg, &mut fields, i, &[0xfe, i as u8], "é");
        }
        let mut parent = Holder::new();
        parent.children_mut().push(Batch::new());
        parent.children_mut().push(msg);
        // Transfer ownership. The receiving worker checks each generation,
        // then drops both the fused arena and its independently owned copies.
        std::thread::spawn(move || {
            let dense = parent.children().get(1).unwrap().to_owned();
            drop(parent);
            fields.check(&dense);
            saved.check(&sparse);
            drop(sparse);
            promoted_fields.check(&promoted);
            drop(promoted);
            fields.check(&dense);
        })
        .join()
        .unwrap();
    }
}

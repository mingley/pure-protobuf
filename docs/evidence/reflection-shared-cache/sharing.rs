// Appended to the existing meter and timing helpers by build.sh.
fn main() {
    let mode = std::env::args().nth(1).unwrap();
    let reverse = std::env::args().nth(2).unwrap() == "reverse";
    let marker = || pbrs::MessageDescriptor::builder("study.Marker").build();
    let fds = fs::read("mix.fds").unwrap();
    let mut base = DescriptorPool::from_file_descriptor_set(&fds).unwrap();
    base.register_message(marker());
    let base = Arc::new(base);
    let descriptors = |pool: &DescriptorPool| {
        (0..64)
            .map(|i| pool.get_message(&format!("study.Type{i}")).unwrap())
            .collect::<Vec<_>>()
    };
    let original = descriptors(&base);
    let mut workers = Vec::new();
    for _ in 0..4 {
        let handle = match mode.as_str() {
            "shared" => base.clone(),
            "wrapper" => Arc::new((*base).clone()),
            "tables" | "private" => {
                let mut copy = (*base).clone();
                // A write splits the pool and clears its parse tables. The
                // existing 64 descriptor addresses remain shared.
                copy.register_message(marker());
                if mode == "private" {
                    for desc in &original {
                        copy.register_message((**desc).clone());
                    }
                }
                Arc::new(copy)
            }
            _ => panic!("unknown pool mode"),
        };
        let types = descriptors(&handle);
        assert_eq!(Arc::ptr_eq(&base, &handle), mode == "shared");
        for (a, b) in types.iter().zip(&original) {
            assert_eq!(Arc::ptr_eq(a, b), mode != "private");
        }
        workers.push((handle, types));
    }
    let mut inputs = Vec::new();
    for name in ["one", "scalar", "nested", "words"] {
        let bytes = fs::read(format!("{name}.bin")).unwrap();
        let expected = fs::read(format!("{name}.expected")).unwrap();
        for (handle, types) in &workers {
            for desc in types {
                let msg =
                    DynamicMessage::parse_with_pool(desc.clone(), Some(handle.clone()), &bytes)
                        .unwrap();
                assert_eq!(msg.serialize().unwrap(), expected);
                assert!(Arc::ptr_eq(handle, msg.pool().unwrap()));
                if name == "nested" {
                    let Some(pbrs::Value::Message(child)) = msg.get_singular(9) else {
                        panic!("missing nested message");
                    };
                    assert!(Arc::ptr_eq(child.descriptor(), desc));
                }
            }
        }
        for (kind, base, width) in [
            ("first", 0, 1),
            ("second", 1, 1),
            ("2", 0, 2),
            ("8", 0, 8),
            ("64", 0, 64),
        ] {
            inputs.push((format!("{name}.{kind}"), bytes.clone(), base, width));
        }
    }
    if reverse {
        inputs.reverse();
    }
    for (label, bytes, base, width) in inputs {
        let wire = bytes.as_slice();
        measure(&label, "time", 4, |id, i| {
            let (handle, types) = &workers[id];
            let desc = &types[base + ((i + id) & (width - 1))];
            let msg = DynamicMessage::parse_with_pool(
                desc.clone(),
                Some(handle.clone()),
                black_box(wire),
            )
            .unwrap();
            drop(black_box(msg));
        });
    }
}

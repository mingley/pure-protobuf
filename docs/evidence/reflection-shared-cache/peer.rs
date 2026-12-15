// Warm only the peer. The mixed consumer also loads a native pool.
fn main() {
    let args: Vec<_> = std::env::args().collect();
    let (mode, side) = (args[1].as_str(), args[2].as_str());
    assert_eq!(side, "peer");
    let readers: usize = args[3].parse().unwrap();
    let fds = fs::read("mix.fds").unwrap();
    let pool = OtherPool::decode(fds.as_slice()).unwrap();
    let types: Vec<_> = (0..64)
        .map(|i| pool.get_message_by_name(&format!("study.Type{i}")).unwrap())
        .collect();
    let mut cases = Vec::new();
    for name in ["one", "scalar", "nested", "words"] {
        let bytes = fs::read(format!("{name}.bin")).unwrap();
        let expected = fs::read(format!("{name}.expected")).unwrap();
        for desc in &types {
            assert_eq!(
                Other::decode(desc.clone(), bytes.as_slice())
                    .unwrap()
                    .encode_to_vec(),
                expected
            );
        }
        for (kind, base, width) in [
            ("first", 0, 1),
            ("second", 1, 1),
            ("2", 0, 2),
            ("8", 0, 8),
            ("64", 0, 64),
        ] {
            cases.push((format!("{name}.{kind}"), bytes.clone(), base, width));
        }
    }
    if args[4] == "reverse" {
        cases.reverse();
    }
    for (label, bytes, base, width) in cases {
        let wire = bytes.as_slice();
        measure(&label, mode, readers, |id, i| {
            let desc = &types[base + ((i + id) & (width - 1))];
            let msg = Other::decode(desc.clone(), black_box(wire)).unwrap();
            drop(black_box(msg));
        });
    }
}

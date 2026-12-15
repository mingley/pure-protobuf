#[cfg(feature = "allocations")]
fn check_runs(raw: &[u8]) {
    use pbrs::ClearAndParse;
    let root = PathBuf::from(env::var_os("RUN_DATA").unwrap());
    let mut paths = fs::read_dir(root)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect::<Vec<_>>();
    paths.sort();
    for path in paths {
        let input = fs::read(path.join("nested.pb")).unwrap();
        let tag = path.file_name().unwrap().to_str().unwrap();
        let mut expected = peer::Nested::decode(input.as_slice()).unwrap();
        let original = expected.encode_to_vec();
        expected.children.push(peer::Branch::default());
        expected.merge(&[34, 2, 8, 103][..]).unwrap();
        for shared in [false, true] {
            let owner = shared.then(|| Bytes::copy_from_slice(&input));
            let mut value = native::Nested::parse_input(&input, owner.as_ref());
            assert_eq!(encode(&value), original);
            let saved = value.first().unwrap();
            count::start();
            value.children_mut().push(native::Branch::default());
            let append = count::stop();
            count::start();
            if shared {
                value
                    .merge_from_bytes_shared(Bytes::from_static(&[34, 2, 8, 103]))
                    .unwrap();
            } else {
                value.merge_from_bytes(&[34, 2, 8, 103]).unwrap();
            }
            let merge = count::stop();
            assert_eq!(encode(&value), expected.encode_to_vec());
            value.children_mut().clear();
            count::start();
            if let Some(source) = owner {
                value.merge_from_bytes_shared(source).unwrap();
            } else {
                value.merge_from_bytes(&input).unwrap();
            }
            let refill = count::stop();
            assert_eq!(encode(&value), original);
            drop(value);
            assert_eq!(encode(&saved), expected.children[0].encode_to_vec());
            println!("valid {tag} {shared} {append:?} {merge:?} {refill:?}");
        }
    }

    // Change the last child's contents or length, keeping a seven-child prefix.
    let mut full = vec![34, 19];
    full.extend([8, 1].repeat(9));
    full.push(8);
    for (label, child) in [
        ("inner-full", full.as_slice()),
        ("inner", &[34, 1, 8][..]),
        ("outer", &[34, 128]),
        ("long", &[34, 19, 8, 1]),
        ("utf8", &[34, 3, 18, 1, 255]),
    ] {
        let mut data = raw[..raw.len() - 21].to_vec();
        data.extend_from_slice(child);
        assert!(peer::Nested::decode(&data[..]).is_err());
        let mut prefix = peer::Nested::decode(raw).unwrap();
        prefix.children.pop();
        for shared in [false, true] {
            let mut value = native::Nested::default();
            let mut pos = 0;
            let mut owner =
                shared.then(|| pbrs::rt::Wire::from_bytes(Bytes::copy_from_slice(&data)));
            count::start();
            let err = value
                .merge_inner(&data, &mut owner, &mut pos, 0, true, None)
                .unwrap_err();
            let cost = count::stop();
            assert_eq!(encode(&value), prefix.encode_to_vec());
            assert_eq!(value.children().len(), 7);
            println!("invalid {label} {shared} {pos} {err:?} {cost:?}");
        }
    }
}

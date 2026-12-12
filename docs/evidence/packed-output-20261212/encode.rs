// Additional arms for the generated Ids consumer in repeated-copy-20261212.
        "short" | "double" | "negative" | "nine" | "edge" | "widths" | "warm" | "first" => {
            assert!(len > 0);
            let mut expected = r::Ids {
                ids: (0..len)
                    .map(|i| match op.as_str() {
                        "short" => i % 128,
                        "double" => 128 + i % 16_256,
                        "negative" => -1 - i,
                        "nine" => i64::MAX,
                        "edge" => match i {
                            1..=4 => -1,
                            5 => 128,
                            _ => 0,
                        },
                        "widths" => 1u64.wrapping_shl((7 * (i % 10)) as u32) as i64,
                        _ => ids.ids[i as usize],
                    })
                    .collect(),
            };
            let mut m = p::Ids::new();
            m.set_ids(expected.ids.iter().copied());
            let mut r = expected.clone();
            assert_eq!(m.serialize().unwrap(), r.encode_to_vec());
            let mut value = expected.ids[0];
            match op.as_str() {
                "warm" => pair!(
                    black_box(&m).serialize().unwrap(),
                    black_box(&r).encode_to_vec()
                ),
                "first" => {
                    let edit = || {
                        let mut fresh = parse();
                        fresh.ids_mut().set(0, 1i64);
                        fresh.serialize().unwrap()
                    };
                    let edit_prost = || {
                        let mut fresh = decode();
                        fresh.ids[0] = 1;
                        fresh.encode_to_vec()
                    };
                    expected.ids[0] = 1;
                    assert_eq!(edit(), expected.encode_to_vec());
                    assert_eq!(edit_prost(), expected.encode_to_vec());
                    return pair!(edit(), edit_prost());
                }
                _ => pair!(
                    {
                        value ^= 1;
                        m.ids_mut().set(0, black_box(value));
                        m.serialize().unwrap()
                    },
                    {
                        value ^= 1;
                        r.ids[0] = black_box(value);
                        r.encode_to_vec()
                    }
                ),
            }
            expected.ids[0] = value;
            if backend == "pbrs" {
                assert_eq!(m.ids().iter().collect::<Vec<_>>(), expected.ids);
                assert_eq!(m.serialize().unwrap(), expected.encode_to_vec());
            } else {
                assert_eq!(r, expected);
            }
        }

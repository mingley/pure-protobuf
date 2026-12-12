// Additional arms for repeated-copy's generated consumer. Here len is a byte width.
        "scalar" | "batch" => {
            assert!((1..=10).contains(&len));
            let largest = if len == 10 { -1i64 } else { ((1u64 << (len * 7)) - 1) as i64 };
            let mut value = largest;
            if op == "scalar" {
                let mut m = p::Id::new();
                m.set_id(value);
                let mut r = r::Id { id: value };
                assert_eq!(m.serialize().unwrap(), r.encode_to_vec());
                assert_eq!(r.encoded_len(), 1 + len as usize);
                pair!(
                    {
                        value ^= 1;
                        m.set_id(black_box(value));
                        m.serialize().unwrap()
                    },
                    {
                        value ^= 1;
                        r.id = black_box(value);
                        r.encode_to_vec()
                    }
                );
                let expected = r::Id { id: value }.encode_to_vec();
                if backend == "pbrs" {
                    assert_eq!(m.serialize().unwrap(), expected);
                } else {
                    assert_eq!(r.encode_to_vec(), expected);
                }
            } else {
                let mut expected = r::Ids {
                    ids: (0..256).map(|i| largest - i % 120).collect(),
                };
                let mut m = p::Ids::new();
                m.set_ids(expected.ids.iter().copied());
                let mut r = expected.clone();
                assert_eq!(m.serialize().unwrap(), r.encode_to_vec());
                assert_eq!(r.encoded_len(), 3 + 256 * len as usize);
                pair!(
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
                );
                expected.ids[0] = value;
                if backend == "pbrs" {
                    assert_eq!(m.serialize().unwrap(), expected.encode_to_vec());
                } else {
                    assert_eq!(r, expected);
                }
            }
        }

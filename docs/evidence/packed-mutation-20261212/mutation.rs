// Extra match arms for the PK-32b generated consumer. The first ID is zero.
        "edit" | "emit" | "cached" => {
            assert!(len > 0);
            let mut m = p::Ids::new();
            let mut r = r::Ids::default();
            copy(&mut m);
            clone(&mut r);
            // Prepare a populated destination and a different cached output.
            m.ids_mut().set(0, 1i64);
            r.ids[0] = 1;
            assert_eq!(m.serialize().unwrap(), r.encode_to_vec());
            let mut value = 1i64;
            match op.as_str() {
                "edit" => pair!(
                    {
                        value ^= 1;
                        m.ids_mut().set(0, black_box(value));
                        black_box(&m);
                    },
                    {
                        value ^= 1;
                        r.ids[0] = black_box(value);
                        black_box(&r);
                    }
                ),
                "emit" => pair!(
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
                _ => {
                    value = 0;
                    pair!(
                        {
                            copy(&mut m);
                            m.serialize().unwrap()
                        },
                        {
                            clone(&mut r);
                            r.encode_to_vec()
                        }
                    );
                }
            }
            let mut expected = ids.clone();
            expected.ids[0] = value;
            if backend == "pbrs" {
                assert_eq!(m.ids().iter().collect::<Vec<_>>(), expected.ids);
                assert_eq!(m.serialize().unwrap(), expected.encode_to_vec());
            } else {
                assert_eq!(r, expected);
                assert_eq!(r.encode_to_vec(), expected.encode_to_vec());
            }
        }

// Additional arms in the generated Id consumer. The argument is a wire width.
        "set" | "setsize" | "setbuffer" | "size" | "buffer" | "owned" => {
            assert!((1..=10).contains(&len));
            let mut value = if len == 10 { -1i64 } else { ((1u64 << (len * 7)) - 1) as i64 };
            let mut m = p::Id::new();
            m.set_id(value);
            let mut r = r::Id { id: value };
            let wire = r.encode_to_vec();
            assert_eq!(wire.len(), 1 + len as usize);
            assert_eq!(m.serialize().unwrap(), wire);
            assert_eq!(m.serialized_len(), wire.len());
            assert_eq!(r.encoded_len(), wire.len());
            match op.as_str() {
                "set" => {
                    pair!(
                        {
                            value ^= 1;
                            m.set_id(black_box(value));
                            black_box(&m);
                        },
                        {
                            value ^= 1;
                            r.id = black_box(value);
                            black_box(&r);
                        }
                    );
                    let actual = if backend == "pbrs" { m.id() } else { r.id };
                    assert_eq!(actual, value);
                }
                "setsize" => {
                    pair!(
                        {
                            value ^= 1;
                            m.set_id(black_box(value));
                            m.serialized_len()
                        },
                        {
                            value ^= 1;
                            r.id = black_box(value);
                            r.encoded_len()
                        }
                    );
                    let actual = if backend == "pbrs" { m.id() } else { r.id };
                    assert_eq!(actual, value);
                }
                "setbuffer" => {
                    let mut out = Vec::with_capacity(wire.len());
                    let capacity = out.capacity();
                    pair!(
                        {
                            out.clear();
                            value ^= 1;
                            m.set_id(black_box(value));
                            m.encode(&mut out).unwrap();
                            black_box(out.as_slice());
                        },
                        {
                            out.clear();
                            value ^= 1;
                            r.id = black_box(value);
                            r.encode(&mut out).unwrap();
                            black_box(out.as_slice());
                        }
                    );
                    assert_eq!(out.capacity(), capacity);
                    assert_eq!(out, r::Id { id: value }.encode_to_vec());
                }
                "size" => pair!(black_box(&m).serialized_len(), black_box(&r).encoded_len()),
                "buffer" => {
                    let mut out = Vec::with_capacity(wire.len());
                    let capacity = out.capacity();
                    pair!(
                        {
                            out.clear();
                            black_box(&m).encode(&mut out).unwrap();
                            black_box(out.as_slice());
                        },
                        {
                            out.clear();
                            black_box(&r).encode(&mut out).unwrap();
                            black_box(out.as_slice());
                        }
                    );
                    assert_eq!(out.capacity(), capacity);
                    assert_eq!(out, wire);
                }
                _ => pair!(
                    black_box(&m).serialize().unwrap(),
                    black_box(&r).encode_to_vec()
                ),
            }
        }

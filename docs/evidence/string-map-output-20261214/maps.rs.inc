use pbrs::rt::Bytes;

#[derive(Clone, PartialEq, prost::Message)]
struct Entry {
    #[prost(string, tag = "1")]
    key: String,
    #[prost(string, tag = "2")]
    value: String,
}

// Generate the same bytes in every process, regardless of HashMap seed.
fn fixture(n: usize, high: bool, long: bool, borrowed: bool, wide: bool) -> Bytes {
    if wide {
        return r::Rpc32 {
            ids: vec![300; 5],
            ..Default::default()
        }
        .encode_to_vec()
        .into();
    }
    let mut wire = r::Rpc32 {
        id: 7,
        method: "GET".into(),
        path: "/home".into(),
        user: "user".into(),
        meta: Some(r::Meta {
            id: 8,
            ts: 9,
            trace: "local".into(),
        }),
        ids: if borrowed {
            (1..=16).collect()
        } else {
            (1..=8).chain([128]).collect()
        },
        tags: vec!["a".into()],
        ..Default::default()
    }
    .encode_to_vec();
    let extra = [0x4a, 3, 1, 2, 3];
    if high {
        wire.extend(extra);
    }
    for i in 0..n {
        let entry = Entry {
            key: format!("k{i:02}"),
            value: if long {
                "x".repeat(121)
            } else {
                "value".into()
            },
        };
        assert_eq!(entry.encoded_len(), if long { 128 } else { 12 });
        wire.extend_from_slice(if high { &[0x82, 1] } else { &[0x42] });
        entry.encode_length_delimited(&mut wire).unwrap();
    }
    if !high {
        wire.extend(extra);
    }
    wire.into()
}

fn exercise<M>(
    iters: u64,
    tails: bool,
    fresh: bool,
    parse: impl Fn() -> M,
    write: impl Fn(&M) -> Vec<u8>,
    append: impl Fn(&M, &mut Vec<u8>),
    verify: impl Fn(&[u8]),
) {
    let sample = parse();
    let mut out = write(&sample);
    verify(&out);
    let capacity = out.capacity();
    out.clear();
    append(&sample, &mut out);
    verify(&out);
    assert_eq!(out.capacity(), capacity);
    drop(sample);

    // Match the previous second-write study. Each distinct message is
    // written once before measurement, without touching field accessors.
    let values: Vec<_> = (0..iters + 2048).map(|_| parse()).collect();
    for value in &values {
        black_box(write(black_box(value)));
    }
    let mut values = values.iter();
    if fresh {
        run(iters, tails, || {
            black_box(write(black_box(values.next().unwrap()))).len() as i64
        });
    } else {
        run(iters, tails, || {
            out.clear();
            append(black_box(values.next().unwrap()), &mut out);
            black_box(&out).len() as i64
        });
        verify(&out);
        assert_eq!(out.capacity(), capacity);
    }
    assert!(values.next().is_none());
}

fn main() {
    let args: Vec<_> = std::env::args().collect();
    let peer = args[1].as_str();
    if peer == "check" {
        println!(
            "pbrs {} {} Prost {} {}",
            size_of::<p::Rpc32>(),
            size_of::<p::High>(),
            size_of::<r::Rpc32>(),
            size_of::<r::High>()
        );
        return;
    }
    let mode = args[3].as_str();
    let n = args[4].parse().unwrap();
    let count = args[5].parse().unwrap();
    let tails = args.get(6).is_some_and(|s| s == "tails");
    if peer == "clock" {
        return run(count, tails, || black_box(0));
    }
    let borrowed = mode.starts_with("borrow");
    let high = mode.contains("high");
    let wide = mode.starts_with("wide");
    let fresh = mode.ends_with("fresh");
    let input = fixture(n, high, mode.contains("long"), borrowed, wide);
    macro_rules! bench {
        ($ty:ident) => {{
            let expected = r::$ty::decode(input.as_ref()).unwrap();
            assert_eq!(expected.headers.len(), if wide { 0 } else { n });
            let verify = |wire: &[u8]| {
                assert_eq!(wire.len(), input.len());
                assert_eq!(r::$ty::decode(wire).unwrap(), expected);
                if peer == "pbrs" {
                    // A single run of distinct, ordered keys retains insertion order.
                    assert_eq!(wire, input.as_ref());
                }
            };
            match peer {
                "pbrs" => exercise(
                    count,
                    tails,
                    fresh,
                    || {
                        if borrowed {
                            p::$ty::parse(input.as_ref()).unwrap()
                        } else {
                            p::$ty::parse_bytes(input.clone()).unwrap()
                        }
                    },
                    |m| m.serialize().unwrap(),
                    |m, out| m.encode(out).unwrap(),
                    verify,
                ),
                "prost" => exercise(
                    count,
                    tails,
                    fresh,
                    || {
                        if borrowed {
                            r::$ty::decode(input.as_ref()).unwrap()
                        } else {
                            r::$ty::decode(input.clone()).unwrap()
                        }
                    },
                    |m| m.encode_to_vec(),
                    |m, out| m.encode(out).unwrap(),
                    verify,
                ),
                _ => panic!("unknown peer"),
            }
        }};
    }
    if high {
        bench!(High);
    } else {
        bench!(Rpc32);
    }
}

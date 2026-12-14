// Appended to the pinned allocation and timing harness by build.sh.
use pbrs::rt::Bytes;

fn strip<'a>(s: &mut &'a str, prefix: &str) -> bool {
    if let Some(rest) = s.strip_prefix(prefix) {
        *s = rest;
        true
    } else {
        false
    }
}

#[allow(clippy::too_many_arguments)]
fn exercise<M: Clone>(
    mode: &str,
    input: Bytes,
    canonical: &[u8],
    edited: &[u8],
    expected: &[i32],
    iters: u64,
    tails: bool,
    parse: impl Fn(&Bytes) -> M,
    sum: impl Fn(&M) -> i64,
    write: impl Fn(&M) -> Vec<u8>,
    push: impl Fn(&mut M),
) {
    let _owner = input.clone();
    let mut value = parse(&input);
    let copy = value.clone();
    assert_eq!(
        sum(&value),
        expected.iter().copied().map(i64::from).sum::<i64>()
    );
    assert_eq!(write(&value), canonical);
    push(&mut value);
    assert_eq!(write(&value), edited);
    assert_eq!(write(&copy), canonical);
    drop((value, copy));

    match mode {
        "parse" => run(iters, tails, || {
            drop(black_box(parse(black_box(&input))));
            0
        }),
        "read" | "empty" | "lead" | "mixed" | "split" => run(iters, tails, || {
            let value = parse(black_box(&input));
            sum(black_box(&value))
        }),
        "forward" | "send" => run(iters, tails, || {
            let value = parse(black_box(&input));
            black_box(write(black_box(&value))).len() as i64
        }),
        "edit" => run(iters, tails, || {
            let mut value = parse(black_box(&input));
            push(black_box(&mut value));
            black_box(write(&value)).len() as i64
        }),
        "cycle" => run(iters, tails, || {
            let value = parse(black_box(&input));
            black_box(sum(black_box(&value)));
            let copy = black_box(value.clone());
            drop(value);
            sum(&copy)
        }),
        "clone" => {
            let value = parse(&input);
            run(iters, tails, || {
                drop(black_box(black_box(&value).clone()));
                0
            });
        }
        _ => panic!("unknown operation"),
    }
}

fn main() {
    let args: Vec<_> = std::env::args().collect();
    let peer = args[1].as_str();
    let tails = args.get(5).is_some_and(|s| s == "tails");
    let (mut mode, n) = if tails {
        args[2].split_once('_').unwrap()
    } else {
        (args[2].as_str(), args[3].as_str())
    };
    let iters = args[4].parse().unwrap();
    if peer == "clock" {
        return run(iters, tails, || black_box(0));
    }
    let n: usize = n.parse().unwrap();
    let fixed = strip(&mut mode, "fixed");
    let full = strip(&mut mode, "full");
    let scalar = strip(&mut mode, "scalar");
    let shared = strip(&mut mode, "share");
    let runs = matches!(mode, "empty" | "send");
    let count = if runs { 0 } else { n };
    let ids: Vec<_> = (0..count).map(|i| (i % 127 + 1) as i32).collect();

    macro_rules! compare {
        ($ty:ident) => {{
            let mut fixture = r::$ty::default();
            if scalar || full {
                fixture.id = 7;
            }
            if full {
                fixture.method = "GET".into();
                fixture.path = "/home".into();
                fixture.user = "user".into();
                fixture.meta = Some(r::Meta {
                    id: 8,
                    ts: 9,
                    trace: "local".into(),
                });
                fixture.tags.push("a".into());
                fixture.headers.insert("key".into(), "value".into());
                fixture.extra = vec![1, 2, 3];
            }
            let mut wire = Vec::new();
            if runs {
                wire.extend([0x32, 0].repeat(n));
            } else if mode == "lead" {
                wire.extend([0x32, 0]);
            }
            if matches!(mode, "split" | "mixed") {
                assert!(n >= 8 && n % 8 == 0);
                for (i, values) in ids.chunks_exact(n / 8).enumerate() {
                    if i != 0 && mode == "mixed" {
                        wire.extend([0x32, 0]);
                    }
                    r::$ty {
                        ids: values.to_vec(),
                        ..Default::default()
                    }
                    .encode(&mut wire)
                    .unwrap();
                }
                fixture.encode(&mut wire).unwrap();
                fixture.ids.clone_from(&ids);
            } else {
                fixture.ids.clone_from(&ids);
                fixture.encode(&mut wire).unwrap();
            }
            let canonical = fixture.encode_to_vec();
            let input = Bytes::from(wire);
            assert_eq!(r::$ty::decode(input.as_ref()).unwrap(), fixture);
            fixture.ids.push(99);
            let edited = fixture.encode_to_vec();
            match peer {
                "pbrs" => exercise(
                    mode,
                    input,
                    &canonical,
                    &edited,
                    &ids,
                    iters,
                    tails,
                    |b| {
                        if shared {
                            p::$ty::parse_bytes(black_box(b.clone())).unwrap()
                        } else {
                            p::$ty::parse(black_box(b.as_ref())).unwrap()
                        }
                    },
                    |m| m.ids().iter().map(i64::from).sum(),
                    |m| m.serialize().unwrap(),
                    |m| m.ids_mut().push(99),
                ),
                "prost" => exercise(
                    mode,
                    input,
                    &canonical,
                    &edited,
                    &ids,
                    iters,
                    tails,
                    |b| {
                        if shared {
                            r::$ty::decode(black_box(b.clone())).unwrap()
                        } else {
                            r::$ty::decode(black_box(b.as_ref())).unwrap()
                        }
                    },
                    |m| m.ids.iter().copied().map(i64::from).sum(),
                    |m| m.encode_to_vec(),
                    |m| m.ids.push(99),
                ),
                _ => panic!("unknown peer"),
            }
        }};
    }
    if fixed {
        compare!(RpcFixed);
    } else {
        compare!(Rpc32);
    }
}

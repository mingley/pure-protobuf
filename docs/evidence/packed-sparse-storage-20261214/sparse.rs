// Appended to the pinned generated consumer's timer and allocation windows.
fn fixture(shape: &str, n: usize) -> r::Rpc32 {
    let mut msg = r::Rpc32 {
        ids: (0..n).map(|i| (i % 127 + 1) as i32).collect(),
        ..Default::default()
    };
    if matches!(shape, "scalar" | "full") {
        msg.id = 7;
    }
    if shape == "full" {
        msg.method = "GET".into();
        msg.path = "/home".into();
        msg.user = "user".into();
        msg.meta = Some(r::Meta {
            id: 8,
            ts: 9,
            trace: "local".into(),
        });
        msg.tags.push("a".into());
        msg.headers.insert("key".into(), "value".into());
        msg.extra = vec![1, 2, 3];
    }
    msg
}

#[allow(clippy::too_many_arguments)]
fn exercise<M: Default + Clone>(
    shape: &str,
    case: &str,
    n: usize,
    iters: u64,
    tails: bool,
    parse: impl Fn(&Bytes) -> M,
    read: impl Fn(&M) -> i64,
    set: impl Fn(&mut M, &[i32]),
    push: impl Fn(&mut M),
    encode: impl Fn(&M) -> Vec<u8>,
) {
    let fixture = fixture(shape, n);
    let input = Bytes::from(fixture.encode_to_vec());
    let _other_handle = input.clone();
    let ids = fixture.ids.as_slice();
    let sum: i64 = ids.iter().copied().map(i64::from).sum();
    let mut msg = parse(&input);
    assert_eq!(read(&msg), sum);
    assert_eq!(encode(&msg), input);
    let original = msg.clone();
    set(&mut msg, &[]);
    let mut edited = fixture.clone();
    edited.ids.clear();
    assert_eq!(encode(&msg), edited.encode_to_vec());
    set(&mut msg, ids);
    assert_eq!(encode(&msg), input);
    push(&mut msg);
    edited.ids.extend_from_slice(ids);
    edited.ids.push(99);
    assert_eq!(encode(&msg), edited.encode_to_vec());
    assert_eq!(encode(&original), input);
    drop((msg, original));

    let source = parse(&input);
    match case {
        "set" => run(iters, tails, || {
            let mut current = M::default();
            set(&mut current, black_box(ids));
            drop(black_box(current));
            0
        }),
        "setcopy" => run(iters, tails, || {
            let mut current = M::default();
            set(&mut current, black_box(ids));
            drop(black_box(black_box(&current).clone()));
            0
        }),
        "clear" => run(iters, tails, || {
            let mut current = parse(black_box(&input));
            set(&mut current, black_box(&[]));
            black_box(encode(&current)).len() as i64
        }),
        "read" => run(iters, tails, || {
            let current = parse(black_box(&input));
            read(black_box(&current))
        }),
        "clone" | "warm" => {
            if case == "warm" {
                black_box(read(&source));
            }
            run(iters, tails, || {
                drop(black_box(black_box(&source).clone()));
                0
            });
        }
        "edit" => run(iters, tails, || {
            let mut current = parse(black_box(&input));
            push(&mut current);
            black_box(encode(&current)).len() as i64
        }),
        "forward" => run(iters, tails, || {
            let current = parse(black_box(&input));
            black_box(encode(&current)).len() as i64
        }),
        "cached" => {
            drop(black_box(encode(&source)));
            run(iters, tails, || {
                black_box(encode(black_box(&source))).len() as i64
            });
        }
        "cycle" => run(iters, tails, || {
            let current = parse(black_box(&input));
            black_box(read(&current));
            let copy = black_box(current.clone());
            drop(current);
            read(&copy)
        }),
        _ => panic!("unknown operation"),
    }
}

fn main() {
    let args = std::env::args().collect::<Vec<_>>();
    let peer = &args[1];
    if peer == "sizes" {
        println!(
            "[{},{},{},{}]",
            size_of::<p::Ids32>(),
            size_of::<p::Rpc32>(),
            size_of::<r::Ids32>(),
            size_of::<r::Rpc32>(),
        );
        return;
    }
    let tails = args.get(5).is_some_and(|s| s == "tails");
    let (case, n) = if tails {
        args[2].split_once('_').unwrap()
    } else {
        (args[2].as_str(), args[3].as_str())
    };
    let n = n.parse().unwrap();
    let iters = args[4].parse().unwrap();
    let (shape, case) = ["scalar", "full"]
        .iter()
        .find_map(|s| case.strip_prefix(s).map(|op| (*s, op)))
        .unwrap_or(("ids", case));
    let (shared, case) = case
        .strip_prefix("share")
        .map_or((false, case), |s| (true, s));
    match peer.as_str() {
        "pbrs" => exercise(
            shape,
            case,
            n,
            iters,
            tails,
            |b| {
                if shared {
                    p::Rpc32::parse_bytes(black_box(b.clone())).unwrap()
                } else {
                    p::Rpc32::parse(black_box(b.as_ref())).unwrap()
                }
            },
            |m| m.ids().iter().map(i64::from).sum(),
            |m, values| m.set_ids(values.iter().copied()),
            |m| m.ids_mut().push(99),
            |m| m.serialize().unwrap(),
        ),
        "prost" => exercise(
            shape,
            case,
            n,
            iters,
            tails,
            |b| {
                if shared {
                    r::Rpc32::decode(black_box(b.clone())).unwrap()
                } else {
                    r::Rpc32::decode(black_box(b.as_ref())).unwrap()
                }
            },
            |m| m.ids.iter().copied().map(i64::from).sum(),
            |m, values| m.ids = values.to_vec(),
            |m| m.ids.push(99),
            |m| m.encode_to_vec(),
        ),
        "clock" => run(iters, tails, || black_box(0)),
        _ => panic!("unknown peer"),
    }
}

#[test]
fn fresh_setter_and_clone_match_prost() {
    for n in [0, 1, 16] {
        let expected = fixture("ids", n);
        let mut actual = p::Rpc32::default();
        actual.set_ids(expected.ids.iter().copied());
        let copy = actual.clone();
        let wire = expected.encode_to_vec();
        assert_eq!(actual.serialize().unwrap(), wire);
        assert_eq!(copy.serialize().unwrap(), wire);
        assert!(actual.ids().iter().eq(expected.ids.iter().copied()));
        assert!(copy.ids().iter().eq(expected.ids.iter().copied()));
    }
}

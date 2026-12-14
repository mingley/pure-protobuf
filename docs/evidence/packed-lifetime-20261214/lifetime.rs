// Inserted after the existing generated reader and its timing windows.
#[cfg(feature = "allocations")]
fn stage<T>(name: &str, f: impl FnOnce() -> T) -> T {
    count::start();
    let value = black_box(f());
    let (calls, bytes) = count::stop();
    println!("{name},{calls},{bytes}");
    value
}

#[allow(clippy::too_many_arguments)]
fn exercise<M: Clone>(
    mode: &str,
    parse: impl Fn() -> M,
    read: impl Fn(&M) -> i64,
    edit: impl Fn(&mut M),
    encode: impl Fn(&M) -> Vec<u8>,
    bytes: &[u8],
    edited: &[u8],
    expected: i64,
    iters: u64,
    tails: bool,
) {
    let original = parse();
    let mut copy = original.clone();
    assert_eq!(encode(&copy), bytes);
    assert_eq!(read(&original), expected);
    copy = original.clone();
    assert_eq!(read(&copy), expected);
    edit(&mut copy);
    assert_eq!(encode(&copy), edited);
    assert_eq!(encode(&copy.clone()), edited);
    assert_eq!(encode(&original), bytes);
    drop((copy, original));

    #[cfg(feature = "allocations")]
    if mode == "trace" {
        let mut msg = stage("parse", &parse);
        let cold = stage("clone-cold", || msg.clone());
        assert_eq!(stage("read-copy", || read(&cold)), expected);
        drop(cold);
        assert_eq!(stage("first-output", || encode(&msg)), bytes);
        assert_eq!(stage("repeat-output", || encode(&msg)), bytes);
        assert_eq!(stage("first-read", || read(&msg)), expected);
        let warm = stage("clone-read", || msg.clone());
        assert_eq!(stage("read-warm-copy", || read(&warm)), expected);
        stage("edit", || edit(&mut msg));
        assert_eq!(stage("edit-output", || encode(&msg)), edited);
        assert_eq!(stage("cached-output", || encode(&msg)), edited);
        let changed = stage("clone-edit", || msg.clone());
        assert_eq!(stage("copy-output", || encode(&changed)), edited);
        assert_eq!(encode(&warm), bytes);
        return;
    }

    let mut msg = parse();
    match mode {
        "cold" => {}
        "read" => {
            black_box(read(&msg));
        }
        "edited" | "forward" => {
            edit(&mut msg);
            drop(black_box(encode(&msg)));
        }
        "first" => {
            return run(iters, tails, || {
                let mut current = parse();
                edit(&mut current);
                black_box(encode(&current)).len() as i64
            });
        }
        "cached" => {
            drop(black_box(encode(&msg)));
            return run(iters, tails, || {
                black_box(encode(black_box(&msg))).len() as i64
            });
        }
        _ => panic!("unknown copy mode"),
    }
    let source = black_box(&msg);
    if mode == "forward" {
        run(iters, tails, || {
            let copy = black_box(source.clone());
            black_box(encode(&copy)).len() as i64
        });
    } else {
        run(iters, tails, || {
            drop(black_box(source.clone()));
            0
        });
    }
}

fn lifetime(peer: &str, case: &str, n: usize, iters: u64, tails: bool) {
    let (rpc, case) = case
        .strip_prefix("rpc")
        .map_or((false, case), |s| (true, s));
    let (share, mode) = case
        .strip_prefix("share")
        .map_or((false, case), |s| (true, s));
    let values = input("ones", n);
    let sum = values.ids.iter().sum();
    macro_rules! compare {
        ($ty:ident) => {{
            let mut want = r::$ty {
                ids: values.ids,
                ..Default::default()
            };
            let input = Bytes::from(want.encode_to_vec());
            let shared = input.clone();
            want.ids.push(99);
            let edited = want.encode_to_vec();
            match peer {
                "pbrs" => exercise(
                    mode,
                    || {
                        if share {
                            p::$ty::parse_bytes(black_box(shared.clone())).unwrap()
                        } else {
                            p::$ty::parse(black_box(input.as_ref())).unwrap()
                        }
                    },
                    |m| m.ids().iter().sum(),
                    |m| m.ids_mut().push(99),
                    |m| m.serialize().unwrap(),
                    &input,
                    &edited,
                    sum,
                    iters,
                    tails,
                ),
                "prost" => exercise(
                    mode,
                    || {
                        if share {
                            r::$ty::decode(black_box(shared.clone())).unwrap()
                        } else {
                            r::$ty::decode(black_box(input.as_ref())).unwrap()
                        }
                    },
                    |m| m.ids.iter().sum(),
                    |m| m.ids.push(99),
                    |m| m.encode_to_vec(),
                    &input,
                    &edited,
                    sum,
                    iters,
                    tails,
                ),
                _ => panic!("unknown peer"),
            }
        }};
    }
    if rpc {
        compare!(Rpc);
    } else {
        compare!(Ids);
    }
}

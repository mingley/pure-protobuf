// For front and rear, n counts payload bytes. Other shapes specify ID count.
fn fixture(shape: &str, n: usize) -> r::Ids {
    match shape {
        "front" | "rear" => {
            let mut ids = vec![7; n % 10];
            ids.extend(std::iter::repeat_n(-1, n / 10));
            if shape == "rear" {
                ids.reverse();
            }
            r::Ids { ids }
        }
        "reverse" => {
            let mut values = input("blend", n);
            values.ids.reverse();
            values
        }
        _ => input(shape, n),
    }
}

fn additional(case: &str, peer: &str, n: usize, iters: u64, tails: bool) {
    let (mode, shape) = if let Some(shape) = case.strip_prefix("append") {
        ("append", shape)
    } else if let Some(shape) = case.strip_prefix("read") {
        ("read", shape)
    } else if let Some(shape) = case.strip_prefix("parse") {
        ("parse", shape)
    } else {
        ("cached", case.strip_prefix("cached").unwrap())
    };
    let expected = fixture(shape, n);
    let bytes = expected.encode_to_vec();
    if matches!(shape, "rear" | "front") {
        let mut pos = 1;
        let size = pbrs::rt::decode_varint(&bytes, &mut pos).unwrap() as usize;
        assert_eq!((size, bytes.len() - pos), (n, n));
    }
    let parse = || p::Ids::parse(black_box(bytes.as_slice())).unwrap();
    let decode = || r::Ids::decode(black_box(bytes.as_slice())).unwrap();
    let a = |m: &p::Ids| m.ids().iter().fold(0, i64::wrapping_add);
    let b = |m: &r::Ids| m.ids.iter().copied().fold(0, i64::wrapping_add);
    let mut native = parse();
    let mut other = decode();
    assert!(native.ids().iter().eq(expected.ids.iter().copied()));
    assert_eq!(other.ids, expected.ids);
    assert_eq!(native.serialize().unwrap(), bytes);
    assert_eq!(a(&native), b(&other));
    native.ids_mut().push(99);
    other.ids.push(99);
    assert_eq!(native.serialize().unwrap(), other.encode_to_vec());
    let mut invalid = bytes.clone();
    *invalid.last_mut().unwrap() |= 128;
    assert!(p::Ids::parse(&invalid).is_err());
    assert!(r::Ids::decode(invalid.as_slice()).is_err());

    match (mode, peer) {
        ("read", "pbrs") => run(iters, tails, || a(&parse())),
        ("read", "prost") => run(iters, tails, || b(&decode())),
        ("append", "pbrs") => run(iters, tails, || {
            let mut m = parse();
            let result = a(&m);
            m.ids_mut().push(99);
            drop(black_box(m));
            result
        }),
        ("append", "prost") => run(iters, tails, || {
            let mut m = decode();
            let result = b(&m);
            m.ids.push(99);
            drop(black_box(m));
            result
        }),
        ("parse", "pbrs") => measure(iters, parse),
        ("parse", "prost") => measure(iters, decode),
        ("cached", "pbrs") => {
            let m = parse();
            black_box(a(&m));
            run(iters, tails, || a(black_box(&m)));
        }
        ("cached", "prost") => {
            let m = decode();
            black_box(b(&m));
            run(iters, tails, || b(black_box(&m)));
        }
        _ => panic!("unknown mode or peer"),
    }
}

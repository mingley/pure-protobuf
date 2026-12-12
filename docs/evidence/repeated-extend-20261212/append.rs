// Included after the generated types and counters in pbrs-codec-proof.
fn measure<R>(n: u64, f: impl Fn() -> R) {
    for _ in 0..64 {
        drop(black_box(f()));
    }
    let start = cpu_ns();
    let wall = std::time::Instant::now();
    #[cfg(feature = "allocations")]
    count::start();
    for _ in 0..n {
        drop(black_box(f()));
    }
    #[cfg(feature = "allocations")]
    let (allocs, bytes) = count::stop();
    let elapsed = wall.elapsed().as_nanos();
    let cpu = cpu_ns() - start;
    #[cfg(feature = "allocations")]
    {
        black_box((cpu, elapsed));
        println!(",,{allocs},{bytes}");
    }
    #[cfg(not(feature = "allocations"))]
    println!("{cpu},{elapsed},,");
}

fn main() {
    let mut args = std::env::args().skip(1);
    let backend = args.next().unwrap();
    let op = args.next().unwrap();
    let len = args.next().unwrap().parse::<i64>().unwrap();
    let n = args.next().unwrap().parse::<u64>().unwrap();
    assert!(len >= 0 && n > 0 && args.next().is_none());
    let batch: Vec<i64> = (1..=len).collect();
    let prefix = r::Ids {
        ids: vec![7, -1, 300],
    };
    let wire = prefix.encode_to_vec();
    let mut expected = if op == "roundtrip" {
        prefix
    } else {
        r::Ids::default()
    };
    expected.ids.extend_from_slice(&batch);
    let result = expected.encode_to_vec();
    let input = || black_box(batch.as_slice()).iter().copied();
    macro_rules! pair {
        ($p:expr, $r:expr, $check:expr) => {{
            let native = || $p;
            let prost = || $r;
            $check(native(), prost());
            match backend.as_str() {
                "pbrs" => measure(n, native),
                "prost" => measure(n, prost),
                _ => panic!("unexpected peer"),
            }
        }};
    }
    let check = |m: p::Ids, r: r::Ids| {
        assert_eq!(m.ids().iter().collect::<Vec<_>>(), expected.ids);
        assert_eq!(m.serialize().unwrap(), result);
        assert_eq!(r, expected);
    };
    match op.as_str() {
        "parse" => pair!(
            p::Ids::parse(black_box(result.as_slice())).unwrap(),
            r::Ids::decode(black_box(result.as_slice())).unwrap(),
            check
        ),
        "set" => pair!(
            {
                let mut m = p::Ids::new();
                m.set_ids(input());
                m
            },
            r::Ids {
                ids: input().collect()
            },
            check
        ),
        "push" => pair!(
            {
                let mut m = p::Ids::new();
                for value in input() {
                    m.ids_mut().push(value);
                }
                m
            },
            {
                let mut m = r::Ids::default();
                for value in input() {
                    m.ids.push(value);
                }
                m
            },
            check
        ),
        "append" => pair!(
            {
                let mut m = p::Ids::new();
                m.ids_mut().extend(input());
                m
            },
            {
                let mut m = r::Ids::default();
                m.ids.extend(input());
                m
            },
            check
        ),
        "filter" => pair!(
            {
                let mut m = p::Ids::new();
                m.ids_mut().extend(input().filter(|&v| v > 0));
                m
            },
            {
                let mut m = r::Ids::default();
                m.ids.extend(input().filter(|&v| v > 0));
                m
            },
            check
        ),
        "roundtrip" => pair!(
            {
                let mut m = p::Ids::parse(black_box(wire.as_slice())).unwrap();
                m.ids_mut().extend(input());
                m.serialize().unwrap()
            },
            {
                let mut m = r::Ids::decode(black_box(wire.as_slice())).unwrap();
                m.ids.extend(input());
                m.encode_to_vec()
            },
            |a: Vec<u8>, b: Vec<u8>| {
                assert_eq!(a, result);
                assert_eq!(b, result);
            }
        ),
        _ => panic!("unexpected operation"),
    }
}

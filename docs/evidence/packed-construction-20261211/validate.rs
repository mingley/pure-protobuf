// Use a reproducible, non-periodic distribution over protobuf varint widths.
fn input(case: &str, n: usize) -> r::Ids {
    let mut state = 42u32;
    let ids = (0..n)
        .map(|i| {
            state = state.wrapping_mul(1664525).wrapping_add(1013904223);
            let x = i64::from(state >> 24);
            match case {
                "ones" => x & 127,
                "pairs" => x + 128,
                "mixed" => x,
                "varied" => i64::from((state >> 2) & ((1 << (7 * (1 + (state >> 30)))) - 1)),
                "wide" => -x - 1,
                "parse" => i as i64,
                _ => panic!("unknown case"),
            }
        })
        .collect();
    r::Ids { ids }
}

fn main() {
    let a = std::env::args().collect::<Vec<_>>();
    let (peer, case, n, iters) = (
        a[1].as_str(),
        a[2].as_str(),
        a[3].parse::<usize>().unwrap(),
        a[4].parse::<u64>().unwrap(),
    );
    let expected = input(case.trim_start_matches("read"), n);
    let bytes = expected.encode_to_vec();
    let p = p::Ids::parse(&bytes).unwrap();
    let r = r::Ids::decode(bytes.as_slice()).unwrap();
    assert_eq!(r.ids, expected.ids);
    assert_eq!(p.ids().iter().collect::<Vec<_>>(), expected.ids);
    assert_eq!(p.serialize().unwrap(), bytes);
    assert_eq!(r.encode_to_vec(), bytes);
    match (peer, case.starts_with("read")) {
        ("pbrs", false) => measure(iters, || p::Ids::parse(black_box(&bytes)).unwrap()),
        ("prost", false) => measure(iters, || {
            r::Ids::decode(black_box(bytes.as_slice())).unwrap()
        }),
        ("pbrs", true) => measure(iters, || {
            p::Ids::parse(black_box(&bytes))
                .unwrap()
                .ids()
                .iter()
                .sum::<i64>()
        }),
        ("prost", true) => measure(iters, || {
            r::Ids::decode(black_box(bytes.as_slice()))
                .unwrap()
                .ids
                .iter()
                .sum::<i64>()
        }),
        _ => panic!("unknown peer"),
    }
}

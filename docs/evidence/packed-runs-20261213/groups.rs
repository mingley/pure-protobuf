// Appended to the pinned generated proof consumer by build.sh.
fn fixture(case: &str, width: usize) -> r::Ids {
    if case == "readgroup" {
        assert!(matches!(width, 1 | 2 | 4 | 8 | 16 | 32 | 64));
        let mut source = input("blend", 256);
        let (neg, short): (Vec<_>, Vec<_>) = source.ids.iter().copied().partition(|&v| v < 0);
        assert_eq!((neg.len(), short.len()), (64, 192));
        let mut ids = Vec::with_capacity(256);
        for (a, b) in neg.chunks_exact(width).zip(short.chunks_exact(3 * width)) {
            ids.extend_from_slice(a);
            ids.extend_from_slice(b);
        }
        let mut sorted = ids.clone();
        sorted.sort_unstable();
        source.ids.sort_unstable();
        assert_eq!(sorted, source.ids);
        let runs: Vec<_> = ids
            .split(|&x| x >= 0)
            .filter(|run| !run.is_empty())
            .collect();
        assert_eq!(runs.len(), 64 / width);
        assert!(runs.iter().all(|run| run.len() == width));
        let message = r::Ids { ids };
        assert_eq!(message.encoded_len(), 943);
        return message;
    }
    assert_eq!(width, 256);
    match case {
        "readalternating" => {
            let mut msg = input("negative", width);
            let short = input("mixed", width);
            for i in (1..width).step_by(2) {
                msg.ids[i] = short.ids[i];
            }
            msg
        }
        "readblend" | "readnegative" | "readpairs" | "readrange" => input(&case[4..], width),
        _ => panic!("unknown case"),
    }
}

fn read_pbrs(bytes: &[u8]) -> i64 {
    p::Ids::parse(bytes)
        .unwrap()
        .ids()
        .iter()
        .fold(0, i64::wrapping_add)
}

fn read_prost(bytes: &[u8]) -> i64 {
    r::Ids::decode(bytes)
        .unwrap()
        .ids
        .iter()
        .copied()
        .fold(0, i64::wrapping_add)
}

fn run(iters: u64, tails: bool, mut op: impl FnMut() -> i64) {
    if !tails {
        return measure(iters, op);
    }
    // Store samples outside the measured operation. Keep the clock overhead.
    let mut samples = Vec::with_capacity(iters as usize);
    for _ in 0..2048 {
        black_box(op());
    }
    for _ in 0..iters {
        let start = std::time::Instant::now();
        black_box(op());
        samples.push(start.elapsed().as_nanos());
    }
    for ns in samples {
        println!("{ns}");
    }
}

fn main() {
    let args = std::env::args().collect::<Vec<_>>();
    let expected = fixture(&args[2], args[3].parse().unwrap());
    let iters = args[4].parse().unwrap();
    let tails = args.get(5).is_some_and(|v| v == "tails");
    let bytes = expected.encode_to_vec();
    let mut built = p::Ids::new();
    built.set_ids(expected.ids.iter().copied());
    assert_eq!(built.serialize().unwrap(), bytes);
    let wire = bytes.as_slice();
    let p = p::Ids::parse(wire).unwrap();
    let r = r::Ids::decode(wire).unwrap();
    assert_eq!(p.ids().iter().collect::<Vec<_>>(), expected.ids);
    assert_eq!(r.ids, expected.ids);
    assert_eq!(p.serialize().unwrap(), bytes);
    assert_eq!(r.encode_to_vec(), bytes);
    let sum = expected.ids.iter().copied().fold(0, i64::wrapping_add);
    assert_eq!(read_pbrs(wire), sum);
    assert_eq!(read_prost(wire), sum);
    match args[1].as_str() {
        "pbrs" => run(iters, tails, || read_pbrs(black_box(wire))),
        "prost" => run(iters, tails, || read_prost(black_box(wire))),
        "clock" if tails => run(iters, true, || black_box(0)),
        _ => panic!("unknown peer"),
    }
}

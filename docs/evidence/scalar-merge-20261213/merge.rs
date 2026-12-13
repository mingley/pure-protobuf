use pbrs::{AsView, ClearAndParse, MergeFrom};

fn sample(iters: u64, tails: bool, mut op: impl FnMut()) {
    if !tails {
        return measure(iters, op);
    }
    for _ in 0..2048 {
        op();
    }
    let mut samples = Vec::with_capacity(iters as usize);
    for _ in 0..iters {
        let start = std::time::Instant::now();
        op();
        samples.push(start.elapsed().as_nanos());
    }
    for elapsed in samples {
        println!("{elapsed}");
    }
}

fn main() {
    let args: Vec<_> = std::env::args().collect();
    let peer = args[1].as_str();
    let case = &args[2];
    let iters = args[4].parse().unwrap();
    let tails = args.get(5).is_some_and(|v| v == "tails");
    if peer == "clock" {
        return sample(iters, tails, || black_box(()));
    }
    let mode = case.trim_end_matches(|c: char| c.is_ascii_digit());
    let size = if tails { &case[mode.len()..] } else { &args[3] };
    macro_rules! bench {
        ($ty:ident, $src:expr, $dst:expr) => {{
            let src = $src;
            let mut dst = $dst;
            let bytes = src.encode_to_vec();
            let native = p::$ty::parse(&bytes).unwrap();
            let mut out = p::$ty::parse(&dst.encode_to_vec()).unwrap();
            assert_eq!(native.serialize().unwrap(), bytes);
            let mut expected = dst.clone();
            expected.merge(bytes.as_slice()).unwrap();
            let _ = out.serialized_len();
            let mut buf = Vec::with_capacity(bytes.len());
            match (peer, mode) {
                ("pbrs", "typed") => sample(iters, tails, || {
                    black_box(&mut out).merge_from(black_box(&native).as_view());
                }),
                ("prost", "typed") => sample(iters, tails, || {
                    let tmp = black_box(&src).encode_to_vec();
                    black_box(&mut dst).merge(tmp.as_slice()).unwrap();
                }),
                ("pbrs", "reuse") => sample(iters, tails, || {
                    buf.clear();
                    black_box(&native).encode(&mut buf).unwrap();
                    black_box(&mut out).merge_from_bytes(&buf).unwrap();
                }),
                ("prost", "reuse") => sample(iters, tails, || {
                    buf.clear();
                    black_box(&src).encode(&mut buf).unwrap();
                    black_box(&mut dst).merge(buf.as_slice()).unwrap();
                }),
                ("pbrs", "wire") => sample(iters, tails, || {
                    black_box(&mut out)
                        .merge_from_bytes(black_box(bytes.as_slice()))
                        .unwrap();
                }),
                ("prost", "wire") => sample(iters, tails, || {
                    black_box(&mut dst)
                        .merge(black_box(bytes.as_slice()))
                        .unwrap();
                }),
                _ => panic!("unknown peer or mode"),
            }
            if peer == "pbrs" {
                assert_eq!(out.serialized_len(), expected.encoded_len());
                assert_eq!(out.serialize().unwrap(), expected.encode_to_vec());
            } else {
                assert_eq!(dst, expected);
            }
        }};
    }
    if size == "1" {
        return bench!(Id, r::Id { id: 123456789 }, r::Id { id: 5 });
    }
    let src = match size {
        "0" => r::Scalars::default(),
        "2" => r::Scalars {
            seq: 99,
            status: 777,
            ..Default::default()
        },
        "6" => r::Scalars {
            id: 7,
            seq: 99,
            ok: true,
            status: 1,
            ts: 123456789,
            lat: 42.5,
        },
        _ => panic!("unknown case"),
    };
    bench!(
        Scalars,
        src,
        r::Scalars {
            id: 3,
            seq: 1,
            ok: true,
            status: 2,
            ts: 1,
            lat: -1.5
        }
    );
}

// Check the bytes produced by the public generated encoder after each run.
fn encode_ids(peer: &str, width: u32, iters: u64, tails: bool) {
    let src = id_of_width(width);
    let expected = src.encode_to_vec();
    let native = p::Id::parse(&expected).unwrap();
    let mut buf = Vec::with_capacity(expected.len());
    match peer {
        "pbrs" => sample(iters, tails, || {
            buf.clear();
            black_box(&native).encode(&mut buf).unwrap();
            black_box(buf.as_slice());
        }),
        "prost" => sample(iters, tails, || {
            buf.clear();
            black_box(&src).encode(&mut buf).unwrap();
            black_box(buf.as_slice());
        }),
        _ => panic!("unknown peer"),
    }
    assert_eq!(buf, expected);
}

// Use a complete cycle for the 500- and 1000-call instruction windows.
// Change values and widths in the same order for both peers.
fn varying(peer: &str, iters: u64, tails: bool, merge: bool) {
    let mut seed = 279u32;
    let mut ids: Vec<_> = (0..100)
        .map(|i| {
            let mut id = id_of_width(i % 10 + 1);
            id.id ^= i64::from(i / 10) << 3;
            id
        })
        .collect();
    for i in (1..ids.len()).rev() {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        ids.swap(i, seed as usize % (i + 1));
    }
    let native: Vec<_> = ids
        .iter()
        .map(|id| {
            let bytes = id.encode_to_vec();
            let parsed = p::Id::parse(&bytes).unwrap();
            assert_eq!(parsed.serialize().unwrap(), bytes);
            parsed
        })
        .collect();
    let mut buf = Vec::with_capacity(11);
    let mut out = p::Id::new();
    let mut dst = r::Id::default();
    let mut i = 0;
    match peer {
        "pbrs" => sample(iters, tails, || {
            i = (i + 1) % native.len();
            buf.clear();
            black_box(&native[i]).encode(&mut buf).unwrap();
            if merge {
                black_box(&mut out).merge_from_bytes(&buf).unwrap();
            } else {
                black_box(buf.as_slice());
            }
        }),
        "prost" => sample(iters, tails, || {
            i = (i + 1) % ids.len();
            buf.clear();
            black_box(&ids[i]).encode(&mut buf).unwrap();
            if merge {
                black_box(&mut dst).merge(buf.as_slice()).unwrap();
            } else {
                black_box(buf.as_slice());
            }
        }),
        _ => panic!("unknown peer"),
    }
    assert_eq!(buf, ids[i].encode_to_vec());
    if merge && peer == "pbrs" {
        assert_eq!(out.serialized_len(), buf.len());
        assert_eq!(out.serialize().unwrap(), buf);
    } else if merge {
        assert_eq!(dst, ids[i]);
    }
}

// Generated scalar control. Both peers see the same sequence for every call.
fn main() {
    let mut args = std::env::args().skip(1);
    let peer = args.next().unwrap();
    let op = args.next().unwrap();
    let shape = args.next().unwrap();
    let n: u64 = args.next().unwrap().parse().unwrap();
    assert!(args.next().is_none() && n > 0);

    let mut state = 0x138f_a303_ab29_be01u64;
    let values: Vec<i64> = (0..8192)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            let width = match shape.as_str() {
                "all" => 1 + state % 10,
                "short" => 1 + state % 3,
                "wide" => 8 + state % 3,
                _ => panic!("unknown shape"),
            };
            let bit = 7 * (width - 1);
            ((1u64 << bit) | (state.rotate_left(21) & ((1u64 << bit) - 1))) as i64
        })
        .collect();
    let mut m = p::Id::new();
    let mut r = r::Id::default();
    let mut buf = Vec::with_capacity(11);
    let mut reference = Vec::with_capacity(11);
    for &v in &values {
        r.id = v;
        reference.clear();
        r.encode(&mut reference).unwrap();
        assert_eq!(reference, r.encode_to_vec());
        // Invalidate the cache independently before checking each public path.
        m.set_id(v);
        buf.clear();
        m.encode(&mut buf).unwrap();
        assert_eq!(buf, reference);
        m.set_id(v);
        assert_eq!(m.serialize().unwrap(), reference);
        m.set_id(v);
        assert_eq!(m.serialized_len(), r.encoded_len());
    }
    let mut stream = values.iter().copied().cycle();
    let mut next = || black_box(stream.next().unwrap());
    match (peer.as_str(), op.as_str()) {
        ("pbrs", "scalar") => measure(n, || {
            m.set_id(next());
            m.serialize().unwrap()
        }),
        ("prost", "scalar") => measure(n, || {
            r.id = next();
            r.encode_to_vec()
        }),
        ("pbrs", "setbuffer") => measure(n, || {
            buf.clear();
            m.set_id(next());
            m.encode(&mut buf).unwrap();
            black_box(buf.as_slice());
        }),
        ("prost", "setbuffer") => measure(n, || {
            buf.clear();
            r.id = next();
            r.encode(&mut buf).unwrap();
            black_box(buf.as_slice());
        }),
        ("pbrs", "setsize") => measure(n, || {
            m.set_id(next());
            m.serialized_len()
        }),
        ("prost", "setsize") => measure(n, || {
            r.id = next();
            r.encoded_len()
        }),
        _ => panic!("unknown operation"),
    }
}

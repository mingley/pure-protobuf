// Included after the generated messages, counters and measurement loop.
fn main() {
    let mut args = std::env::args().skip(1);
    let peer = args.next().unwrap();
    let op = args.next().unwrap();
    let shape = args.next().unwrap();
    let n: u64 = args.next().unwrap().parse().unwrap();
    assert!(args.next().is_none() && n > 0);

    // Every 1,024 consecutive calls visit the same widths, including after warmup.
    let mut state = 0x138f_a303_ab29_be01u64;
    let values: Vec<i64> = (0..1024)
        .map(|i| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            let width = match shape.as_str() {
                "one" => 1,
                "three" => 3,
                "ten" => 10,
                "mix" => 1 + ((i * 233) & 1023) % 10,
                _ => panic!("unknown input"),
            };
            let top = 1u64 << (7 * (width - 1));
            (top | (state & (top - 1))) as i64
        })
        .collect();

    let mut m = p::Id::new();
    let mut r = r::Id::default();
    let mut buf = Vec::with_capacity(11);
    for &v in &values {
        r.id = v;
        let wire = r.encode_to_vec();
        assert_eq!(r.encoded_len(), wire.len());
        r.id = v;
        let mut out = Vec::with_capacity(r.encoded_len());
        r.encode(&mut out).unwrap();
        assert_eq!(out, wire);
        m.set_id(v);
        assert_eq!(m.serialize().unwrap(), wire);
        m.set_id(v);
        assert_eq!(m.serialized_len(), wire.len());
        m.set_id(v);
        let mut out = Vec::with_capacity(m.serialized_len());
        m.encode(&mut out).unwrap();
        assert_eq!(out, wire);
        m.set_id(v);
        buf.clear();
        m.encode(&mut buf).unwrap();
        assert_eq!(buf, wire);
        r.id = v;
        buf.clear();
        r.encode(&mut buf).unwrap();
        assert_eq!(buf, wire);
    }

    let mut index = 0usize;
    let mut next = || {
        let value = values[index];
        index = (index + 1) & 1023;
        black_box(value)
    };
    match (peer.as_str(), op.as_str()) {
        ("pbrs", "direct") => measure(n, || {
            m.set_id(next());
            m.serialize().unwrap()
        }),
        ("prost", "direct") => measure(n, || {
            r.id = next();
            r.encode_to_vec()
        }),
        ("pbrs", "sized") => measure(n, || {
            m.set_id(next());
            let mut out = Vec::with_capacity(m.serialized_len());
            m.encode(&mut out).unwrap();
            out
        }),
        ("prost", "sized") => measure(n, || {
            r.id = next();
            let mut out = Vec::with_capacity(r.encoded_len());
            r.encode(&mut out).unwrap();
            out
        }),
        ("pbrs", "reuse") => measure(n, || {
            buf.clear();
            m.set_id(next());
            m.encode(&mut buf).unwrap();
            black_box(buf.as_slice());
        }),
        ("prost", "reuse") => measure(n, || {
            buf.clear();
            r.id = next();
            r.encode(&mut buf).unwrap();
            black_box(buf.as_slice());
        }),
        _ => panic!("unknown operation"),
    }
}

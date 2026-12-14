// Exercise the same generated Batch in both implementations. n counts
// payload bytes, excluding the first packed ID, tags and length prefixes.
fn batch(peer: &str, mut mode: &str, n: usize, iters: u64, tails: bool) {
    let shared = strip(&mut mode, "share");
    let reverse = strip(&mut mode, "reverse");
    let wide = strip(&mut mode, "wide");
    let split = strip(&mut mode, "split");
    let empty = strip(&mut mode, "empty");
    let mut other = r::Batch::default();
    if strip(&mut mode, "body") {
        other.body = vec![3; n];
    } else if strip(&mut mode, "times") {
        other.times = vec![5; n];
    } else {
        assert_eq!(n % 4, 0);
        other.samples = (0..n / 4).map(|i| i as i32).collect();
    }
    let id = if wide { 300 } else { 7 };
    let mut fixture = r::Batch {
        ids: vec![id],
        ..Default::default()
    };
    let mut first = if empty { vec![10, 0] } else { Vec::new() };
    fixture.encode(&mut first).unwrap();
    let second = other.encode_to_vec();
    let mut wire = if reverse {
        [second, first].concat()
    } else {
        [first, second].concat()
    };
    fixture = other;
    fixture.ids.push(id);
    if split {
        wire.extend([10, 1, 9]);
        fixture.ids.push(9);
    }
    assert_eq!(r::Batch::decode(&wire[..]).unwrap(), fixture);
    let input = Bytes::from(wire);
    let canonical = fixture.encode_to_vec();
    let mut all = fixture.ids.clone();
    all.extend(&fixture.samples);
    all.extend(&fixture.times);
    all.extend(fixture.body.iter().copied().map(i32::from));
    fixture.ids.push(99);
    let edited = fixture.encode_to_vec();
    match peer {
        "pbrs" => exercise(
            mode,
            input,
            &canonical,
            &edited,
            &all,
            iters,
            tails,
            |b| {
                if shared {
                    p::Batch::parse_bytes(black_box(b.clone())).unwrap()
                } else {
                    p::Batch::parse(black_box(b.as_ref())).unwrap()
                }
            },
            |m| {
                m.ids().iter().map(i64::from).sum::<i64>()
                    + m.samples().iter().map(i64::from).sum::<i64>()
                    + m.times().iter().map(i64::from).sum::<i64>()
                    + m.body().iter().copied().map(i64::from).sum::<i64>()
            },
            |m| m.serialize().unwrap(),
            |m| m.ids_mut().push(99),
        ),
        "prost" => exercise(
            mode,
            input,
            &canonical,
            &edited,
            &all,
            iters,
            tails,
            |b| {
                if shared {
                    r::Batch::decode(black_box(b.clone())).unwrap()
                } else {
                    r::Batch::decode(black_box(b.as_ref())).unwrap()
                }
            },
            |m| {
                m.ids.iter().copied().map(i64::from).sum::<i64>()
                    + m.samples.iter().copied().map(i64::from).sum::<i64>()
                    + m.times.iter().copied().map(i64::from).sum::<i64>()
                    + m.body.iter().copied().map(i64::from).sum::<i64>()
            },
            |m| m.encode_to_vec(),
            |m| m.ids.push(99),
        ),
        _ => panic!("unknown implementation"),
    }
}
